//! What a caller asks for and gets back.

use super::pick::HunkPick;
use crate::ObjectId;

/// When a commit is made. The zone is the caller's to know; `std` cannot tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitTime {
    pub seconds: i64,
    pub offset_minutes: i16,
}

/// The committer always comes from the environment and the config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    FromConfig,
    Given { name: String, email: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// The index as it is.
    Staged,
    /// HEAD plus these; other staged work stays staged.
    Only(Vec<Pick>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The whole work file, or its deletion. `dir/` takes all changes below it.
    Path(Vec<u8>),
    Hunks(HunkPick),
}

/// What to do with a chosen file that was staged and then changed again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartlyStaged {
    #[default]
    Refuse,
    /// Commit the work file; the staged version is given up.
    TakeWorkFile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRequest {
    pub message: String,
    pub author: Author,
    pub time: CommitTime,
    pub what: What,
    pub partly_staged: PartlyStaged,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageDone {
    /// Paths whose staged content or mode is now another one.
    pub changed: Vec<Vec<u8>>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDone {
    pub id: ObjectId,
    pub tree: ObjectId,
    pub parent: Option<ObjectId>,
    /// Short branch name; `None` on a detached HEAD.
    pub branch: Option<String>,
    pub warnings: Vec<String>,
}
