//! Hooks are never run here, so a hook that git would run is a reason to stop.

use std::{fs, io, path::Path};

use super::{checks::Purpose, reason::Reason};
use crate::{Repository, config, work_rules::WorkRules};

/// Run by `git commit`. The last one also by `git add` and `git reset`.
const HOOKS: [&str; 6] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "reference-transaction",
    "post-index-change",
];

pub(super) fn check(
    repo: &Repository,
    rules: &WorkRules<'_>,
    purpose: Purpose,
    reasons: &mut Vec<Reason>,
) {
    // git 2.54 also takes hooks from `hook.<name>.command`.
    let configured: Vec<_> = rules.config.below("hook.").collect();
    if let Some((key, _)) = configured.first() {
        reasons.push(Reason::Hook((*key).to_owned()));
    }
    let folder = match rules.config.get("core.hookspath") {
        None => repo.common_dir().join("hooks"),
        Some(path) => {
            let user = path.starts_with('~') && !path.starts_with("~/");
            if path.is_empty() || user || path.starts_with("%(") {
                return reasons.push(Reason::HooksPathUnclear);
            }
            // Relative to where hooks run: the top of the work tree.
            rules.root.join(config::expand(path))
        }
    };
    let names = match purpose {
        Purpose::Commit => &HOOKS[..],
        Purpose::Stage => &HOOKS[5..],
    };
    for name in names {
        match present(&folder, name) {
            Ok(false) => {}
            Ok(true) => reasons.push(Reason::Hook((*name).to_owned())),
            Err(_) => return reasons.push(Reason::HooksPathUnclear),
        }
    }
}

fn present(folder: &Path, name: &str) -> io::Result<bool> {
    let mut names = vec![name.to_owned()];
    if cfg!(windows) {
        names.push(format!("{name}.exe"));
    }
    for name in names {
        match fs::metadata(folder.join(name)) {
            Ok(metadata) => {
                if runs(&metadata) {
                    return Ok(true);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

#[cfg(unix)]
fn runs(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn runs(_: &fs::Metadata) -> bool {
    true
}
