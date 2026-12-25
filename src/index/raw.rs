//! The whole index file for a writer: every field, and extensions as bytes.

use std::collections::HashMap;

use super::{CacheTree, EntryStat, IndexEntry, entry::read_u32, extensions, read_entries};
use crate::{HashKind, ObjectId, Repository, Result, error::invalid};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawEntry {
    pub entry: IndexEntry,
    pub nanos: EntryStat,
    /// Device, inode, user and group; zero on Windows.
    pub owner: [u32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawIndex {
    pub version: u32,
    pub entries: Vec<RawEntry>,
    pub extensions: Vec<([u8; 4], Vec<u8>)>,
}

impl RawIndex {
    pub(crate) const fn empty(version: u32) -> Self {
        Self {
            version,
            entries: Vec::new(),
            extensions: Vec::new(),
        }
    }

    pub(crate) fn parse(data: &[u8], repository: &Repository) -> Result<Self> {
        let mut entries = Vec::new();
        let body = read_entries(data, repository, |start, entry, nanos| {
            let word = |at: usize| read_u32(data, start + at).unwrap_or_default();
            entries.push(RawEntry {
                entry,
                nanos,
                owner: [word(16), word(20), word(28), word(32)],
            });
        })?;
        let mut index = Self {
            version: body.version,
            entries,
            extensions: Vec::new(),
        };
        let mut rest = &data[body.entries_end..body.end];
        while !rest.is_empty() {
            let cut = || invalid("truncated index extension");
            let (name, after) = rest.split_first_chunk::<4>().ok_or_else(cut)?;
            let length = usize::try_from(read_u32(after, 0)?).map_err(|_| cut())?;
            let (content, next) = after[4..].split_at_checked(length).ok_or_else(cut)?;
            index.extensions.push((*name, content.to_vec()));
            rest = next;
        }
        Ok(index)
    }

    pub(crate) fn extension(&self, name: [u8; 4]) -> Option<&[u8]> {
        let found = self.extensions.iter().find(|(other, _)| *other == name);
        found.map(|(_, data)| data.as_slice())
    }

    /// Position of the entry of `path` that is not part of a conflict.
    pub(crate) fn find(&self, path: &[u8]) -> Option<usize> {
        let at = self
            .entries
            .partition_point(|held| held.entry.path.as_slice() < path);
        let held = self.entries.get(at)?;
        (held.entry.path == path && held.entry.stage == 0).then_some(at)
    }

    /// The trees git wrote when it last filled the `TREE` extension, by folder.
    /// The names end with a slash; the root's is empty.
    pub(crate) fn known_trees(&self, hash: HashKind) -> HashMap<Vec<u8>, ObjectId> {
        fn gather(node: &CacheTree, folder: &[u8], ids: &mut HashMap<Vec<u8>, ObjectId>) {
            ids.extend(node.id.map(|id| (folder.to_vec(), id)));
            for child in &node.children {
                gather(child, &[folder, &child.name, b"/"].concat(), ids);
            }
        }
        let mut ids = HashMap::new();
        if let Some(data) = self.extension(*b"TREE")
            && let Some(root) = extensions::tree_cache(data, hash)
        {
            gather(&root, b"", &mut ids);
        }
        ids
    }
}
