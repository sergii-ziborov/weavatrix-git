//! Reading a config file with `include` and `includeIf`.

use std::{fs, path::Path};

use super::{Config, locate, parse};
use crate::{GitError, Result, glob};

const MAX_DEPTH: usize = 10;

/// What `includeIf` conditions are tested against.
#[derive(Clone, Copy)]
pub(crate) struct Where<'a> {
    pub git_dir: &'a Path,
    pub branch: Option<&'a str>,
}

impl Config {
    /// Append one file. A missing file adds nothing.
    pub(crate) fn read_file(
        &mut self,
        path: &Path,
        context: Where<'_>,
        depth: usize,
    ) -> Result<()> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(GitError::Io(error)),
        };
        for (key, value) in parse::parse(&data)? {
            let include = self.include_target(&key, value.as_deref(), path, context);
            self.values.push((key, value));
            if let Some(target) = include {
                if depth >= MAX_DEPTH {
                    return Err(GitError::LimitExceeded {
                        resource: "config include depth",
                        limit: MAX_DEPTH,
                    });
                }
                let base = path.parent().unwrap_or(Path::new("."));
                self.read_file(&base.join(locate::expand(&target)), context, depth + 1)?;
            }
        }
        Ok(())
    }

    fn include_target(
        &mut self,
        key: &str,
        value: Option<&str>,
        file: &Path,
        context: Where<'_>,
    ) -> Option<String> {
        let value = value?;
        if key == "include.path" {
            return Some(value.to_owned());
        }
        let condition = key.strip_prefix("includeif.")?.strip_suffix(".path")?;
        let applies = if let Some(pattern) = condition.strip_prefix("gitdir:") {
            gitdir_matches(pattern, file, context.git_dir, false)
        } else if let Some(pattern) = condition.strip_prefix("gitdir/i:") {
            gitdir_matches(pattern, file, context.git_dir, true)
        } else if let Some(pattern) = condition.strip_prefix("onbranch:") {
            let mut pattern = pattern.to_owned();
            if pattern.ends_with('/') {
                pattern.push_str("**");
            }
            context
                .branch
                .is_some_and(|b| glob::matches(pattern.as_bytes(), b.as_bytes(), true, false))
        } else {
            self.incomplete = Some(format!("includeIf condition {condition}"));
            false
        };
        applies.then(|| value.to_owned())
    }
}

fn gitdir_matches(pattern: &str, file: &Path, git_dir: &Path, fold: bool) -> bool {
    let mut pattern = if let Some(rest) = pattern.strip_prefix("~/") {
        locate::home().map_or_else(|| pattern.to_owned(), |h| format!("{}/{rest}", slashed(&h)))
    } else if let Some(rest) = pattern.strip_prefix("./") {
        let base = file.parent().unwrap_or(Path::new("."));
        format!("{}/{rest}", slashed(base))
    } else if Path::new(pattern).is_absolute() || pattern.starts_with('/') {
        pattern.to_owned()
    } else {
        format!("**/{pattern}")
    };
    if pattern.ends_with('/') {
        pattern.push_str("**");
    }
    let target = slashed(git_dir);
    let fold = fold || cfg!(windows);
    glob::matches(pattern.as_bytes(), target.as_bytes(), true, fold)
}

/// A path with forward slashes and without the Windows verbatim prefix.
fn slashed(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.strip_prefix("//?/")
        .map_or_else(|| text.clone(), str::to_owned)
}
