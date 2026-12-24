//! Which path names may enter a tree: git's `verify_path`, on the strict side.

use super::reason::Reason;
use crate::work_rules::WorkRules;

/// Check a path as the caller gave it, without a trailing slash.
pub(super) fn check(rules: &WorkRules<'_>, path: &[u8]) -> Result<(), Reason> {
    let bad = || Err(Reason::UnsafeName(path.to_vec()));
    let Ok(text) = std::str::from_utf8(path) else {
        return bad();
    };
    if text.contains('\0') || text.split('/').any(|part| !part_is_safe(part)) {
        return bad();
    }
    if cfg!(windows) {
        let root = rules.root.to_string_lossy();
        let root = root.strip_prefix(r"\\?\").unwrap_or(&root);
        let length = root.encode_utf16().count() + 1 + text.encode_utf16().count();
        if length > 259 && rules.config.flag("core.longpaths") != Some(true) {
            return bad();
        }
    }
    Ok(())
}

/// The module list is half of a submodule change; leave both halves to git.
pub(super) fn is_module_list(path: &[u8]) -> bool {
    path.eq_ignore_ascii_case(b".gitmodules")
}

fn part_is_safe(part: &str) -> bool {
    if matches!(part, "" | "." | "..") {
        return false;
    }
    // Letters that HFS+ leaves out when it compares names.
    let seen: String = part
        .chars()
        .filter(|c| !matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'))
        .collect();
    // NTFS drops trailing dots and spaces, and a colon starts a stream name.
    let hides_git = seen.split('\\').any(|piece| {
        let name = piece.split(':').next().unwrap_or(piece);
        let name = name.trim_end_matches(['.', ' ']);
        name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("git~1")
    });
    !hides_git && (!cfg!(windows) || windows_allows(part))
}

fn windows_allows(part: &str) -> bool {
    let odd = |c: char| c < ' ' || r#"\<>:"|?*"#.contains(c);
    if part.contains(odd) || part.ends_with(['.', ' ']) {
        return false;
    }
    let stem = part.split('.').next().unwrap_or(part);
    let stem = stem.trim_end_matches(' ').to_ascii_lowercase();
    let device = ["com", "lpt"].iter().any(|kind| {
        let number = stem.strip_prefix(kind);
        number.is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !device
        && !matches!(
            stem.as_str(),
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
        )
}

#[cfg(test)]
mod tests {
    use super::{part_is_safe, windows_allows};

    #[test]
    fn names_that_hide_a_repository_are_refused() {
        for name in [
            "",
            ".",
            "..",
            ".git",
            ".GIT",
            ".git ",
            ".git...",
            "git~1",
            "GIT~1",
            ".git:stream",
            ".g\u{200c}it",
            "a\\.git",
        ] {
            assert!(!part_is_safe(name), "{name:?}");
        }
        for name in [".gitignore", ".github", "git", "a.git", "é", "…"] {
            assert!(part_is_safe(name), "{name:?}");
        }
    }

    #[test]
    fn names_windows_cannot_hold_are_refused() {
        for name in [
            "a:b", "a?", "a*", "a\\b", "a.", "a ", "nul", "NUL.txt", "com1", "lpt9.x", "a\u{1}",
        ] {
            assert!(!windows_allows(name), "{name:?}");
        }
        for name in ["com", "com10", "null", "aux1", "a b", "a.b"] {
            assert!(windows_allows(name), "{name:?}");
        }
    }
}
