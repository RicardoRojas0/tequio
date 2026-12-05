//! Reads what the flow needs from SPEC.md: its fingerprint and its verify command.

use sha2::{Digest, Sha256};

const VERIFY_FENCE: &str = "```verify";
const FENCE: &str = "```";

pub fn sha256(content: impl AsRef<[u8]>) -> String {
    Sha256::digest(content.as_ref())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Returns the body of the first ```verify block, or `None` if there is none,
/// it is not closed, or it is empty.
pub fn verify_command(content: &str) -> Option<String> {
    let mut lines = content.lines();
    lines.find(|line| line.trim_end() == VERIFY_FENCE)?;

    let mut body = Vec::new();
    for line in lines {
        if line.trim_start().starts_with(FENCE) {
            let command = body.join("\n").trim().to_string();
            return (!command.is_empty()).then_some(command);
        }
        body.push(line);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_lowercase_hex_sha256() {
        assert_eq!(
            sha256("hello world"),
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }

    #[test]
    fn reads_the_verify_block() {
        let spec = "# Spec\n\n```verify\ncargo test\n```\n";
        assert_eq!(verify_command(spec).as_deref(), Some("cargo test"));
    }

    #[test]
    fn keeps_every_line_of_a_multi_line_block() {
        let spec = "```verify\ncargo fmt --check\ncargo test\n```";
        assert_eq!(
            verify_command(spec).as_deref(),
            Some("cargo fmt --check\ncargo test")
        );
    }

    #[test]
    fn ignores_other_code_blocks() {
        let spec = "```sh\nrm -rf /\n```\n\n```verify\ncargo test\n```";
        assert_eq!(verify_command(spec).as_deref(), Some("cargo test"));
    }

    #[test]
    fn none_without_a_verify_block() {
        assert_eq!(verify_command("# Spec\n\n```sh\ncargo test\n```"), None);
    }

    #[test]
    fn none_when_the_block_is_not_closed() {
        assert_eq!(verify_command("```verify\ncargo test\n"), None);
    }

    #[test]
    fn none_when_the_block_is_empty() {
        assert_eq!(verify_command("```verify\n   \n```"), None);
    }
}
