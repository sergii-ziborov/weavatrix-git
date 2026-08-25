//! Dependency-free, **read-only** Git repository intelligence.
//!
//! The Rust library, CLI, and optional MCP/npm server all parse repository
//! storage directly. They never launch Git, execute hooks, contact remotes,
//! check out files, or mutate a repository. There is no write API.

mod acceleration;
mod backend;
mod bitmap;
mod cache;
mod commit_graph;
mod diff;
mod error;
mod gitignore;
mod history;
mod index;
mod inflate;
mod layout;
mod loose;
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
mod worktree_safety;
mod worktree_walk;

pub use backend::{MemoryObjectBackend, ObjectBackend};
pub use commit_graph::PathBloom;
pub use diff::{ChangeKind, TreeChange};
pub use error::{GitError, Result};
pub use history::{HistoryOptions, HistoryRecord};
pub use index::{Index, IndexEntry};
pub use object::{Commit, CommitMetadata, Object, ObjectKind, Signature, Tag};
pub use oid::{HashKind, ObjectId};
pub use reflog::ReflogEntry;
pub use refs::{Head, Reference};
pub use repository::{Limits, Repository};
pub use repository_set::{RepositoryHistory, RepositoryId, RepositorySet, SharedCommit};
pub use repository_set_query::{RepositoryChangeSet, RepositorySnapshot, RepositoryTimelineEntry};
pub use revwalk::RevWalk;
pub use snapshot::{CommitSnapshot, SnapshotEntry};
pub use status::{StatusEntry, StatusKind};
pub use tree::{EntryKind, Tree, TreeEntry};
pub use worktree_safety::{WorktreeEvidence, WorktreeKind, WorktreeSafety, WorktreeSafetyLevel};
