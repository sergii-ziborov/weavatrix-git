//! What a caller can bound and choose.

use crate::SystemConfig;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_object_bytes: usize,
    pub max_delta_depth: usize,
    pub max_ref_depth: usize,
    pub max_tree_depth: usize,
    pub max_tree_entries: usize,
    pub max_history_commits: usize,
    pub max_parents: usize,
    pub object_cache_bytes: usize,
    pub delta_cache_bytes: usize,
    pub max_bitmap_objects: usize,
    pub max_reflog_entries: usize,
    pub max_index_entries: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_object_bytes: 512 * 1024 * 1024,
            max_delta_depth: 64,
            max_ref_depth: 16,
            max_tree_depth: 256,
            max_tree_entries: 5_000_000,
            max_history_commits: 1_000_000,
            max_parents: 256,
            object_cache_bytes: 32 * 1024 * 1024,
            delta_cache_bytes: 16 * 1024 * 1024,
            max_bitmap_objects: 10_000_000,
            max_reflog_entries: 1_000_000,
            max_index_entries: 10_000_000,
        }
    }
}

/// How to open a repository for work-tree reads.
#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    pub limits: Limits,
    /// Where git's system settings are; `core.autocrlf` often lives only there.
    pub system_config: SystemConfig,
}
