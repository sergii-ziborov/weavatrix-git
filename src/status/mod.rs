//! The work-tree status, row for row what `git status --porcelain=v1` says.

mod cache;
mod compare;
mod context;
mod gathered;
mod head;
mod legacy;
mod queue;
mod run;
pub(crate) mod stat;
mod untracked;
mod walk;

pub use cache::StatusCache;
pub use legacy::{StatusEntry, StatusKind};
pub(crate) use run::{fingerprint, safe_text};

use crate::{ObjectId, Undecided};

/// One column of a status row.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Unmodified,
    Added,
    Modified,
    Deleted,
    TypeChanged,
    Unmerged(Conflict),
    Untracked,
    Ignored,
    /// git might call this changed or not; never treat it as clean.
    Undecided(Undecided),
}

/// Which sides of a merge conflict exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    BothDeleted,
    AddedByUs,
    DeletedByThem,
    AddedByThem,
    DeletedByUs,
    BothAdded,
    BothModified,
}

/// How untracked paths are listed, as in `git status --untracked-files`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Untracked {
    No,
    #[default]
    Normal,
    All,
    /// `status.showUntrackedFiles`, else `Normal`.
    FromConfig,
}

#[derive(Clone, Debug)]
pub struct StatusOptions {
    pub untracked: Untracked,
    /// Also list ignored paths, as `git status --ignored` does.
    pub ignored: bool,
    /// Scan threads; 0 picks up to 8.
    pub workers: usize,
    /// A larger file whose content would be needed is `Undecided(TooLarge)`.
    pub max_file_bytes: u64,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            untracked: Untracked::Normal,
            ignored: false,
            workers: 0,
            max_file_bytes: 512 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathStatus {
    /// Git path bytes; a folder ends with `/`.
    pub path: Vec<u8>,
    /// Index against HEAD.
    pub index: State,
    /// Work tree against the index.
    pub worktree: State,
}

/// Tracked rows, then untracked, then ignored, each in path order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkStatus {
    pub entries: Vec<PathStatus>,
    pub files_seen: u64,
    pub files_hashed: u64,
    /// Row and blob of staged additions and deletions.
    ids: Vec<(usize, ObjectId)>,
}

impl WorkStatus {
    /// The bytes of `git -c status.renames=false status --porcelain=v1 -z`,
    /// or `None` when a row is undecided.
    #[must_use]
    pub fn porcelain_v1_z(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for entry in &self.entries {
            let (index, worktree) = letters(&entry.index, &entry.worktree)?;
            out.extend([index, worktree, b' ']);
            out.extend(&entry.path);
            out.push(0);
        }
        Some(out)
    }

    pub fn undecided(&self) -> impl Iterator<Item = &PathStatus> {
        self.entries.iter().filter(|entry| {
            matches!(entry.index, State::Undecided(_))
                || matches!(entry.worktree, State::Undecided(_))
        })
    }

    /// Rows `(deleted, added)` that hold the same content. A hint: the status
    /// itself shows a rename as a deletion and an addition.
    #[must_use]
    pub fn exact_renames(&self) -> Vec<(usize, usize)> {
        let has = |row: usize, state: State| self.entries[row].index == state;
        let mut added: Vec<_> = self
            .ids
            .iter()
            .filter(|(row, _)| has(*row, State::Added))
            .collect();
        let mut pairs = Vec::new();
        for (row, id) in &self.ids {
            if has(*row, State::Deleted)
                && let Some(at) = added.iter().position(|(_, other)| other == id)
            {
                pairs.push((*row, added.remove(at).0));
            }
        }
        pairs
    }
}

fn letters(index: &State, worktree: &State) -> Option<(u8, u8)> {
    if let State::Unmerged(conflict) = index {
        return Some(match conflict {
            Conflict::BothDeleted => (b'D', b'D'),
            Conflict::AddedByUs => (b'A', b'U'),
            Conflict::DeletedByThem => (b'U', b'D'),
            Conflict::AddedByThem => (b'U', b'A'),
            Conflict::DeletedByUs => (b'D', b'U'),
            Conflict::BothAdded => (b'A', b'A'),
            Conflict::BothModified => (b'U', b'U'),
        });
    }
    let letter = |state: &State| match state {
        State::Unmodified => Some(b' '),
        State::Added => Some(b'A'),
        State::Modified => Some(b'M'),
        State::Deleted => Some(b'D'),
        State::TypeChanged => Some(b'T'),
        State::Untracked => Some(b'?'),
        State::Ignored => Some(b'!'),
        State::Unmerged(_) => Some(b'U'),
        State::Undecided(_) => None,
    };
    Some((letter(index)?, letter(worktree)?))
}
