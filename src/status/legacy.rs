//! The older tracked-only status, now a view of the full one.

use super::{State, StatusCache, StatusOptions, Untracked};
use crate::{GitError, Repository, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Unmodified,
    Added,
    Modified,
    Deleted,
    TypeChanged,
    Unmerged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: Vec<u8>,
    pub index: StatusKind,
    pub worktree: StatusKind,
}

impl Repository {
    /// Tracked changes only. A path that cannot be decided is an error, so
    /// that no caller takes it for clean; [`Self::work_status`] lists them.
    pub fn status(&self) -> Result<Vec<StatusEntry>> {
        let options = StatusOptions {
            untracked: Untracked::No,
            ..StatusOptions::default()
        };
        let status = self.work_status(&options, &mut StatusCache::default())?;
        status
            .entries
            .into_iter()
            .map(|entry| {
                let mut worktree = kind(&entry.worktree, &entry.path)?;
                // git calls a file replaced by a folder deleted; this call
                // has always called it a type change.
                if worktree == StatusKind::Deleted && self.is_folder(&entry.path) {
                    worktree = StatusKind::TypeChanged;
                }
                Ok(StatusEntry {
                    index: kind(&entry.index, &entry.path)?,
                    worktree,
                    path: entry.path,
                })
            })
            .collect()
    }

    fn is_folder(&self, path: &[u8]) -> bool {
        let full = self
            .work_dir()
            .map(|root| root.join(String::from_utf8_lossy(path).as_ref()));
        full.is_some_and(|full| std::fs::symlink_metadata(full).is_ok_and(|m| m.is_dir()))
    }
}

fn kind(state: &State, path: &[u8]) -> Result<StatusKind> {
    Ok(match state {
        State::Unmodified => StatusKind::Unmodified,
        State::Added => StatusKind::Added,
        State::Modified => StatusKind::Modified,
        State::Deleted => StatusKind::Deleted,
        State::TypeChanged => StatusKind::TypeChanged,
        State::Unmerged(_) => StatusKind::Unmerged,
        other => {
            return Err(GitError::Unsupported(format!(
                "status of {}: {other:?}",
                String::from_utf8_lossy(path)
            )));
        }
    })
}
