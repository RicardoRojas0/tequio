//! The persona tequio bundles, kept in CLAUDE.md between its own markers.
//!
//! Claude Code strips block-level HTML comments from CLAUDE.md before the
//! model sees it, so the markers cost no context. Everything outside them
//! belongs to the user and is never changed.

use std::fmt;

/// The persona text, compiled into the binary.
pub const TEXT: &str = include_str!("persona.md");

const START: &str = "<!-- tequio:persona -->";
const END: &str = "<!-- /tequio:persona -->";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The block is not there and should be.
    Add,
    /// The block is there with other text.
    Change,
    /// The block is there and up to date.
    Keep,
    /// The block is there and the persona is disabled.
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub outcome: Outcome,
    /// The whole new CLAUDE.md, when it changes.
    pub content: Option<String>,
}

/// The markers are there but cannot be trusted to delimit tequio's block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenMarkers(String);

impl fmt::Display for BrokenMarkers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}; fix the {START} / {END} lines by hand, tequio will not guess",
            self.0
        )
    }
}

/// What CLAUDE.md should become. `None` means nothing to do: the persona is
/// disabled and its block is not there.
pub fn edit(current: Option<&str>, enabled: bool) -> Result<Option<Edit>, BrokenMarkers> {
    let current = current.unwrap_or_default();
    let block = render();
    let edit = match (find_block(current)?, enabled) {
        (None, false) => return Ok(None),
        (None, true) => Edit {
            outcome: Outcome::Add,
            content: Some(append(current, &block)),
        },
        (Some(range), true) if current[range.clone()] == block => Edit {
            outcome: Outcome::Keep,
            content: None,
        },
        (Some(range), true) => Edit {
            outcome: Outcome::Change,
            content: Some(format!(
                "{}{block}{}",
                &current[..range.start],
                &current[range.end..]
            )),
        },
        (Some(range), false) => Edit {
            outcome: Outcome::Remove,
            content: Some(remove(current, range)),
        },
    };
    Ok(Some(edit))
}

fn render() -> String {
    format!("{START}\n{}\n{END}\n", TEXT.trim_end())
}

/// Adds the block at the end, after one new line used as separator, so
/// `remove` can take exactly that line away again.
fn append(current: &str, block: &str) -> String {
    match current {
        "" => block.to_string(),
        text if text.ends_with('\n') => format!("{text}\n{block}"),
        text => format!("{text}\n\n{block}"),
    }
}

/// Removes the block and the blank line `append` put before it.
fn remove(current: &str, range: std::ops::Range<usize>) -> String {
    let before = &current[..range.start];
    let before = before
        .strip_suffix('\n')
        .filter(|rest| rest.ends_with('\n'))
        .unwrap_or(before);
    format!("{before}{}", &current[range.end..])
}

/// The byte range of the block, from the start marker line to the end of the
/// end marker line, or `None` if there are no markers.
fn find_block(text: &str) -> Result<Option<std::ops::Range<usize>>, BrokenMarkers> {
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        match line.trim() {
            START => starts.push(offset),
            END => ends.push(offset + line.len()),
            _ => {}
        }
        offset += line.len();
    }
    match (starts.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([start], [end]) if start < end => Ok(Some(*start..*end)),
        ([_], [_]) => Err(BrokenMarkers(
            "the end marker comes before the start marker".into(),
        )),
        _ => Err(BrokenMarkers(format!(
            "expected one start and one end marker, found {} and {}",
            starts.len(),
            ends.len()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "## Rules\n\n- Be brief.\n";

    fn apply(current: Option<&str>, enabled: bool) -> Edit {
        edit(current, enabled).unwrap().unwrap()
    }

    #[test]
    fn the_bundled_text_is_short() {
        assert!(TEXT.lines().count() <= 10, "keep the persona short");
        assert!(TEXT.contains("Never answer without verifying first"));
    }

    #[test]
    fn adds_the_block_to_a_missing_file() {
        let added = apply(None, true);
        assert_eq!(added.outcome, Outcome::Add);
        assert_eq!(added.content.unwrap(), render());
    }

    #[test]
    fn appends_after_the_user_text_without_touching_it() {
        let content = apply(Some(USER), true).content.unwrap();
        assert!(content.starts_with(USER));
        assert_eq!(content, format!("{USER}\n{}", render()));
    }

    #[test]
    fn appends_to_text_without_a_final_new_line() {
        let content = apply(Some("## Rules"), true).content.unwrap();
        assert_eq!(content, format!("## Rules\n\n{}", render()));
    }

    #[test]
    fn keeps_an_up_to_date_block() {
        let current = format!("{USER}\n{}", render());
        assert_eq!(
            apply(Some(&current), true),
            Edit {
                outcome: Outcome::Keep,
                content: None
            }
        );
    }

    #[test]
    fn replaces_an_old_block_in_place() {
        let current = format!("{USER}\n{START}\nold persona\n{END}\n\n## Mine\nafter\n");
        let updated = apply(Some(&current), true);
        assert_eq!(updated.outcome, Outcome::Change);
        assert_eq!(
            updated.content.unwrap(),
            format!("{USER}\n{}\n## Mine\nafter\n", render())
        );
    }

    #[test]
    fn removing_undoes_adding() {
        for original in [USER, "## Rules\n\n", ""] {
            let added = apply(Some(original), true).content.unwrap();
            let removed = apply(Some(&added), false);
            assert_eq!(removed.outcome, Outcome::Remove);
            assert_eq!(removed.content.unwrap(), original, "{original:?}");
        }
    }

    #[test]
    fn nothing_to_do_when_disabled_and_absent() {
        assert_eq!(edit(Some(USER), false), Ok(None));
        assert_eq!(edit(None, false), Ok(None));
    }

    #[test]
    fn markers_inside_lines_do_not_count() {
        let current = format!("Write {START} on its own line.\n");
        assert_eq!(apply(Some(&current), true).outcome, Outcome::Add);
    }

    #[test]
    fn broken_markers_are_refused() {
        for current in [
            format!("{START}\nno end\n"),
            format!("{END}\n{START}\n"),
            format!("{START}\na\n{END}\n{START}\nb\n{END}\n"),
        ] {
            let err = edit(Some(&current), true).unwrap_err();
            assert!(err.to_string().contains("tequio will not guess"), "{err}");
            assert!(edit(Some(&current), false).is_err());
        }
    }

    #[test]
    fn windows_line_endings_are_recognized() {
        let current = format!("{USER}\r\n{START}\r\nold\r\n{END}\r\n");
        assert_eq!(apply(Some(&current), true).outcome, Outcome::Change);
    }
}
