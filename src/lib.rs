//! Dependency-free Git repository intelligence, **read-only** by default.
//!
//! The Rust library, CLI, and optional MCP/npm server all parse repository
//! storage directly. They never launch Git, execute hooks, contact remotes, or
//! check out files.
//!
//! Read-only by default: without the feature `write` there is no write API,
//! and the CLI, the MCP server and the npm package never write. The feature
//! adds the module `write` with stage, unstage and local commit; no network,
//! hooks, filters or signing. See `docs/write.md`.
//!
//! Work-tree status, line diffs and branches are described in
//! `docs/worktree.md`.

mod acceleration;
mod ahead_behind;
mod attributes;
mod backend;
mod bitmap;
mod branches;
mod cache;
mod commit_graph;
mod config;
mod diff;
mod eol;
mod error;
mod file_diff;
mod glob;
mod hash;
mod history;
mod ignore;
mod index;
mod inflate;
mod layout;
mod line_diff;
mod loose;
mod mark;
#[cfg(feature = "mcp")]
pub mod mcp;
mod midx;
mod object;
mod oid;
mod pack;
mod parallel;
mod reflog;
mod refs;
mod repository;
mod repository_set;
mod repository_set_query;
mod revwalk;
mod snapshot;
mod status;
mod store;
mod tree;
mod undecided;
mod work_rules;
mod worktree_safety;
#[cfg(feature = "write")]
pub mod write;

/// The README's Rust examples, compiled by `cargo test --doc --all-features`.
#[cfg(all(doctest, feature = "write"))]
#[doc = include_str!("../README.md")]
struct Readme;

pub use ahead_behind::Tracking;
pub use backend::{MemoryObjectBackend, ObjectBackend};
pub use branches::{Branch, BranchKind, BranchOptions, Upstream};
pub use commit_graph::PathBloom;
pub use config::SystemConfig;
pub use diff::{ChangeKind, TreeChange};
pub use error::{GitError, Result};
pub use file_diff::{DiffBody, DiffFile, FileDiff};
pub use history::{HistoryOptions, HistoryRecord};
pub use index::{Index, IndexEntry};
pub use line_diff::{DiffLine, Hunk, LineDiffOptions, LineEnd, LineKind};
pub use mark::{MarkScope, RepoMark};
pub use object::{Commit, CommitMetadata, Object, ObjectKind, Signature, Tag};
pub use oid::{HashKind, ObjectId};
pub use reflog::ReflogEntry;
pub use refs::{Head, Reference};
pub use repository::{Limits, OpenOptions, Repository};
pub use repository_set::{RepositoryHistory, RepositoryId, RepositorySet, SharedCommit};
pub use repository_set_query::{RepositoryChangeSet, RepositorySnapshot, RepositoryTimelineEntry};
pub use revwalk::RevWalk;
pub use snapshot::{CommitSnapshot, SnapshotEntry};
pub use status::{
    Conflict, PathStatus, State, StatusCache, StatusEntry, StatusKind, StatusOptions, Untracked,
    WorkStatus,
};
pub use tree::{EntryKind, Tree, TreeEntry};
pub use undecided::Undecided;
pub use worktree_safety::{WorktreeEvidence, WorktreeKind, WorktreeSafety, WorktreeSafetyLevel};
