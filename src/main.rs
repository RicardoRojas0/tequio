mod apply;
mod claude_paths;
mod config;
mod doctor;
mod flow;
mod ledger;
mod persona;
mod plan;
mod skills;

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Configures Claude Code from a declarative file.
#[derive(Parser)]
#[command(version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check that Claude Code is installed and reachable
    Doctor,
    /// Show what applying tequio.toml would change, without writing anything
    Plan {
        /// The configuration file [default: ~/.config/tequio/tequio.toml]
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Apply tequio.toml to Claude Code, after a backup (only the persona in this version)
    Apply {
        /// The configuration file [default: ~/.config/tequio/tequio.toml]
        #[arg(long)]
        config: Option<PathBuf>,
        /// Do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Undo the last apply, from its backup
    Restore {
        /// The backup to restore [default: the latest one not restored yet]
        id: Option<String>,
        /// List the backups instead of restoring
        #[arg(long, conflicts_with_all = ["id", "force"])]
        list: bool,
        /// Overwrite files that changed after tequio wrote them
        #[arg(long)]
        force: bool,
    },
    /// Run the SDD flow for a Claude Code hook event (reads the hook JSON on stdin)
    Hook {
        #[arg(value_enum)]
        event: flow::hook::Event,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Doctor => run_doctor(),
        Command::Plan { config } => run_plan(config),
        Command::Apply { config, yes } => run_apply(config, yes),
        Command::Restore { id, list, force } => run_restore(id, list, force),
        Command::Hook { event } => run_hook(event),
    }
}

/// Exit 1 on errors: Claude Code treats it as non-blocking, so a broken hook
/// never locks the session.
fn run_hook(event: flow::hook::Event) -> ExitCode {
    let mut stdin = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut stdin) {
        eprintln!("tequio hook: cannot read stdin: {err}");
        return ExitCode::FAILURE;
    }
    let project_dir = std::env::var_os("CLAUDE_PROJECT_DIR").map(std::path::PathBuf::from);
    match flow::hook::run(event, &stdin, project_dir.as_deref()) {
        Ok(output) => {
            if let Some(output) = output {
                println!("{output}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("tequio hook: {err}");
            ExitCode::FAILURE
        }
    }
}

/// What `plan` and `apply` start from: the configuration and Claude Code's files.
struct Loaded {
    home: PathBuf,
    config_path: PathBuf,
    config: config::Config,
    current: plan::current::Current,
}

/// Prints the error and returns `None` when anything cannot be loaded.
fn load(config_path: Option<PathBuf>) -> Option<Loaded> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        eprintln!("✗ HOME is not set");
        return None;
    };
    let config_path = config_path.unwrap_or_else(|| {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        config::default_path(&home, xdg.as_deref())
    });
    let config = match config::load(&config_path) {
        Ok(config) => config,
        // A read error already names the file.
        Err(err @ config::ConfigError::Read { .. }) => {
            eprintln!("✗ {err}");
            return None;
        }
        Err(err) => {
            eprintln!("✗ {}: {err}", config_path.display());
            return None;
        }
    };
    let current = match plan::current::read(&claude_paths(&home), &state_dir(&home)) {
        Ok(current) => current,
        Err(err) => {
            eprintln!("✗ {err}");
            return None;
        }
    };
    Some(Loaded {
        home,
        config_path,
        config,
        current,
    })
}

fn run_plan(config_path: Option<PathBuf>) -> ExitCode {
    let Some(loaded) = load(config_path) else {
        return ExitCode::FAILURE;
    };
    println!("✓ {} is valid\n", loaded.config_path.display());
    println!("{}", plan::build(&loaded.config, &loaded.current));
    println!("Nothing was written.");
    ExitCode::SUCCESS
}

fn run_apply(config_path: Option<PathBuf>, yes: bool) -> ExitCode {
    let Some(loaded) = load(config_path) else {
        return ExitCode::FAILURE;
    };
    let plan = plan::build(&loaded.config, &loaded.current);
    println!("✓ {} is valid\n", loaded.config_path.display());
    println!("{plan}\n");
    let not_applied = plan.not_applied();
    if !not_applied.is_empty() {
        println!(
            "Not applied by this version yet: {}.",
            not_applied.join(", ")
        );
    }
    if plan.is_blocked() {
        eprintln!("✗ fix the problems marked ✗ above; nothing was written");
        return ExitCode::FAILURE;
    }

    let changes = plan::file_changes(&loaded.config, &loaded.current);
    if changes.is_empty() {
        println!("Nothing to apply.");
        return ExitCode::SUCCESS;
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            eprintln!(
                "✗ refusing to write without confirmation: run it in a terminal or pass --yes"
            );
            return ExitCode::FAILURE;
        }
        print!(
            "Write {} file(s)? A backup is taken first. [y/N] ",
            changes.len()
        );
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            println!("Cancelled. Nothing was written.");
            return ExitCode::SUCCESS;
        }
    }

    let backups = backups_dir(&loaded.home);
    match apply::write_all(&changes, &backups, std::time::SystemTime::now()) {
        Ok(backup) => {
            for change in &changes {
                let verb = if change.after.is_some() {
                    "wrote"
                } else {
                    "removed"
                };
                println!("✓ {verb} {}", change.path.display());
            }
            println!("  backup: {}", backup.display());
            println!("  undo with: tequio restore");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("✗ {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_restore(id: Option<String>, list: bool, force: bool) -> ExitCode {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        eprintln!("✗ HOME is not set");
        return ExitCode::FAILURE;
    };
    let backups = backups_dir(&home);
    if list {
        return match apply::list(&backups) {
            Ok(all) if all.is_empty() => {
                println!("No backups in {}.", backups.display());
                ExitCode::SUCCESS
            }
            Ok(all) => {
                for backup in all {
                    let status = if backup.restored {
                        "restored"
                    } else {
                        "applied"
                    };
                    let files: Vec<String> = backup
                        .files
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect();
                    println!("{}  {status:<8}  {}", backup.id, files.join(", "));
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("✗ {err}");
                ExitCode::FAILURE
            }
        };
    }
    match apply::restore(&backups, id.as_deref(), force) {
        Ok(backup) => {
            for path in &backup.files {
                println!("✓ restored {}", path.display());
            }
            println!("  from backup {}", backup.id);
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("✗ {err}");
            ExitCode::FAILURE
        }
    }
}

/// tequio's state directory, following `XDG_STATE_HOME`.
fn state_dir(home: &Path) -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    apply::state_dir(home, state.as_deref())
}

fn backups_dir(home: &Path) -> PathBuf {
    apply::backups_dir(&state_dir(home))
}

/// Claude Code's files, following `CLAUDE_CONFIG_DIR` like Claude Code does.
fn claude_paths(home: &Path) -> claude_paths::ClaudePaths {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    claude_paths::ClaudePaths::resolve(home, config_dir.as_deref())
}

fn run_doctor() -> ExitCode {
    let Some(home) = std::env::var_os("HOME") else {
        eprintln!("✗ HOME is not set");
        return ExitCode::FAILURE;
    };
    let path_var = std::env::var_os("PATH").unwrap_or_default();

    let paths = claude_paths(Path::new(&home));
    let report = doctor::run(&doctor::Environment {
        config_dir: &paths.config_dir,
        path_var: &path_var,
    });
    print!("{report}");

    if report.is_healthy() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
