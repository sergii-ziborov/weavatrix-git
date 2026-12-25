//! Why the engine leaves a write to git or to the user.

use std::{fmt, path::PathBuf};

use crate::{GitError, ObjectId, Undecided};

/// One thing that stops a write. Nothing was changed.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    Bare,
    /// This hook would have to run.
    Hook(String),
    HooksPathUnclear,
    SignedCommits,
    CleanFilter(Vec<u8>),
    Ident(Vec<u8>),
    Encoding(Vec<u8>),
    /// `core.safecrlf` forbids it, or the line ends to store are not certain.
    SafeCrlf(Vec<u8>),
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
    SquashMessage,
    Unmerged(Vec<u8>),
    SplitIndex,
    SparseIndex,
    SparseCheckout,
    IndexExtension(String),
    IndexDamaged,
    Reftable,
    Sha256,
    RepositoryExtension(String),
    CommitEncoding(String),
    CleanupMode(String),
    Submodule(Vec<u8>),
    NestedRepository(Vec<u8>),
    Alternates(PathBuf),
    /// The work tree and the repository do not name each other.
    WorkTreeUnproven(String),
    ReplaceRefs,
    SharedRepository,
    ConfigIncomplete(String),
    /// This environment variable changes what git would do.
    Environment(String),
    SymbolicBranch(String),
    RefConflict(String),
    NoIdentity,
    EmptyMessage,
    NothingToCommit,
    NotFound(Vec<u8>),
    IgnoredPath(Vec<u8>),
    /// Staged, and then changed again.
    PartlyStaged(Vec<u8>),
    UnsafeName(Vec<u8>),
    /// A file where the index has a folder, or the other way round, or another
    /// spelling of a name that is staged.
    NameClash(Vec<u8>),
    /// Staged under a name that differs from HEAD's in letter case only. The
    /// commit of this path alone would hold both names; commit all that is
    /// staged instead.
    CaseRename(Vec<u8>),
    /// Chosen as a whole and by its hunks.
    PickedTwice(Vec<u8>),
    TooLarge(Vec<u8>),
    /// `git update-index --assume-unchanged` hides changes of this path.
    AssumeUnchanged(Vec<u8>),
    /// Not the content that was picked, or still being written.
    Changed(Vec<u8>),
    /// Never removed by this crate: another program may be at work.
    Locked {
        path: PathBuf,
        age_seconds: Option<u64>,
    },
}

impl Reason {
    /// True: run git instead. False: the user has to act first.
    #[must_use]
    pub const fn git_can_do_it(&self) -> bool {
        !matches!(
            self,
            Self::Bare
                | Self::IndexDamaged
                | Self::NoIdentity
                | Self::EmptyMessage
                | Self::NothingToCommit
                | Self::NotFound(_)
                | Self::IgnoredPath(_)
                | Self::PartlyStaged(_)
                | Self::UnsafeName(_)
                | Self::CaseRename(_)
                | Self::PickedTwice(_)
                | Self::Changed(_)
                // `git add` passes over such a path without a word.
                | Self::AssumeUnchanged(_)
                | Self::Locked { .. }
        )
    }

    pub(super) fn undecided(path: &[u8], why: &Undecided) -> Self {
        let path = path.to_vec();
        match why {
            Undecided::Submodule => Self::Submodule(path),
            Undecided::Filter(_) => Self::CleanFilter(path),
            Undecided::Ident => Self::Ident(path),
            Undecided::Encoding(_) => Self::Encoding(path),
            Undecided::ConfigUnknown => Self::ConfigIncomplete("core.autocrlf".to_owned()),
            Undecided::TooLarge => Self::TooLarge(path),
            Undecided::NameNotUnicode => Self::UnsafeName(path),
            Undecided::MissingObject | Undecided::Unreadable => Self::Changed(path),
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut about =
            |text: &str, path: &[u8]| write!(out, "{text}: {}", String::from_utf8_lossy(path));
        match self {
            Self::CleanFilter(path) => about("a filter (such as LFS) must run", path),
            Self::Ident(path) => about("the ident attribute is set", path),
            Self::Encoding(path) => about("the file needs an encoding change", path),
            Self::SafeCrlf(path) => about("line ends would not survive a round trip", path),
            Self::Unmerged(path) => about("merge conflict", path),
            Self::Submodule(path) => about("submodule change", path),
            Self::NestedRepository(path) => about("another repository is inside", path),
            Self::NotFound(path) => about("no such path", path),
            Self::IgnoredPath(path) => about("the path is ignored", path),
            Self::PartlyStaged(path) => about("staged and then changed again", path),
            Self::UnsafeName(path) => about("git does not allow this name", path),
            Self::NameClash(path) => about("the name clashes with another", path),
            Self::CaseRename(path) => about("renamed in letter case only", path),
            Self::PickedTwice(path) => about("chosen as a whole and by hunks", path),
            Self::TooLarge(path) => about("the file is too large", path),
            Self::AssumeUnchanged(path) => about("marked assume-unchanged", path),
            Self::Changed(path) => about("the file changed meanwhile", path),
            Self::Hook(name) => write!(out, "the hook {name} must run"),
            Self::Locked { path, age_seconds } => {
                write!(out, "locked by {}", path.display())?;
                age_seconds.map_or(Ok(()), |age| write!(out, ", {age} s old"))
            }
            Self::IndexExtension(name) => write!(out, "unknown index extension {name}"),
            Self::RepositoryExtension(name) => write!(out, "repository extension {name}"),
            Self::CommitEncoding(name) => write!(out, "commit encoding {name}"),
            Self::CleanupMode(name) => write!(out, "commit.cleanup is {name}"),
            Self::Alternates(path) => write!(out, "alternate objects at {}", path.display()),
            Self::WorkTreeUnproven(why) => write!(out, "the work tree is unclear: {why}"),
            Self::ConfigIncomplete(why) => write!(out, "the config is not fully known: {why}"),
            Self::Environment(name) => write!(out, "the environment sets {name}"),
            Self::SymbolicBranch(name) => write!(out, "HEAD points at {name}"),
            Self::RefConflict(name) => write!(out, "the branch name {name} clashes with another"),
            plain => out.write_str(plain.fixed_text()),
        }
    }
}

impl Reason {
    const fn fixed_text(&self) -> &'static str {
        match self {
            Self::Bare => "a bare repository has no work tree",
            Self::HooksPathUnclear => "the hooks folder is unclear",
            Self::SignedCommits => "commits must be signed",
            Self::Merge => "a merge is in progress",
            Self::Rebase => "a rebase is in progress",
            Self::CherryPick => "a cherry-pick is in progress",
            Self::Revert => "a revert is in progress",
            Self::Bisect => "a bisect is in progress",
            Self::SquashMessage => "a squash merge waits for its commit",
            Self::SplitIndex => "the index is split",
            Self::SparseIndex => "the index is sparse",
            Self::SparseCheckout => "the checkout is sparse",
            Self::IndexDamaged => "the index is damaged",
            Self::Reftable => "refs are kept in reftables",
            Self::Sha256 => "SHA-256 repositories are read only here",
            Self::ReplaceRefs => "replaced or grafted objects",
            Self::SharedRepository => "core.sharedRepository is set",
            Self::NoIdentity => "user.name or user.email is not set",
            Self::EmptyMessage => "the message is empty",
            Self::NothingToCommit => "nothing to commit",
            _ => "not supported",
        }
    }
}

/// The answer of `can_stage` and `can_commit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Reasons(Vec<Reason>),
}

#[non_exhaustive]
#[derive(Debug)]
pub enum WriteError {
    /// Nothing was changed.
    Refused(Vec<Reason>),
    /// The file is not what was picked, or it kept changing. Nothing was changed.
    Stale(Vec<u8>),
    /// Another program moved the branch. Nothing was changed.
    RefMoved {
        expected: Option<ObjectId>,
        found: Option<ObjectId>,
    },
    /// The repository holds other content under an id we would write.
    IdCollision(ObjectId),
    /// The chosen files are staged, but the branch did not move. Commit again.
    IndexStagedRefNotMoved(std::io::Error),
    /// Nothing but unused objects was written.
    Git(GitError),
}

impl fmt::Display for WriteError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(reasons) => {
                for (i, reason) in reasons.iter().enumerate() {
                    write!(out, "{}{reason}", if i > 0 { "; " } else { "" })?;
                }
                Ok(())
            }
            Self::Stale(path) => write!(
                out,
                "the file changed meanwhile: {}",
                String::from_utf8_lossy(path)
            ),
            Self::RefMoved { .. } => out.write_str("the branch moved meanwhile"),
            Self::IdCollision(id) => write!(out, "object {id} exists with other content"),
            Self::IndexStagedRefNotMoved(error) => {
                write!(out, "staged, but the branch did not move: {error}")
            }
            Self::Git(error) => error.fmt(out),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::IndexStagedRefNotMoved(error) => Some(error),
            Self::Git(error) => Some(error),
            _ => None,
        }
    }
}

impl From<GitError> for WriteError {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

impl From<std::io::Error> for WriteError {
    fn from(error: std::io::Error) -> Self {
        Self::Git(GitError::Io(error))
    }
}

impl From<Reason> for WriteError {
    fn from(reason: Reason) -> Self {
        Self::Refused(vec![reason])
    }
}

pub(super) type Outcome<T> = std::result::Result<T, WriteError>;

/// A refusal that names each reason once.
pub(super) fn refused(mut reasons: Vec<Reason>) -> WriteError {
    let mut seen = Vec::new();
    reasons.retain(|reason| {
        let new = !seen.contains(reason);
        seen.push(reason.clone());
        new
    });
    WriteError::Refused(reasons)
}

/// Collect a refusal, so the caller hears of all of them at once.
pub(super) fn keep<T>(result: Outcome<T>, reasons: &mut Vec<Reason>) -> Outcome<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(WriteError::Refused(more)) => {
            reasons.extend(more);
            Ok(None)
        }
        Err(other) => Err(other),
    }
}
