//! A cheap "has anything moved" value, so a viewer refreshes only then.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

use crate::{Repository, Result, index::file_time, status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkScope {
    /// HEAD, refs, index, config, packs and operation state.
    Git,
    /// Also the names, sizes and times in the work tree.
    GitAndWorkFiles,
}

/// Equal marks mean nothing it covers was seen to change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoMark(u64);

const IN_GIT_DIR: [&str; 10] = [
    "HEAD",
    "index",
    "index.lock",
    "HEAD.lock",
    "config.worktree",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "rebase-merge",
    "rebase-apply",
];

const IN_COMMON_DIR: [&str; 7] = [
    "config",
    "packed-refs",
    "info/exclude",
    "info/attributes",
    "objects/pack",
    "shallow",
    "BISECT_LOG",
];

impl Repository {
    pub fn mark(&self, scope: MarkScope) -> Result<RepoMark> {
        let mut hasher = DefaultHasher::new();
        for name in IN_GIT_DIR {
            stamp(&self.git_dir().join(name), &mut hasher);
        }
        for name in IN_COMMON_DIR {
            stamp(&self.common_dir().join(name), &mut hasher);
        }
        // HEAD's content too: two branches can leave the same size and time.
        let head = self.head()?;
        head.symbolic.hash(&mut hasher);
        head.target.hash(&mut hasher);
        folder(&self.common_dir().join("refs"), 0, &mut hasher);
        if scope == MarkScope::GitAndWorkFiles && self.work_dir().is_some() {
            status::fingerprint(self)?.hash(&mut hasher);
        }
        Ok(RepoMark(hasher.finish()))
    }
}

fn stamp(path: &Path, hasher: &mut DefaultHasher) {
    match fs::metadata(path) {
        Ok(metadata) => (metadata.len(), file_time(metadata.modified())).hash(hasher),
        Err(_) => u64::MAX.hash(hasher),
    }
}

fn folder(path: &Path, depth: usize, hasher: &mut DefaultHasher) {
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(std::result::Result::ok).collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        entry.file_name().hash(hasher);
        match entry.metadata() {
            Ok(metadata) if metadata.is_dir() && depth < 32 => {
                folder(&entry.path(), depth + 1, hasher);
            }
            Ok(metadata) => (metadata.len(), file_time(metadata.modified())).hash(hasher),
            Err(_) => {}
        }
    }
}
