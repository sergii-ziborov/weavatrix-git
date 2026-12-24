//! Worktree safety summary for consumers that must not invent Git state.

use crate::{Repository, Result, State, StatusCache, StatusKind, StatusOptions, WorkStatus};

/// How the repository is attached to a working tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeKind {
    /// No worktree.
    Bare,
    /// Primary checkout whose `.git` is a directory.
    Primary,
    /// Linked worktree whose `.git` is a `gitdir:` file.
    Linked,
}

/// Coarse safety bucket. Ignored-only is not dirty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeSafetyLevel {
    /// No tracked changes and no untracked files.
    Clean,
    /// Tracked state is clean; extras are ignored only.
    IgnoredOnly,
    /// Untracked, non-ignored files exist.
    HasUntracked,
    /// Index or worktree tracked files differ from HEAD.
    DirtyTracked,
    /// Safety could not be determined (bare, I/O, submodule limits).
    Unknown,
}

/// One inspectable reason behind the summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeEvidence {
    /// Tracked path with a non-clean status.
    TrackedDirty {
        /// Exact Git path bytes.
        path: Vec<u8>,
        /// Index versus HEAD.
        index: StatusKind,
        /// Worktree versus index.
        worktree: StatusKind,
    },
    /// Sample untracked path.
    Untracked {
        /// Exact relative path bytes.
        path: Vec<u8>,
    },
    /// Sample ignored path.
    Ignored {
        /// Exact relative path bytes.
        path: Vec<u8>,
    },
    /// A gitlink was present and was not inspected.
    Submodule {
        /// Exact relative path bytes.
        path: Vec<u8>,
    },
}

/// Portable worktree safety contract for cleaners and agent worktrees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSafety {
    /// Tracked files differ from HEAD in the index or worktree.
    pub tracked_dirty: bool,
    /// Index differs from HEAD.
    pub staged_dirty: bool,
    /// Untracked, non-ignored paths.
    pub untracked_count: u64,
    /// Ignored untracked paths (directory roots counted once).
    pub ignored_count: u64,
    /// At least one gitlink exists; submodule contents were not scanned.
    pub submodule_unknown: bool,
    /// Worktree layout.
    pub kind: WorktreeKind,
    /// Coarse bucket derived from the counts.
    pub level: WorktreeSafetyLevel,
    /// Bounded evidence samples.
    pub evidence: Vec<WorktreeEvidence>,
}

impl WorktreeSafety {
    fn from_parts(kind: WorktreeKind, counts: Counts) -> Self {
        let level = if kind == WorktreeKind::Bare {
            WorktreeSafetyLevel::Unknown
        } else if counts.tracked_dirty {
            WorktreeSafetyLevel::DirtyTracked
        } else if counts.undecided {
            WorktreeSafetyLevel::Unknown
        } else if counts.untracked > 0 {
            WorktreeSafetyLevel::HasUntracked
        } else if counts.ignored > 0 {
            WorktreeSafetyLevel::IgnoredOnly
        } else {
            WorktreeSafetyLevel::Clean
        };
        Self {
            tracked_dirty: counts.tracked_dirty,
            staged_dirty: counts.staged_dirty,
            untracked_count: counts.untracked,
            ignored_count: counts.ignored,
            submodule_unknown: counts.submodule_unknown,
            kind,
            level,
            evidence: counts.evidence,
        }
    }
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // the flags of `WorktreeSafety`
struct Counts {
    tracked_dirty: bool,
    staged_dirty: bool,
    undecided: bool,
    submodule_unknown: bool,
    untracked: u64,
    ignored: u64,
    evidence: Vec<WorktreeEvidence>,
}

/// Samples kept of each kind of evidence.
const SAMPLES: u64 = 32;

impl Counts {
    fn add(&mut self, status: WorkStatus) {
        let mut tracked = 0;
        for entry in status.entries {
            match entry.worktree {
                State::Untracked => {
                    self.untracked += 1;
                    if self.untracked <= SAMPLES {
                        let path = entry.path;
                        self.evidence.push(WorktreeEvidence::Untracked { path });
                    }
                }
                State::Ignored => {
                    self.ignored += 1;
                    if self.ignored <= SAMPLES {
                        let path = entry.path;
                        self.evidence.push(WorktreeEvidence::Ignored { path });
                    }
                }
                _ => {
                    let (Some(index), Some(worktree)) =
                        (kind_of(&entry.index), kind_of(&entry.worktree))
                    else {
                        self.undecided = true;
                        self.staged_dirty |= kind_of(&entry.index)
                            .is_some_and(|kind| kind != StatusKind::Unmodified);
                        self.tracked_dirty |= self.staged_dirty;
                        continue;
                    };
                    self.staged_dirty |= index != StatusKind::Unmodified;
                    self.tracked_dirty = true;
                    tracked += 1;
                    if tracked <= SAMPLES {
                        self.evidence.push(WorktreeEvidence::TrackedDirty {
                            path: entry.path,
                            index,
                            worktree,
                        });
                    }
                }
            }
        }
    }
}

const fn kind_of(state: &State) -> Option<StatusKind> {
    Some(match state {
        State::Unmodified => StatusKind::Unmodified,
        State::Added => StatusKind::Added,
        State::Modified => StatusKind::Modified,
        State::Deleted => StatusKind::Deleted,
        State::TypeChanged => StatusKind::TypeChanged,
        State::Unmerged(_) => StatusKind::Unmerged,
        _ => return None,
    })
}

impl Repository {
    /// Classify the worktree without launching Git.
    ///
    /// Bare repositories return [`WorktreeSafetyLevel::Unknown`], and so does
    /// a work tree with a path that cannot be decided. Untracked and ignored
    /// paths are counted as `git status --ignored` lists them.
    pub fn worktree_safety(&self) -> Result<WorktreeSafety> {
        let kind = worktree_kind(self);
        let mut counts = Counts::default();
        if self.work_dir().is_none() {
            return Ok(WorktreeSafety::from_parts(kind, counts));
        }
        let options = StatusOptions {
            ignored: true,
            ..StatusOptions::default()
        };
        counts.add(self.work_status(&options, &mut StatusCache::default())?);
        for entry in self.index_or_empty()?.entries() {
            if entry.mode & 0o170_000 == 0o160_000 {
                counts.submodule_unknown = true;
                counts.evidence.push(WorktreeEvidence::Submodule {
                    path: entry.path.clone(),
                });
            }
        }
        Ok(WorktreeSafety::from_parts(kind, counts))
    }
}

/// A submodule also has a `.git` file; only a linked work tree has a common
/// folder elsewhere.
fn worktree_kind(repository: &Repository) -> WorktreeKind {
    let Some(work_dir) = repository.work_dir() else {
        return WorktreeKind::Bare;
    };
    if work_dir.join(".git").is_file() && repository.git_dir() != repository.common_dir() {
        WorktreeKind::Linked
    } else {
        WorktreeKind::Primary
    }
}

impl WorktreeSafety {
    /// Unknown safety used when the caller cannot open the repository.
    #[must_use]
    pub fn unknown() -> Self {
        Self::from_parts(WorktreeKind::Bare, Counts::default())
    }
}
