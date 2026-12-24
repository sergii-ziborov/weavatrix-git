//! The index file, with the stat data a status needs.

mod entry;
mod extensions;
#[cfg(feature = "write")]
pub(crate) mod raw;

use std::{
    fs,
    sync::{Arc, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) use extensions::CacheTree;

use crate::{GitError, ObjectId, Repository, Result, error::invalid, hash::Hasher};
use entry::read_u32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub ctime_seconds: u32,
    pub mtime_seconds: u32,
    pub mode: u32,
    pub size: u32,
    pub id: ObjectId,
    pub stage: u8,
    pub assume_valid: bool,
    pub skip_worktree: bool,
    pub intent_to_add: bool,
    pub path: Vec<u8>,
}

/// The stat fields that `IndexEntry` does not carry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EntryStat {
    pub ctime_nanos: u32,
    pub mtime_nanos: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    version: u32,
    entries: Vec<IndexEntry>,
    stats: Vec<EntryStat>,
    /// When the file itself was written; entries as new as this are racy.
    written: (u32, u32),
    tree: Option<CacheTree>,
}

pub(crate) struct CachedIndex {
    len: u64,
    modified: Option<SystemTime>,
    index: Arc<Index>,
}

impl Index {
    #[must_use]
    pub const fn version(&self) -> u32 {
        self.version
    }

    #[must_use]
    pub fn entries(&self) -> &[IndexEntry] {
        &self.entries
    }

    pub(crate) fn stat(&self, i: usize) -> EntryStat {
        self.stats.get(i).copied().unwrap_or_default()
    }

    pub(crate) const fn written(&self) -> (u32, u32) {
        self.written
    }

    pub(crate) const fn cache_tree(&self) -> Option<&CacheTree> {
        self.tree.as_ref()
    }

    /// Position of the first entry whose path is not below `path`.
    pub(crate) fn lower_bound(&self, path: &[u8]) -> usize {
        self.entries
            .partition_point(|entry| entry.path.as_slice() < path)
    }

    fn parse(data: &[u8], repository: &Repository) -> Result<Self> {
        let mut entries = Vec::new();
        let mut stats = Vec::new();
        let body = read_entries(data, repository, |_, entry, stat| {
            entries.push(entry);
            stats.push(stat);
        })?;
        let tree = extensions::parse(data, body.entries_end, body.end, repository.hash_kind())?;
        Ok(Self {
            version: body.version,
            entries,
            stats,
            written: (0, 0),
            tree,
        })
    }
}

/// Where the parts of an index file are.
struct Body {
    version: u32,
    entries_end: usize,
    /// End of the extensions; the checksum follows.
    end: usize,
}

/// Check header, checksum and order, and hand out each entry with its offset.
fn read_entries(
    data: &[u8],
    repository: &Repository,
    mut each: impl FnMut(usize, IndexEntry, EntryStat),
) -> Result<Body> {
    if data.get(..4) != Some(b"DIRC") {
        return Err(invalid("invalid index signature"));
    }
    let version = read_u32(data, 4)?;
    if !(2..=4).contains(&version) {
        return Err(GitError::Unsupported(format!("index version {version}")));
    }
    let count =
        usize::try_from(read_u32(data, 8)?).map_err(|_| invalid("index entry count overflow"))?;
    if count > repository.limits().max_index_entries {
        return Err(GitError::LimitExceeded {
            resource: "index entries",
            limit: repository.limits().max_index_entries,
        });
    }
    let trailer = repository.hash_kind().bytes();
    if data.len() < 12 + trailer {
        return Err(invalid("truncated index"));
    }
    let end = data.len() - trailer;
    check_sum(data, end, repository)?;
    let mut cursor = 12;
    let mut previous = (Vec::new(), 0);
    for i in 0..count {
        let start = cursor;
        let hash = repository.hash_kind();
        let (entry, nanos) =
            entry::parse_entry(data, &mut cursor, end, version, hash, &previous.0)?;
        let key = (entry.path.clone(), entry.stage);
        if i > 0 && previous >= key {
            return Err(invalid("index entries are not sorted"));
        }
        previous = key;
        each(start, entry, nanos);
    }
    Ok(Body {
        version,
        entries_end: cursor,
        end,
    })
}

/// An all-zero trailer is what `index.skipHash` writes.
fn check_sum(data: &[u8], end: usize, repository: &Repository) -> Result<()> {
    let stored = &data[end..];
    if stored.iter().all(|byte| *byte == 0) {
        return Ok(());
    }
    let mut hasher = Hasher::new(repository.hash_kind());
    hasher.update(&data[..end]);
    if hasher.finish().as_bytes() == stored {
        Ok(())
    } else {
        Err(invalid("index checksum does not match"))
    }
}

/// Seconds and nanoseconds as the index stores them.
pub(crate) fn file_time(time: std::io::Result<SystemTime>) -> (u32, u32) {
    let since = time
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    #[allow(clippy::cast_possible_truncation)] // git keeps the low 32 bits
    let seconds = since.as_secs() as u32;
    (seconds, since.subsec_nanos())
}

impl Repository {
    pub fn index(&self) -> Result<Index> {
        Ok((*self.index_shared()?).clone())
    }

    pub fn index_shared(&self) -> Result<Arc<Index>> {
        let path = self.git_dir().join("index");
        let metadata = fs::metadata(&path)?;
        let modified = metadata.modified().ok();
        let mut cache = self
            .index_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(index) = cached(&cache, metadata.len(), modified) {
            return Ok(index);
        }
        let mut index = Index::parse(&fs::read(path)?, self)?;
        index.written = file_time(metadata.modified());
        let index = Arc::new(index);
        *cache = Some(CachedIndex {
            len: metadata.len(),
            modified,
            index: Arc::clone(&index),
        });
        Ok(index)
    }

    /// A repository that never staged anything has no index file.
    pub(crate) fn index_or_empty(&self) -> Result<Arc<Index>> {
        match self.index_shared() {
            Err(GitError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Arc::default())
            }
            other => other,
        }
    }
}

fn cached(
    cache: &MutexGuard<'_, Option<CachedIndex>>,
    len: u64,
    modified: Option<SystemTime>,
) -> Option<Arc<Index>> {
    cache
        .as_ref()
        .filter(|cached| cached.len == len && cached.modified == modified)
        .map(|cached| Arc::clone(&cached.index))
}
