//! Decides whether a Bash command only reads, so it can run while SPEC.md is
//! not approved yet.
//!
//! Deny by default: a command passes only if every part of it is a known
//! read-only program, with no redirection to a file, no expansion (`$`,
//! backticks) and no subshell. Anything this parser does not understand fails.

/// Programs with no option that writes files or runs other programs.
const READ_ONLY: [&str; 20] = [
    "basename", "cat", "cd", "cut", "diff", "dirname", "du", "echo", "grep", "head", "jq", "ls",
    "nl", "pwd", "realpath", "stat", "tail", "test", "tr", "wc",
];

/// Git subcommands that only read the repository.
const GIT_READ_ONLY: [&str; 7] = [
    "blame",
    "diff",
    "log",
    "ls-files",
    "rev-parse",
    "show",
    "status",
];

/// `find` actions that write files or run programs.
const FIND_WRITES: [&str; 9] = [
    "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fls", "-fprint", "-fprint0", "-fprintf",
];

/// Redirection targets that write nothing.
const HARMLESS_REDIRECTS: [&str; 3] = ["&1", "&2", "/dev/null"];

#[derive(Debug, PartialEq, Eq)]
struct Word {
    text: String,
    /// Contains an unquoted `*`, `?` or `[`, which the shell may expand into
    /// any file name, including one that looks like an option.
    glob: bool,
}

pub fn is_read_only(command: &str) -> bool {
    let Some(segments) = split(command) else {
        return false;
    };
    let mut programs = segments.iter().filter(|words| !words.is_empty()).peekable();
    programs.peek().is_some() && programs.all(|words| segment_is_read_only(words))
}

fn segment_is_read_only(words: &[Word]) -> bool {
    let (program, args) = words.split_first().expect("segments are not empty");
    if program.glob {
        return false;
    }
    let texts = || args.iter().map(|word| word.text.as_str());
    let no_globs = || args.iter().all(|word| !word.glob);

    match program.text.as_str() {
        name if READ_ONLY.contains(&name) => true,
        "find" => no_globs() && texts().all(|arg| !FIND_WRITES.contains(&arg)),
        "rg" => no_globs() && texts().all(|arg| !arg.starts_with("--pre")),
        "sort" => no_globs() && texts().all(|arg| !writes_output(arg)),
        // A second file name is where uniq writes its output.
        "uniq" => no_globs() && texts().filter(|arg| !arg.starts_with('-')).count() <= 1,
        "git" => {
            no_globs()
                && args
                    .first()
                    .is_some_and(|sub| GIT_READ_ONLY.contains(&sub.text.as_str()))
                && texts().all(|arg| !arg.starts_with("--output"))
        }
        _ => false,
    }
}

/// `-o FILE`, `-uo FILE` and `--output=FILE` make sort write a file.
fn writes_output(arg: &str) -> bool {
    arg.starts_with("--o") || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('o'))
}

/// Splits a command into the simple commands joined by `|`, `||`, `&&`, `;`
/// or new lines. Returns `None` for any construct that could write or run
/// something the words do not show.
fn split(command: &str) -> Option<Vec<Vec<Word>>> {
    let mut segments: Vec<Vec<Word>> = vec![Vec::new()];
    let mut word: Option<Word> = None;
    let mut chars = command.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                let word = current(&mut word);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        ch => word.text.push(ch),
                    }
                }
            }
            '"' => {
                let word = current(&mut word);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' => return None,
                        '\\' => word.text.push(chars.next()?),
                        ch => word.text.push(ch),
                    }
                }
            }
            '\\' => current(&mut word).text.push(chars.next()?),
            ' ' | '\t' => finish(&mut word, &mut segments),
            '\n' | ';' | '|' => {
                finish(&mut word, &mut segments);
                if c == '|' && chars.peek() == Some(&'|') {
                    chars.next();
                }
                segments.push(Vec::new());
            }
            '&' if chars.peek() == Some(&'&') => {
                chars.next();
                finish(&mut word, &mut segments);
                segments.push(Vec::new());
            }
            '&' if chars.peek() == Some(&'>') => {
                // `&>/dev/null`: the `&` belongs to the redirection.
                if word.is_some() {
                    finish(&mut word, &mut segments);
                }
                chars.next();
                skip_harmless_redirect(&mut chars)?;
            }
            '>' => {
                // Only `>`, `1>` and `2>` to a harmless target; the fd is not a word.
                match word.as_ref().map(|word| word.text.as_str()) {
                    None => {}
                    Some("1" | "2") => word = None,
                    Some(_) => return None,
                }
                skip_harmless_redirect(&mut chars)?;
            }
            '$' | '`' | '<' | '(' | ')' | '&' => return None,
            '#' if word.is_none() => return None,
            '*' | '?' | '[' => {
                let word = current(&mut word);
                word.glob = true;
                word.text.push(c);
            }
            _ => current(&mut word).text.push(c),
        }
    }
    finish(&mut word, &mut segments);
    Some(segments)
}

fn finish(word: &mut Option<Word>, segments: &mut [Vec<Word>]) {
    if let Some(word) = word.take() {
        segments.last_mut().expect("never empty").push(word);
    }
}

fn current(word: &mut Option<Word>) -> &mut Word {
    word.get_or_insert_with(|| Word {
        text: String::new(),
        glob: false,
    })
}

/// Consumes the target after `>`, which must be one of `HARMLESS_REDIRECTS`.
fn skip_harmless_redirect(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<()> {
    if chars.peek() == Some(&'>') {
        return None;
    }
    while chars.peek().is_some_and(|c| *c == ' ' || *c == '\t') {
        chars.next();
    }
    let mut target = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || matches!(c, ';' | '|') || (c == '&' && !target.is_empty()) {
            break;
        }
        target.push(c);
        chars.next();
    }
    HARMLESS_REDIRECTS.contains(&target.as_str()).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_reading_commands() {
        for command in [
            "ls -la",
            "cat src/main.rs",
            "grep -rn 'fn main' src",
            "rg TODO src",
            "git log --oneline -10",
            "git diff HEAD~1 -- src/flow",
            "git status --porcelain",
            "head -20 Cargo.toml | wc -l",
            "find . -name '*.rs' -type f",
            "cd sub && ls",
            "ls src; pwd",
            "grep -c x file || echo none",
            "cat Cargo.toml | sort -u | uniq -c",
            "ls missing 2>/dev/null",
            "grep 'a > b' notes.md",
            "grep \"a;b\" notes.md",
            "ls *.md",
            "echo done\nls",
        ] {
            assert!(is_read_only(command), "{command}");
        }
    }

    #[test]
    fn allows_harmless_redirections() {
        for command in [
            "ls 2>&1",
            "ls 2>/dev/null",
            "ls > /dev/null",
            "ls &>/dev/null",
            "ls 2> /dev/null | head",
        ] {
            assert!(is_read_only(command), "{command}");
        }
    }

    #[test]
    fn blocks_writes_through_redirection() {
        for command in [
            "echo hi > hello.txt",
            "echo hi >> hello.txt",
            "cat a 1>b",
            "ls 2>errors.log",
            "ls &>out.txt",
            "cat <<EOF > x\nhi\nEOF",
            "echo hi >/dev/nullx",
        ] {
            assert!(!is_read_only(command), "{command}");
        }
    }

    #[test]
    fn blocks_programs_outside_the_list() {
        for command in [
            "rm -rf src",
            "touch x",
            "mv a b",
            "cp a b",
            "tee x",
            "sed -i s/a/b/ f",
            "awk '{print > \"x\"}' f",
            "python3 -c 'open(\"x\",\"w\")'",
            "sh -c 'ls'",
            "xargs rm",
            "env ls",
            "cargo test",
            "/bin/rm x",
            "FOO=1 ls",
            "ls && rm x",
            "cat a | tee b",
        ] {
            assert!(!is_read_only(command), "{command}");
        }
    }

    #[test]
    fn blocks_expansions_and_subshells() {
        for command in [
            "echo $(rm x)",
            "echo `rm x`",
            "echo \"$(rm x)\"",
            "cat $FILE",
            "(rm x)",
            "ls & rm x",
            "diff <(ls) <(ls a)",
            "ls # comment",
        ] {
            assert!(!is_read_only(command), "{command}");
        }
    }

    #[test]
    fn blocks_writing_options_of_listed_programs() {
        for command in [
            "find . -delete",
            "find . -exec rm {} ;",
            "find . '-delete'",
            "find . -del''ete",
            "find . -fprint out",
            "find . *",
            "rg --pre ./script x",
            "sort -o out in",
            "sort -uo out in",
            "sort --output=out in",
            "uniq in out",
            "git checkout .",
            "git -c core.pager=sh log",
            "git diff --output=patch",
            "git",
            "git log *",
        ] {
            assert!(!is_read_only(command), "{command}");
        }
    }

    #[test]
    fn rejects_unfinished_or_empty_commands() {
        for command in ["", "   ", "cat 'unterminated", "cat \"x", "ls \\"] {
            assert!(!is_read_only(command), "{command:?}");
        }
    }
}
