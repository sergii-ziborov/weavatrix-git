use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{GitError, HashKind, Result, config, error::invalid, refs};

pub(crate) fn discover(start: &Path) -> Result<(Option<PathBuf>, PathBuf)> {
    let canonical = start.canonicalize()?;
    let mut current = if canonical.is_file() {
        canonical
            .parent()
            .ok_or_else(|| GitError::NotRepository(start.display().to_string()))?
            .to_owned()
    } else {
        canonical
    };
    loop {
        let dot_git = current.join(".git");
        if dot_git.is_dir() {
            return Ok((Some(current), dot_git));
        }
        if dot_git.is_file() {
            return Ok((Some(current.clone()), parse_git_file(&dot_git, &current)?));
        }
        if current.join("HEAD").is_file() && current.join("objects").is_dir() {
            return Ok((None, current));
        }
        if !current.pop() {
            return Err(GitError::NotRepository(start.display().to_string()));
        }
    }
}

pub(crate) fn common_dir(git_dir: &Path) -> Result<PathBuf> {
    let Some(value) = refs::read_text(&git_dir.join("commondir"))? else {
        return Ok(git_dir.to_owned());
    };
    let path = Path::new(&value);
    Ok(if path.is_absolute() {
        path.to_owned()
    } else {
        git_dir.join(path)
    })
}

/// What the repository's own config says about its shape.
pub(crate) struct Shape {
    pub hash: HashKind,
    pub work_tree: Option<PathBuf>,
}

pub(crate) fn shape(git_dir: &Path, common_dir: &Path) -> Result<Shape> {
    let mut pairs = config::parse(&fs::read(common_dir.join("config"))?)?;
    let value = |pairs: &[(String, Option<String>)], key: &str| {
        let found = pairs.iter().rev().find(|(name, _)| name == key);
        found.and_then(|(_, value)| value.clone())
    };
    let worktree_config = value(&pairs, "extensions.worktreeconfig");
    if worktree_config.and_then(|v| config::parse_bool(&v)) == Some(true)
        && let Ok(data) = fs::read(git_dir.join("config.worktree"))
    {
        pairs.extend(config::parse(&data)?);
    }
    let format = value(&pairs, "extensions.objectformat");
    let hash = match format.map(|v| v.to_ascii_lowercase()).as_deref() {
        None | Some("sha1") => HashKind::Sha1,
        Some("sha256") => HashKind::Sha256,
        Some(other) => return Err(GitError::Unsupported(format!("object format {other}"))),
    };
    // A linked work tree keeps its own root; core.worktree names the main one.
    let work_tree = value(&pairs, "core.worktree")
        .filter(|_| git_dir == common_dir)
        .map(|path| git_dir.join(path));
    Ok(Shape { hash, work_tree })
}

fn parse_git_file(path: &Path, work_dir: &Path) -> Result<PathBuf> {
    let text = fs::read_to_string(path)?;
    let value = text
        .trim()
        .strip_prefix("gitdir: ")
        .ok_or_else(|| invalid("invalid .git file"))?;
    let path = Path::new(value);
    Ok(if path.is_absolute() {
        path.to_owned()
    } else {
        work_dir.join(path)
    })
}
