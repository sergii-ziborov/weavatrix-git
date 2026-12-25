//! HEAD and its branch: read, locked, and moved.

use std::{fs, io, path::Path};

use super::{
    disk::Disk,
    lock::Lock,
    reason::{Outcome, Reason, WriteError},
};
use crate::{
    ObjectId, Repository,
    refs::{self, RefTarget},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HeadRef {
    /// Full name; `None` when HEAD is detached.
    pub branch: Option<String>,
    /// `None` before the first commit.
    pub target: Option<ObjectId>,
}

pub(super) fn read(repo: &Repository) -> Outcome<HeadRef> {
    let head = repo.git_dir().join("HEAD");
    if fs::symlink_metadata(&head)?.is_symlink() {
        return Err(Reason::SymbolicBranch("a link".to_owned()).into());
    }
    let text = refs::read_text(&head)?.unwrap_or_default();
    let name = match refs::parse_target(&text, repo.hash_kind())? {
        RefTarget::Direct(id) => {
            return Ok(HeadRef {
                branch: None,
                target: Some(id),
            });
        }
        RefTarget::Symbolic(name) => name,
    };
    if !name.starts_with("refs/heads/") {
        return Err(Reason::SymbolicBranch(name).into());
    }
    let target = branch_target(repo, &name)?;
    Ok(HeadRef {
        branch: Some(name),
        target,
    })
}

fn branch_target(repo: &Repository, name: &str) -> Outcome<Option<ObjectId>> {
    let common = repo.common_dir();
    if let Some(text) = refs::read_text(&common.join(name))? {
        return match refs::parse_target(&text, repo.hash_kind())? {
            RefTarget::Direct(id) => Ok(Some(id)),
            RefTarget::Symbolic(other) => Err(Reason::SymbolicBranch(other).into()),
        };
    }
    let packed = common.join("packed-refs");
    Ok(refs::packed_target(&packed, name, repo.hash_kind())?)
}

/// A branch file that cannot be written because another name is in its way.
pub(super) fn conflict(repo: &Repository, head: &HeadRef) -> Outcome<Option<Reason>> {
    let Some(name) = &head.branch else {
        return Ok(None);
    };
    let clash = || Ok(Some(Reason::RefConflict(name.clone())));
    let path = repo.common_dir().join(name);
    if path.is_dir() {
        return clash();
    }
    let folders = path.ancestors().skip(1);
    for folder in folders.take_while(|folder| *folder != repo.common_dir()) {
        if folder.is_file() {
            return clash();
        }
    }
    // `Main` beside `main` is one file here, but two branches to git.
    if (cfg!(windows) || cfg!(target_os = "macos")) && !spelled_so(repo.common_dir(), name) {
        return clash();
    }
    if head.target.is_some() {
        return Ok(None);
    }
    let packed = refs::read_text(&repo.common_dir().join("packed-refs"))?.unwrap_or_default();
    let names = packed.lines().filter_map(|line| line.split_once(' '));
    for (_, other) in names {
        let inside = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'));
        if other.eq_ignore_ascii_case(name) || inside(other, name) || inside(name, other) {
            return clash();
        }
    }
    Ok(None)
}

/// No part of the name exists on disk in another spelling.
fn spelled_so(common: &Path, name: &str) -> bool {
    let mut folder = common.to_owned();
    for part in name.split('/') {
        if fs::symlink_metadata(folder.join(part)).is_err() {
            return true;
        }
        // Not "is it listed": `git pack-refs` may have removed it just now.
        let names = fs::read_dir(&folder).into_iter().flatten().flatten();
        let mut other = false;
        for entry in names {
            let name = entry.file_name();
            if name == part {
                other = false;
                break;
            }
            other |= name.to_string_lossy().to_lowercase() == part.to_lowercase();
        }
        if other {
            return false;
        }
        folder.push(part);
    }
    true
}

/// HEAD and the branch, locked, with the new id written and flushed.
pub(super) struct Locked<'d> {
    head: Lock<'d>,
    branch: Option<Lock<'d>>,
}

pub(super) fn lock<'d>(
    disk: &'d Disk,
    repo: &Repository,
    old: &HeadRef,
    new: ObjectId,
) -> Outcome<Locked<'d>> {
    let head_path = repo.git_dir().join("HEAD");
    let mut head = Lock::take(disk, &head_path)?;
    let line = format!("{new}\n");
    let branch = if let Some(name) = &old.branch {
        head.fill(&fs::read(&head_path)?)?;
        let mut lock = lock_branch(disk, &repo.common_dir().join(name))?;
        // At once: fsck calls an empty file here a broken ref.
        lock.fill(line.as_bytes())?;
        Some(lock)
    } else {
        head.fill(line.as_bytes())?;
        None
    };
    // Under the locks nobody who respects them can move it any more.
    let under_lock = read(repo)?;
    if under_lock != *old {
        return Err(WriteError::RefMoved {
            expected: old.target,
            found: under_lock.target,
        });
    }
    Ok(Locked { head, branch })
}

fn lock_branch<'d>(disk: &'d Disk, path: &Path) -> Outcome<Lock<'d>> {
    for _ in 0..3 {
        if let Some(folder) = path.parent() {
            disk.create_folders(folder)?;
        }
        match Lock::take(disk, path) {
            // `git pack-refs` removes a folder that it emptied.
            Err(WriteError::Git(crate::GitError::Io(error)))
                if error.kind() == io::ErrorKind::NotFound => {}
            other => return other,
        }
    }
    Err(io::Error::from(io::ErrorKind::NotFound).into())
}

impl Locked<'_> {
    /// The commit exists for git from here on. After an error both stay locked.
    pub(super) fn publish(&mut self, repo: &Repository, old: &HeadRef) -> io::Result<()> {
        match (&mut self.branch, &old.branch) {
            (Some(branch), Some(name)) => branch.publish(&repo.common_dir().join(name)),
            _ => self.head.publish(&repo.git_dir().join("HEAD")),
        }
    }
}
