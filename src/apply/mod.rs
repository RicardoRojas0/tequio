//! Writes files safely and undoes the writes.
//!
//! Every `write_all` first checks that no file changed since the plan was made,
//! then copies the originals into a backup directory with a manifest, then
//! replaces each file atomically (temporary file + rename). If a write fails,
//! the files already written are put back. `restore` undoes a backup, but
//! refuses to overwrite a file that changed after tequio wrote it.
//!
//! A change can also remove a file. Directories `write_all` had to create are
//! recorded, so `restore` takes them away again once they are empty.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::flow::spec::sha256;

const MANIFEST: &str = "manifest.json";

/// One file to change: what it holds now and what it should hold. `None`
/// means the file does not exist, or should not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: PathBuf,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
    /// When the file is removed, remove its directory too if that leaves it
    /// empty: a skill's own folder, never a shared one.
    pub prune_parent: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    id: String,
    #[serde(default)]
    restored: bool,
    files: Vec<Entry>,
    /// Directories that did not exist before, outermost first.
    #[serde(default)]
    created_dirs: Vec<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    /// The copy of the original in the backup directory; `None` if the file
    /// did not exist, so restoring removes it.
    copy: Option<String>,
    /// `None` if tequio removed the file.
    after_sha256: Option<String>,
}

/// A backup as `tequio restore --list` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub id: String,
    pub dir: PathBuf,
    pub restored: bool,
    pub files: Vec<PathBuf>,
}

/// tequio's state: `$XDG_STATE_HOME/tequio`, or `~/.local/state/tequio`.
pub fn state_dir(home: &Path, xdg_state_home: Option<&Path>) -> PathBuf {
    xdg_state_home
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".local").join("state"))
        .join("tequio")
}

/// Where backups go, inside the state directory.
pub fn backups_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("backups")
}

/// Writes every change, or none. Returns the backup directory.
pub fn write_all(
    changes: &[FileChange],
    backups: &Path,
    now: SystemTime,
) -> Result<PathBuf, String> {
    for change in changes {
        let current = read_optional(&change.path)?;
        if current != change.before {
            return Err(format!(
                "{} changed while tequio was planning; nothing was written, run it again",
                change.path.display()
            ));
        }
    }

    let (id, dir) = new_backup_dir(backups, now)?;
    let mut files = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        let copy = match &change.before {
            Some(content) => {
                let name = format!("{index:04}.orig");
                fs::write(dir.join(&name), content).map_err(|err| describe(&dir, err))?;
                Some(name)
            }
            None => None,
        };
        files.push(Entry {
            path: change.path.clone(),
            copy,
            after_sha256: change.after.as_ref().map(sha256),
        });
    }
    let created_dirs = missing_dirs(changes);
    let manifest = Manifest {
        id,
        restored: false,
        files,
        created_dirs,
    };
    save_manifest(&dir, &manifest)?;

    for (index, change) in changes.iter().enumerate() {
        if let Err(err) = apply_one(change) {
            let rollback = changes[..index]
                .iter()
                .map(|done| put_back(&done.path, done.before.as_deref()))
                .find_map(Result::err);
            remove_empty(&manifest.created_dirs);
            let rollback = match rollback {
                None => "the files already written were put back".to_string(),
                Some(failed) => {
                    format!("putting back the files already written also failed: {failed}")
                }
            };
            return Err(format!("{}; {rollback}", describe(&change.path, err)));
        }
    }
    Ok(dir)
}

/// Every backup, oldest first.
pub fn list(backups: &Path) -> Result<Vec<Backup>, String> {
    let entries = match fs::read_dir(backups) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(describe(backups, err)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let dir = entry.map_err(|err| describe(backups, err))?.path();
        if dir.join(MANIFEST).is_file() {
            let manifest = load_manifest(&dir)?;
            found.push(Backup {
                id: manifest.id,
                restored: manifest.restored,
                files: manifest.files.into_iter().map(|entry| entry.path).collect(),
                dir,
            });
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

/// Undoes the backup `id`, or the latest one not restored yet.
pub fn restore(backups: &Path, id: Option<&str>, force: bool) -> Result<Backup, String> {
    let all = list(backups)?;
    let backup = match id {
        Some(id) => all
            .into_iter()
            .find(|backup| backup.id == id)
            .ok_or_else(|| format!("no backup named {id}; see `tequio restore --list`"))?,
        None => all
            .into_iter()
            .rev()
            .find(|backup| !backup.restored)
            .ok_or("nothing to restore: every backup was already restored")?,
    };
    let mut manifest = load_manifest(&backup.dir)?;

    if !force {
        let mut changed = Vec::new();
        for entry in &manifest.files {
            let current = read_optional(&entry.path)?.map(sha256);
            if current != entry.after_sha256 {
                changed.push(entry.path.display().to_string());
            }
        }
        if !changed.is_empty() {
            return Err(format!(
                "these files changed after tequio wrote them: {}. Nothing was restored; \
                 use --force to overwrite them with the backup",
                changed.join(", ")
            ));
        }
    }

    for entry in &manifest.files {
        let original = match &entry.copy {
            Some(name) => {
                Some(fs::read(backup.dir.join(name)).map_err(|err| describe(&backup.dir, err))?)
            }
            None => None,
        };
        put_back(&entry.path, original.as_deref())?;
    }
    remove_empty(&manifest.created_dirs);
    manifest.restored = true;
    save_manifest(&backup.dir, &manifest)?;
    Ok(Backup {
        restored: true,
        ..backup
    })
}

/// Replaces the file in one step: a crash leaves either the old or the new
/// content, never a mix. Keeps the file's permissions, and writes through a
/// symlink instead of replacing it.
pub fn atomic_write(path: &Path, content: &[u8]) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = target.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let temp = parent.join(format!(".{name}.tequio-tmp"));

    let result = (|| {
        let mut file = File::create(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        if let Ok(metadata) = fs::metadata(&target) {
            fs::set_permissions(&temp, metadata.permissions())?;
        }
        fs::rename(&temp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Makes the change.
fn apply_one(change: &FileChange) -> io::Result<()> {
    match &change.after {
        Some(content) => atomic_write(&change.path, content),
        None => {
            match fs::remove_file(&change.path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            if change.prune_parent
                && let Some(parent) = change.path.parent()
            {
                let _ = fs::remove_dir(parent);
            }
            Ok(())
        }
    }
}

/// The directories writing `changes` will create, outermost first.
fn missing_dirs(changes: &[FileChange]) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    for change in changes.iter().filter(|change| change.after.is_some()) {
        let mut chain = Vec::new();
        let mut dir = change.path.parent();
        while let Some(current) = dir {
            if current.as_os_str().is_empty() || current.exists() {
                break;
            }
            chain.push(current.to_path_buf());
            dir = current.parent();
        }
        for dir in chain.into_iter().rev() {
            if !missing.contains(&dir) {
                missing.push(dir);
            }
        }
    }
    missing
}

/// Removes the directories, innermost first, as long as they are empty.
fn remove_empty(dirs: &[PathBuf]) {
    for dir in dirs.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
}

/// Writes the original back, or removes the file if it did not exist.
fn put_back(path: &Path, original: Option<&[u8]>) -> Result<(), String> {
    match original {
        Some(content) => atomic_write(path, content).map_err(|err| describe(path, err)),
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(describe(path, err)),
        },
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(describe(path, err)),
    }
}

/// A directory named after the UTC time, with `-2`, `-3`... if taken.
fn new_backup_dir(backups: &Path, now: SystemTime) -> Result<(String, PathBuf), String> {
    fs::create_dir_all(backups).map_err(|err| describe(backups, err))?;
    let stamp = timestamp(now);
    for attempt in 1.. {
        let id = if attempt == 1 {
            stamp.clone()
        } else {
            format!("{stamp}-{attempt}")
        };
        let dir = backups.join(&id);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok((id, dir)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(describe(&dir, err)),
        }
    }
    unreachable!("the loop only ends by returning")
}

fn save_manifest(dir: &Path, manifest: &Manifest) -> Result<(), String> {
    let json = serde_json::to_string_pretty(manifest).expect("the manifest always serializes");
    atomic_write(&dir.join(MANIFEST), json.as_bytes()).map_err(|err| describe(dir, err))
}

fn load_manifest(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join(MANIFEST);
    let text = fs::read_to_string(&path).map_err(|err| describe(&path, err))?;
    serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))
}

fn describe(path: &Path, err: io::Error) -> String {
    format!("{}: {err}", path.display())
}

/// `20261204T221530Z`: sorts like the time it names.
fn timestamp(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil_date(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use tempfile::TempDir;

    struct Setup {
        _root: TempDir,
        files: PathBuf,
        backups: PathBuf,
    }

    fn setup() -> Setup {
        let root = TempDir::new().unwrap();
        let files = root.path().join("files");
        fs::create_dir(&files).unwrap();
        Setup {
            backups: root.path().join("backups"),
            files,
            _root: root,
        }
    }

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn change(path: &Path, after: &str) -> FileChange {
        FileChange {
            path: path.to_path_buf(),
            before: fs::read(path).ok(),
            after: Some(after.as_bytes().to_vec()),
            prune_parent: false,
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn write_then_restore_gives_back_the_originals() {
        let s = setup();
        let existing = s.files.join("CLAUDE.md");
        let created = s.files.join("new/skill.md");
        fs::write(&existing, "mine\n").unwrap();

        let changes = [
            change(&existing, "mine\nblock\n"),
            change(&created, "skill"),
        ];
        let backup = write_all(&changes, &s.backups, at(0)).unwrap();

        assert_eq!(read(&existing), "mine\nblock\n");
        assert_eq!(read(&created), "skill");
        assert!(backup.starts_with(&s.backups));

        let restored = restore(&s.backups, None, false).unwrap();
        assert!(restored.restored);
        assert_eq!(read(&existing), "mine\n");
        assert!(!created.exists());
    }

    #[test]
    fn restore_removes_the_directories_apply_created() {
        let s = setup();
        let skill = s.files.join("skills/sdd/SKILL.md");

        write_all(&[change(&skill, "skill")], &s.backups, at(0)).unwrap();
        assert!(skill.exists());
        restore(&s.backups, None, false).unwrap();

        assert!(!s.files.join("skills").exists());
        assert!(s.files.exists());
    }

    #[test]
    fn restore_keeps_a_created_directory_the_user_filled() {
        let s = setup();
        let skill = s.files.join("skills/sdd/SKILL.md");
        write_all(&[change(&skill, "skill")], &s.backups, at(0)).unwrap();
        fs::write(s.files.join("skills/mine.md"), "mine").unwrap();

        restore(&s.backups, None, false).unwrap();

        assert!(!s.files.join("skills/sdd").exists());
        assert_eq!(read(&s.files.join("skills/mine.md")), "mine");
    }

    #[test]
    fn removing_a_file_and_restoring_it() {
        let s = setup();
        let skill = s.files.join("skills/sdd/SKILL.md");
        let other = s.files.join("skills/mine/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&skill, "ours").unwrap();
        fs::write(&other, "mine").unwrap();
        let removal = FileChange {
            path: skill.clone(),
            before: Some(b"ours".to_vec()),
            after: None,
            prune_parent: true,
        };

        write_all(&[removal], &s.backups, at(0)).unwrap();
        assert!(
            !s.files.join("skills/sdd").exists(),
            "the empty folder goes too"
        );
        assert_eq!(read(&other), "mine");

        restore(&s.backups, None, false).unwrap();
        assert_eq!(read(&skill), "ours");
    }

    #[test]
    fn restore_refuses_a_removed_file_that_came_back() {
        let s = setup();
        let path = s.files.join("a.md");
        fs::write(&path, "ours").unwrap();
        let removal = FileChange {
            path: path.clone(),
            before: Some(b"ours".to_vec()),
            after: None,
            prune_parent: false,
        };
        write_all(&[removal], &s.backups, at(0)).unwrap();
        fs::write(&path, "the user's new file").unwrap();

        assert!(restore(&s.backups, None, false).is_err());
        assert_eq!(read(&path), "the user's new file");
        assert!(s.files.is_dir(), "a shared folder stays");
    }

    #[test]
    fn refuses_when_a_file_changed_since_the_plan() {
        let s = setup();
        let path = s.files.join("CLAUDE.md");
        fs::write(&path, "v1").unwrap();
        let planned = change(&path, "v3");
        fs::write(&path, "v2").unwrap();

        let err = write_all(&[planned], &s.backups, at(0)).unwrap_err();

        assert!(err.contains("changed while tequio was planning"), "{err}");
        assert_eq!(read(&path), "v2");
        assert!(!s.backups.exists());
    }

    #[test]
    fn a_failed_write_leaves_the_original_intact() {
        let s = setup();
        let locked = s.files.join("locked");
        fs::create_dir(&locked).unwrap();
        let path = locked.join("CLAUDE.md");
        fs::write(&path, "original").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

        let result = write_all(&[change(&path, "new")], &s.backups, at(0));

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err());
        assert_eq!(read(&path), "original");
        assert_eq!(
            fs::read_dir(&locked).unwrap().count(),
            1,
            "no temporary file left"
        );
    }

    #[test]
    fn a_failure_part_way_puts_back_what_was_written() {
        let s = setup();
        let first = s.files.join("first.md");
        fs::write(&first, "first original").unwrap();
        let locked = s.files.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let second = locked.join("sub/second.md");

        let err = write_all(
            &[change(&first, "first new"), change(&second, "second new")],
            &s.backups,
            at(0),
        )
        .unwrap_err();

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(err.contains("were put back"), "{err}");
        assert_eq!(read(&first), "first original");
    }

    #[test]
    fn restore_refuses_files_changed_after_writing_unless_forced() {
        let s = setup();
        let path = s.files.join("CLAUDE.md");
        fs::write(&path, "original").unwrap();
        write_all(&[change(&path, "tequio")], &s.backups, at(0)).unwrap();
        fs::write(&path, "tequio + user edit").unwrap();

        let err = restore(&s.backups, None, false).unwrap_err();
        assert!(err.contains("changed after tequio wrote them"), "{err}");
        assert_eq!(read(&path), "tequio + user edit");

        restore(&s.backups, None, true).unwrap();
        assert_eq!(read(&path), "original");
    }

    #[test]
    fn restore_goes_back_one_apply_at_a_time() {
        let s = setup();
        let path = s.files.join("CLAUDE.md");
        fs::write(&path, "v1").unwrap();
        write_all(&[change(&path, "v2")], &s.backups, at(0)).unwrap();
        write_all(&[change(&path, "v3")], &s.backups, at(0)).unwrap();

        restore(&s.backups, None, false).unwrap();
        assert_eq!(read(&path), "v2");
        restore(&s.backups, None, false).unwrap();
        assert_eq!(read(&path), "v1");
        let err = restore(&s.backups, None, false).unwrap_err();
        assert!(err.contains("nothing to restore"), "{err}");

        let backups = list(&s.backups).unwrap();
        assert_eq!(backups.len(), 2);
        assert_eq!(backups[0].id, "19700101T000000Z");
        assert_eq!(backups[1].id, "19700101T000000Z-2");
        assert!(backups.iter().all(|backup| backup.restored));
    }

    #[test]
    fn restore_by_id() {
        let s = setup();
        let path = s.files.join("a");
        write_all(&[change(&path, "x")], &s.backups, at(86_400)).unwrap();

        assert!(restore(&s.backups, Some("nope"), false).is_err());
        restore(&s.backups, Some("19700102T000000Z"), false).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn keeps_permissions() {
        let s = setup();
        let path = s.files.join(".claude.json");
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        atomic_write(&path, b"{\"a\":1}").unwrap();

        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn writes_through_symlinks() {
        let s = setup();
        let real = s.files.join("dotfiles-CLAUDE.md");
        let link = s.files.join("CLAUDE.md");
        fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        atomic_write(&link, b"new").unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(read(&real), "new");
    }

    #[test]
    fn timestamps_are_utc_dates() {
        assert_eq!(timestamp(at(0)), "19700101T000000Z");
        assert_eq!(timestamp(at(951_782_400)), "20000229T000000Z");
        assert_eq!(timestamp(at(1_796_444_056)), "20261205T041416Z");
    }

    #[test]
    fn backups_dir_prefers_xdg_state_home() {
        let home = Path::new("/home/u");
        assert_eq!(
            backups_dir(&state_dir(home, None)),
            Path::new("/home/u/.local/state/tequio/backups")
        );
        assert_eq!(
            state_dir(home, Some(Path::new("/state"))),
            Path::new("/state/tequio")
        );
    }
}
