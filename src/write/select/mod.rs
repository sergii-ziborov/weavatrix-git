//! From the paths a caller names to exact index paths, one by one.

mod spelling;
mod way;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs, io,
};

use super::{
    names,
    reason::{Outcome, Reason},
    trees::Listing,
    work_file::full_path,
};
use crate::{
    PathStatus, State, StatusCache, StatusOptions, Untracked, WorkStatus,
    index::raw::RawIndex,
    status::stat::{self, Kind},
    work_rules::WorkRules,
};

pub(super) use spelling::{fold, folds};
use way::Above;

pub(super) struct Finder<'a> {
    rules: &'a WorkRules<'a>,
    index: &'a RawIndex,
    /// HEAD's files, where a commit is being made.
    head: Option<&'a Listing>,
    pub(super) found: BTreeSet<Vec<u8>>,
    pub(super) reasons: Vec<Reason>,
    above: HashMap<Vec<u8>, Above>,
    listings: HashMap<Vec<u8>, HashSet<String>>,
    /// Index files and folders by their folded names.
    spellings: Option<HashMap<String, BTreeSet<Vec<u8>>>>,
    status: Option<WorkStatus>,
}

impl<'a> Finder<'a> {
    pub(super) fn new(
        rules: &'a WorkRules<'a>,
        index: &'a RawIndex,
        head: Option<&'a Listing>,
    ) -> Self {
        Self {
            rules,
            index,
            head,
            found: BTreeSet::new(),
            reasons: Vec::new(),
            above: HashMap::new(),
            listings: HashMap::new(),
            spellings: None,
            status: None,
        }
    }

    fn stop(&mut self, reason: Reason) {
        if !self.reasons.contains(&reason) {
            self.reasons.push(reason);
        }
    }

    /// A path from the caller; `dir/` or a folder's name takes all below it.
    pub(super) fn add(&mut self, path: &[u8]) -> Outcome<()> {
        let folder = path.ends_with(b"/");
        let bare = path.strip_suffix(b"/").unwrap_or(path);
        if let Err(reason) = names::check(self.rules, bare) {
            self.stop(reason);
            return Ok(());
        }
        if !folder && (self.tracked(bare) || self.in_head(bare)) {
            self.file(bare, false);
            return Ok(());
        }
        let full = full_path(self.rules, bare);
        let on_disk = match fs::symlink_metadata(&full) {
            Ok(metadata) => Some(stat::of(&metadata, || full.clone()).kind),
            Err(error) if gone(&error) => None,
            Err(error) => return Err(error.into()),
        };
        if folder || on_disk == Some(Kind::Folder) {
            return self.below(bare, on_disk);
        }
        if on_disk.is_none() && self.spelled(bare).is_none() {
            self.stop(Reason::NotFound(bare.to_vec()));
        } else {
            self.file(bare, false);
        }
        Ok(())
    }

    fn tracked(&self, path: &[u8]) -> bool {
        let entries = &self.index.entries;
        let at = entries.partition_point(|held| held.entry.path.as_slice() < path);
        entries.get(at).is_some_and(|held| held.entry.path == path)
    }

    fn in_head(&self, path: &[u8]) -> bool {
        self.head.is_some_and(|head| head.contains_key(path))
    }

    /// Everything that differs below a folder.
    fn below(&mut self, folder: &[u8], on_disk: Option<Kind>) -> Outcome<()> {
        if self.status.is_none() {
            let options = StatusOptions {
                untracked: Untracked::All,
                ..StatusOptions::default()
            };
            let status = self
                .rules
                .repo
                .work_status(&options, &mut StatusCache::default())?;
            self.status = Some(status);
        }
        let prefix = [folder, b"/"].concat();
        let inside = |path: &[u8]| {
            path.get(..prefix.len()).is_some_and(|start| {
                start == prefix || (self.rules.ignore_case && start.eq_ignore_ascii_case(&prefix))
            })
        };
        let status = self.status.as_ref().expect("just filled");
        let rows: Vec<PathStatus> = status
            .entries
            .iter()
            .filter(|row| inside(&row.path))
            .cloned()
            .collect();
        let known = self
            .index
            .entries
            .iter()
            .any(|held| inside(&held.entry.path));
        let in_head = |head: &Listing| head.keys().any(|path| inside(path));
        if rows.is_empty() && !known && !self.head.is_some_and(in_head) {
            if on_disk != Some(Kind::Folder) {
                self.stop(Reason::NotFound(folder.to_vec()));
            } else if self.ignored(folder, true) {
                self.stop(Reason::IgnoredPath(folder.to_vec()));
            } else if full_path(self.rules, folder).join(".git").exists() {
                self.stop(Reason::NestedRepository(folder.to_vec()));
            } else if self.head.is_some() {
                // `git add` takes an empty folder for nothing, a commit does not.
                self.stop(Reason::NotFound(folder.to_vec()));
            }
        }
        for row in rows {
            self.row(row);
        }
        Ok(())
    }

    fn row(&mut self, row: PathStatus) {
        // A commit also takes what is staged below the folder.
        let staged = self.head.is_some() && row.index != State::Unmodified;
        match (&row.worktree, &row.index) {
            (State::Undecided(why), _) | (_, State::Undecided(why)) => {
                self.stop(Reason::undecided(&row.path, why));
            }
            (State::Unmerged(_), _) => self.stop(Reason::Unmerged(row.path)),
            (State::Unmodified, _) if !staged => {}
            _ if row.path.ends_with(b"/") => self.stop(Reason::NestedRepository(row.path)),
            _ => match names::check(self.rules, &row.path) {
                Err(reason) => self.stop(reason),
                Ok(()) => self.file(&row.path, true),
            },
        }
    }

    /// One file, there or gone. `listed`: the status named it, so it is not
    /// ignored.
    fn file(&mut self, path: &[u8], listed: bool) {
        let path = match self.spelled(path) {
            Some(Ok(path)) => path,
            Some(Err(reason)) => return self.stop(reason),
            // Staged as deleted, or left out of the index: HEAD knows the name.
            None if self.in_head(path) => path.to_vec(),
            None => match self.on_disk(path) {
                Ok(path) => path,
                Err(reason) => return self.stop(reason),
            },
        };
        if names::is_module_list(&path) {
            return self.stop(Reason::Submodule(path));
        }
        if let Some(reason) = self.entry_reason(&path).or_else(|| self.in_the_way(&path)) {
            return self.stop(reason);
        }
        let known = self.tracked(&path) || self.in_head(&path);
        if !known && !listed && self.ignored(&path, false) {
            return self.stop(Reason::IgnoredPath(path));
        }
        self.found.insert(path);
    }

    fn entry_reason(&self, path: &[u8]) -> Option<Reason> {
        let entries = &self.index.entries;
        let at = entries.partition_point(|held| held.entry.path.as_slice() < path);
        let held = entries.get(at).filter(|held| held.entry.path == path);
        if let Some(held) = held {
            let entry = &held.entry;
            return if entry.stage > 0 {
                Some(Reason::Unmerged(path.to_vec()))
            } else if entry.mode == 0o160_000 {
                Some(Reason::Submodule(path.to_vec()))
            } else if entry.skip_worktree {
                Some(Reason::SparseCheckout)
            } else if entry.assume_valid {
                Some(Reason::AssumeUnchanged(path.to_vec()))
            } else {
                None
            };
        }
        let mode = self.head.and_then(|head| head.get(path))?.0;
        (mode == 0o160_000).then(|| Reason::Submodule(path.to_vec()))
    }
}

fn gone(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}
