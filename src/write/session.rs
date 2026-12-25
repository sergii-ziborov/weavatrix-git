//! One look at the repository: rules, index, and the chosen work files.

use std::{fs, io, thread, time::Duration};

use super::{
    checks::{self, Purpose},
    index_file::{self, Change},
    object::NewObject,
    reason::{Outcome, Reason, WriteError},
    refs,
    select::Finder,
    trees::Listing,
    views,
    work_file::{self, Held, Seen, WorkFile, full_path},
};
use crate::{
    GitError, ObjectId, ObjectKind, Repository, index::raw::RawIndex, parallel::map_slice,
    work_rules::WorkRules,
};

/// All chosen files together, held in memory until they are stored.
const MOST_BYTES: u64 = 1024 * 1024 * 1024;

pub(super) struct Session<'a> {
    pub repo: &'a Repository,
    pub rules: &'a WorkRules<'a>,
    pub index: &'a RawIndex,
    /// The second the index was written in.
    pub written: u32,
    /// A second, by the file system's clock, before any work file is read.
    pub clock: u32,
}

/// Look at everything afresh and act, unless the repository is not for us.
pub(super) fn with<T>(
    repo: &Repository,
    purpose: Purpose,
    clock: u32,
    act: impl FnOnce(&Session<'_>) -> Outcome<T>,
) -> Outcome<T> {
    let mut reasons = Vec::new();
    let (mut index, written) = index_file::load(repo, &mut reasons)?;
    let copy = |path: &[u8]| {
        let held = &index.entries[index.find(path)?];
        let object = repo.object_shared(held.entry.id).ok()?;
        Some(object.data.clone())
    };
    let rules = WorkRules::load(repo, &copy)?;
    checks::repository(repo, &rules, purpose, &mut reasons)?;
    if !reasons.is_empty() {
        return Err(WriteError::Refused(reasons));
    }
    if index.version == 0 {
        // To git every file is then staged as deleted. Nobody meant that.
        if refs::read(repo)?.target.is_some() {
            return Err(Reason::IndexDamaged.into());
        }
        let version = index_file::new_version(&rules.config);
        drop(rules);
        index.version = version;
        let nothing = |_: &[u8]| None;
        let rules = WorkRules::load(repo, &nothing)?;
        return act(&Session {
            repo,
            rules: &rules,
            index: &index,
            written,
            clock,
        });
    }
    act(&Session {
        repo,
        rules: &rules,
        index: &index,
        written,
        clock,
    })
}

/// `git gc` and `git pack-refs` move files under a reader, and Windows denies
/// access to one that is being deleted. A later look finds them. Only for work
/// that has published nothing yet: it is done again from the start.
pub(super) fn again<T>(mut act: impl FnMut() -> Outcome<T>) -> Outcome<T> {
    for attempt in 0..6 {
        match act() {
            Err(WriteError::Git(error)) if moved(&error) => {
                thread::sleep(Duration::from_millis(5 << attempt));
            }
            other => return other,
        }
    }
    act()
}

fn moved(error: &GitError) -> bool {
    use io::ErrorKind::{NotFound, PermissionDenied};
    match error {
        GitError::NotFound(_) => true,
        // 32 and 33: Windows shares and locks.
        GitError::Io(error) => {
            matches!(error.kind(), NotFound | PermissionDenied)
                || cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
        }
        _ => false,
    }
}

/// What one chosen path is to become.
pub(super) struct Chosen {
    pub path: Vec<u8>,
    pub held: Held,
    /// `None`: the file is gone.
    pub new: Option<(u32, ObjectId)>,
    pub change: Change,
    /// Content that neither the index nor HEAD holds yet.
    pub blob: Option<NewObject>,
    pub warning: Option<String>,
}

impl Session<'_> {
    pub(super) fn held(&self, path: &[u8], head: Option<&Listing>) -> Held {
        let entry = self.index.find(path).map(|i| &self.index.entries[i].entry);
        Held {
            index: entry
                .filter(|entry| !entry.intent_to_add)
                .map(|entry| (entry.mode, entry.id)),
            head: head.and_then(|head| head.get(path)).copied(),
            commit: head.is_some(),
        }
    }

    /// Resolve the caller's paths and read each file.
    pub(super) fn choose<'p>(
        &self,
        paths: impl IntoIterator<Item = &'p [u8]>,
        head: Option<&Listing>,
    ) -> Outcome<Vec<Chosen>> {
        let mut finder = Finder::new(self.rules, self.index, head);
        for path in paths {
            finder.add(path)?;
        }
        if !finder.reasons.is_empty() {
            return Err(WriteError::Refused(finder.reasons));
        }
        let paths: Vec<Vec<u8>> = finder.found.into_iter().collect();
        self.check_size(&paths)?;
        let all: Vec<&Vec<u8>> = paths.iter().collect();
        let read = map_slice(&all, |path| self.look(path, head));
        let mut reasons = Vec::new();
        let mut chosen = Vec::with_capacity(paths.len());
        for one in read {
            match one {
                Ok(one) => chosen.push(one),
                Err(WriteError::Refused(more)) => reasons.extend(more),
                Err(other) => return Err(other),
            }
        }
        if !reasons.is_empty() {
            return Err(WriteError::Refused(reasons));
        }
        self.confirm_gone(&chosen)?;
        views::check(self, &chosen, head)?;
        Ok(chosen)
    }

    fn check_size(&self, paths: &[Vec<u8>]) -> Outcome<()> {
        let mut total = 0;
        for path in paths {
            let size = fs::symlink_metadata(full_path(self.rules, path));
            total += size.map_or(0, |metadata| metadata.len());
            if total > MOST_BYTES {
                return Err(Reason::TooLarge(path.clone()).into());
            }
        }
        Ok(())
    }

    #[allow(clippy::similar_names)] // held by the index, and HEAD
    fn look(&self, path: &[u8], head: Option<&Listing>) -> Outcome<Chosen> {
        let held = self.held(path, head);
        let file = match work_file::read(self.rules, path, held)? {
            Seen::File(file) => file,
            // A folder where the file was: the file itself is gone.
            Seen::Gone | Seen::Folder => {
                return Ok(Chosen {
                    path: path.to_vec(),
                    held,
                    new: None,
                    change: Change {
                        path: path.to_vec(),
                        new: None,
                    },
                    blob: None,
                    warning: None,
                });
            }
        };
        let mut file = file;
        let data = std::mem::take(&mut file.data);
        let blob = NewObject::new(ObjectKind::Blob, data, self.repo.hash_kind());
        let id = blob.id;
        let known = [held.index, held.head]
            .iter()
            .flatten()
            .any(|(_, old)| *old == id);
        if let Some(i) = self.index.find(path)
            && held.index.is_some_and(|old| old != (file.mode, id))
            && self.looks_clean(i, &file)
        {
            // Same file, other blob: the attributes changed. `git add` then
            // leaves the entry alone; `git commit -- path` does half of each.
            if head.is_some() {
                return Err(Reason::SafeCrlf(path.to_vec()).into());
            }
            return Ok(Chosen {
                path: path.to_vec(),
                held,
                new: held.index,
                change: Change {
                    path: path.to_vec(),
                    new: Some(self.index.entries[i].clone()),
                },
                blob: None,
                warning: None,
            });
        }
        let entry = index_file::file_entry(path, &file, id, self.clock);
        Ok(Chosen {
            path: path.to_vec(),
            held,
            new: Some((file.mode, id)),
            change: Change {
                path: path.to_vec(),
                new: Some(entry),
            },
            blob: (!known).then_some(blob),
            warning: file.warning,
        })
    }

    /// The stat data says that this file is the staged one.
    fn looks_clean(&self, i: usize, file: &WorkFile) -> bool {
        let held = &self.index.entries[i];
        let entry = &held.entry;
        #[allow(clippy::cast_possible_truncation)] // the index keeps 32 bits
        let size = entry.size == file.stat.len as u32;
        let nanos = file.nanos();
        size && entry.size != 0
            && entry.mode == file.mode
            && (entry.mtime_seconds, held.nanos) == (file.stat.mtime.0, nanos)
            && (!self.rules.trust_ctime || entry.ctime_seconds == file.stat.ctime.0)
            && entry.mtime_seconds < self.written
    }

    /// Editors save by moving a new file into place. A file must be gone twice
    /// before its deletion is taken for real.
    fn confirm_gone(&self, chosen: &[Chosen]) -> Outcome<()> {
        let gone: Vec<_> = chosen.iter().filter(|one| one.new.is_none()).collect();
        if gone.is_empty() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(30));
        for one in gone {
            let seen = work_file::read(self.rules, &one.path, one.held)?;
            if matches!(seen, Seen::File(_)) {
                return Err(WriteError::Stale(one.path.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_moved_is_looked_for_again() {
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::PermissionDenied] {
            let mut calls = 0;
            let found = again(|| {
                calls += 1;
                if calls < 3 {
                    return Err(io::Error::from(kind).into());
                }
                Ok(calls)
            });
            assert_eq!(found.unwrap(), 3);
        }
        let mut calls = 0;
        let lost: Outcome<()> = again(|| {
            calls += 1;
            Err(Reason::IndexDamaged.into())
        });
        assert!(lost.is_err() && calls == 1);
    }
}
