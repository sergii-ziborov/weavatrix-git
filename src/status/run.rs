//! Join the three sides: HEAD, index and work tree.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    Conflict, PathStatus, State, StatusCache, StatusOptions, Undecided, Untracked, WorkStatus,
    compare, context::Scan, gathered::Gathered, head, stat,
};
use crate::{
    Index, ObjectId, Repository, Result,
    work_rules::{self, WorkRules},
};

/// A git path as a relative path the file system accepts.
pub(crate) fn safe_text(path: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(path)
}

impl Repository {
    /// What `git status` would say, without starting git or writing anything.
    pub fn work_status(
        &self,
        options: &StatusOptions,
        cache: &mut StatusCache,
    ) -> Result<WorkStatus> {
        let index = self.index_or_empty()?;
        let copy = work_rules::index_copy(self, &index);
        let rules = WorkRules::load(self, &copy)?;
        let untracked = match options.untracked {
            Untracked::FromConfig => match rules.config.get("status.showuntrackedfiles") {
                Some("no") => Untracked::No,
                Some("all") => Untracked::All,
                _ => Untracked::Normal,
            },
            chosen => chosen,
        };
        let scan = Scan::new(&rules, &index, options, untracked, cache, seconds_now());
        let mut found = scan.run()?;
        missed(&scan, &mut found);
        let remember = std::mem::take(&mut found.remember);
        let staged = head::staged(self, &index)?;
        let status = join(&index, staged, found);
        cache.known.extend(remember);
        Ok(status)
    }
}

/// A digest of names, sizes and times in the work tree, without reading files.
pub(crate) fn fingerprint(repo: &Repository) -> Result<u64> {
    let index = repo.index_or_empty()?;
    let copy = work_rules::index_copy(repo, &index);
    let rules = WorkRules::load(repo, &copy)?;
    let options = StatusOptions {
        // A size of 0 keeps every comparison from reading a file.
        max_file_bytes: 0,
        ..StatusOptions::default()
    };
    let cache = StatusCache::default();
    let scan = Scan::new(&rules, &index, &options, Untracked::All, &cache, 0);
    Ok(scan.run()?.digest)
}

fn seconds_now() -> u32 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    #[allow(clippy::cast_possible_truncation)]
    let seconds = since.unwrap_or_default().as_secs() as u32;
    seconds
}

/// Entries the folder listings did not meet: gone, or named in another form.
fn missed(scan: &Scan<'_>, found: &mut Gathered) {
    let entries = scan.index.entries();
    let mut met = vec![false; entries.len()];
    for i in &found.matched {
        met[*i] = true;
    }
    let mut absent = None;
    for (i, entry) in entries.iter().enumerate() {
        if met[i] || entry.stage > 0 || entry.assume_valid {
            continue;
        }
        if entry.skip_worktree && (!scan.rules.sparse || left_out(scan, &entry.path, &mut absent)) {
            continue;
        }
        let state = if std::str::from_utf8(&entry.path).is_err() {
            State::Undecided(Undecided::NameNotUnicode)
        } else if found.links.iter().any(|link| below(&entry.path, link)) {
            State::Deleted
        } else {
            let full = scan.full(&entry.path);
            match fs::symlink_metadata(&full) {
                Ok(metadata) => {
                    let stat = stat::of(&metadata, || full.clone());
                    compare::entry(scan, i, stat, &full, found)
                }
                Err(error) if gone(&error) => State::Deleted,
                Err(_) => State::Undecided(Undecided::Unreadable),
            }
        };
        if state != State::Unmodified {
            found.changed.push((i, state));
        }
    }
}

/// A sparse checkout left this file out: it is not on disk. `absent` is the
/// last folder that was found missing, since whole folders are left out.
fn left_out(scan: &Scan<'_>, path: &[u8], absent: &mut Option<Vec<u8>>) -> bool {
    if absent.as_ref().is_some_and(|folder| below(path, folder)) {
        return true;
    }
    let missing = |path: &[u8]| {
        let found = fs::symlink_metadata(scan.full(path));
        found.is_err_and(|error| gone(&error))
    };
    if !missing(path) {
        return false;
    }
    let slashes = path.iter().enumerate().filter(|(_, byte)| **byte == b'/');
    let folder = slashes.map(|(at, _)| &path[..at]).find(|at| missing(at));
    *absent = folder.map(<[u8]>::to_vec);
    true
}

fn below(path: &[u8], folder: &[u8]) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.first() == Some(&b'/'))
}

fn gone(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

type Row = (State, State, Option<ObjectId>);

fn join(index: &Index, staged: Vec<head::Staged>, found: Gathered) -> WorkStatus {
    let clean = || (State::Unmodified, State::Unmodified, None);
    let mut rows: BTreeMap<Vec<u8>, Row> = BTreeMap::new();
    for change in staged {
        let moved = matches!(change.state, State::Added | State::Deleted);
        let row = rows.entry(change.path).or_insert_with(clean);
        row.0 = change.state;
        row.2 = moved.then_some(change.id);
    }
    for (i, state) in found.changed {
        let path = index.entries()[i].path.clone();
        rows.entry(path).or_insert_with(clean).1 = state;
    }
    for (path, conflict) in conflicts(index) {
        let state = State::Unmerged(conflict);
        rows.insert(path, (state.clone(), state, None));
    }
    for (path, why) in found.odd {
        let state = State::Undecided(why);
        rows.insert(path, (state.clone(), state, None));
    }
    let mut status = WorkStatus {
        files_seen: found.seen,
        files_hashed: found.hashed,
        ..WorkStatus::default()
    };
    for (path, (index, worktree, id)) in rows {
        if let Some(id) = id {
            status.ids.push((status.entries.len(), id));
        }
        status.entries.push(PathStatus {
            path,
            index,
            worktree,
        });
    }
    for (mut paths, state) in [
        (found.untracked, State::Untracked),
        (found.ignored, State::Ignored),
    ] {
        paths.retain(|path| !names_a_file(index, path));
        paths.sort_unstable();
        status
            .entries
            .extend(paths.into_iter().map(|path| PathStatus {
                path,
                index: state.clone(),
                worktree: state.clone(),
            }));
    }
    status
}

/// A folder standing where the index has a file is not listed: git drops an
/// untracked name that, without its slash, is an index entry.
fn names_a_file(index: &Index, path: &[u8]) -> bool {
    path.strip_suffix(b"/").is_some_and(|name| {
        let at = index.entries().get(index.lower_bound(name));
        at.is_some_and(|entry| entry.path == name)
    })
}

fn conflicts(index: &Index) -> BTreeMap<Vec<u8>, Conflict> {
    let mut stages: BTreeMap<Vec<u8>, u8> = BTreeMap::new();
    for entry in index.entries().iter().filter(|entry| entry.stage > 0) {
        *stages.entry(entry.path.clone()).or_default() |= 1 << (entry.stage - 1);
    }
    stages
        .into_iter()
        .map(|(path, mask)| {
            let conflict = match mask {
                1 => Conflict::BothDeleted,
                2 => Conflict::AddedByUs,
                3 => Conflict::DeletedByThem,
                4 => Conflict::AddedByThem,
                5 => Conflict::DeletedByUs,
                6 => Conflict::BothAdded,
                _ => Conflict::BothModified,
            };
            (path, conflict)
        })
        .collect()
}
