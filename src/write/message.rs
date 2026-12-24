//! The commit message as git would store it.

use super::reason::{Outcome, Reason};
use crate::{config::Config, error::invalid};

/// Clean up as `git commit -m` does. An empty message is a reason to stop.
pub(super) fn clean(message: &str, config: &Config) -> Outcome<String> {
    if message.contains('\0') {
        return Err(invalid("the commit message holds a NUL byte").into());
    }
    let mut text = if config.get("commit.cleanup") == Some("verbatim") {
        message.to_owned()
    } else {
        strip(message)
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    // git takes a message of nothing but sign-offs for an empty one.
    let says_nothing = |line: &str| line.trim().is_empty() || line.starts_with("Signed-off-by: ");
    if text.lines().all(says_nothing) {
        return Err(Reason::EmptyMessage.into());
    }
    Ok(text)
}

const fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// No blanks at line ends, no blank lines around, and only one in between.
fn strip(message: &str) -> String {
    let mut out = String::with_capacity(message.len() + 1);
    let mut gap = false;
    for line in message.split('\n') {
        let line = line.trim_end_matches(is_space);
        if line.is_empty() {
            gap = !out.is_empty();
            continue;
        }
        if gap {
            out.push('\n');
            gap = false;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The first line with single spaces, for the reflog.
pub(super) fn log_subject(message: &str) -> String {
    let first = message.split('\n').next().unwrap_or_default();
    let words = first.split(is_space).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::{log_subject, strip};

    #[test]
    fn whitespace_follows_git_stripspace() {
        assert_eq!(strip("\n\n a \t\n\n\n\nb\r\n\n"), " a\n\nb\n");
        assert_eq!(strip(" \n\t\n"), "");
        assert_eq!(strip("# kept"), "# kept\n");
        assert_eq!(log_subject("  one\t two  \nthree"), "one two");
    }
}
