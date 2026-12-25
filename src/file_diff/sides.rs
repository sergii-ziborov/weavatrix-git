//! Loading one side of a diff from a blob, HEAD, the index or the work tree.

use std::{fs, path::Path};

use super::{DiffBody, DiffFile};
use crate::{
    EntryKind, Index, LineDiffOptions, ObjectId, ObjectKind, Repository, Result, Undecided,
    error::invalid,
    hash,
    work_rules::{self, Conversion, WorkRules},
};

/// A side that could be loaded, or the reason it could not.
pub(super) enum Side {
    Absent,
    Held(DiffFile, Vec<u8>),
    Unread(DiffBody),
}

impl Repository {
    pub(super) fn stored_side(
        &self,
        mode: u32,
        id: ObjectId,
        options: &LineDiffOptions,
    ) -> Result<Side> {
        if mode & 0o170_000 == 0o160_000 {
            return Ok(Side::Unread(DiffBody::Undecided(Undecided::Submodule)));
        }
        let object = self.object_shared(id)?;
        if object.kind != ObjectKind::Blob {
            return Err(invalid("diffed object is not a blob"));
        }
        Ok(if object.data.len() > options.max_bytes {
            Side::Unread(DiffBody::TooLarge)
        } else {
            let file = DiffFile {
                mode,
                id,
                bytes: object.data.len() as u64,
            };
            Side::Held(file, object.data.clone())
        })
    }

    pub(super) fn head_side(&self, path: &[u8], options: &LineDiffOptions) -> Result<Side> {
        let Some(head) = self.head()?.target else {
            return Ok(Side::Absent);
        };
        let mut tree = self.commit(head)?.tree;
        let mut parts = path.split(|byte| *byte == b'/').peekable();
        while let Some(part) = parts.next() {
            let entries = self.tree(tree)?.entries;
            let Some(entry) = entries.into_iter().find(|entry| entry.name == part) else {
                return Ok(Side::Absent);
            };
            if parts.peek().is_none() {
                return if entry.kind == EntryKind::Tree {
                    Ok(Side::Absent)
                } else {
                    self.stored_side(entry.mode, entry.id, options)
                };
            }
            if entry.kind != EntryKind::Tree {
                break;
            }
            tree = entry.id;
        }
        Ok(Side::Absent)
    }

    pub(super) fn work_side(
        &self,
        path: &[u8],
        index: &Index,
        options: &LineDiffOptions,
    ) -> Result<Side> {
        let copy = work_rules::index_copy(self, index);
        let rules = WorkRules::load(self, &copy)?;
        let Ok(name) = std::str::from_utf8(path) else {
            return Ok(Side::Unread(DiffBody::Undecided(Undecided::NameNotUnicode)));
        };
        let full = rules.root.join(name);
        // git does not look through a linked folder: the file is not there,
        // and what the link points to may be outside the work tree.
        let folders = full.ancestors().skip(1).take(name.matches('/').count());
        if folders.into_iter().any(is_link) {
            return Ok(Side::Absent);
        }
        let held = entry_at(index, path, 0).or_else(|| entry_at(index, path, 2));
        let metadata = match fs::symlink_metadata(&full) {
            Ok(metadata) if !metadata.is_dir() => metadata,
            Ok(_) if held.is_some_and(|(mode, _)| mode == 0o160_000) => {
                return Ok(Side::Unread(DiffBody::Undecided(Undecided::Submodule)));
            }
            _ => return Ok(Side::Absent),
        };
        if metadata.len() > options.max_bytes as u64 {
            return Ok(Side::Unread(DiffBody::TooLarge));
        }
        let link = metadata.file_type().is_symlink();
        let data = if link {
            let target = fs::read_link(&full)?;
            target.to_string_lossy().replace('\\', "/").into_bytes()
        } else {
            fs::read(&full)?
        };
        let conversion = if link {
            Conversion::Known(crate::eol::Action::Keep)
        } else {
            rules.conversion(path)
        };
        let stored = match rules.stored(&data, &conversion, held.map(|(_, id)| id)) {
            Ok(stored) => stored.into_owned(),
            Err(why) => return Ok(Side::Unread(DiffBody::Undecided(why))),
        };
        let file = DiffFile {
            mode: work_mode(&metadata, held.map(|(mode, _)| mode), &rules),
            id: hash::blob_id(self.hash_kind(), &stored),
            bytes: stored.len() as u64,
        };
        Ok(Side::Held(file, stored))
    }
}

fn is_link(folder: &Path) -> bool {
    fs::symlink_metadata(folder).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

fn work_mode(metadata: &fs::Metadata, held: Option<u32>, rules: &WorkRules<'_>) -> u32 {
    if metadata.file_type().is_symlink() {
        return 0o120_000;
    }
    if !rules.symlinks && held == Some(0o120_000) {
        return 0o120_000;
    }
    if !rules.file_mode {
        return held
            .filter(|mode| mode & 0o170_000 == 0o100_000)
            .unwrap_or(0o100_644);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o100 != 0 {
            return 0o100_755;
        }
    }
    0o100_644
}

pub(super) fn entry_at(index: &Index, path: &[u8], stage: u8) -> Option<(u32, ObjectId)> {
    index.entries()[index.lower_bound(path)..]
        .iter()
        .take_while(|entry| entry.path == path)
        .find(|entry| entry.stage == stage && !entry.intent_to_add)
        .map(|entry| (entry.mode, entry.id))
}
