//! A stored tree against one just made. Old programs wrote modes such as 100664,
//! so equal folders may have different ids.

use std::collections::HashSet;

use super::{Folder, push};
use crate::{EntryKind, ObjectId, Repository, write::reason::Outcome};

/// The bytes of tree `id` if they mean the same as `data`.
pub(super) fn old_form(repo: &Repository, id: ObjectId, data: &[u8]) -> Option<Vec<u8>> {
    let mut today = Vec::with_capacity(data.len());
    for entry in repo.tree(id).ok()?.entries {
        push(&mut today, entry.mode, &entry.name, entry.id);
    }
    (today == data).then_some(())?;
    Some(repo.object_shared(id).ok()?.data.clone())
}

impl Folder {
    /// Whether the stored tree `id` holds the same files, however it is written.
    pub(in crate::write) fn holds_the_same(
        &self,
        repo: &Repository,
        id: ObjectId,
    ) -> Outcome<bool> {
        if self.object.id == id {
            return Ok(true);
        }
        let old = repo.tree(id)?.entries;
        let filled = |inner: &&Self| !inner.object.data.is_empty();
        let folders: Vec<&Self> = self.folders.iter().filter(filled).collect();
        let files: HashSet<_> = self
            .files
            .iter()
            .map(|(n, m, id)| (&n[..], m, id))
            .collect();
        if old.len() != files.len() + folders.len() {
            return Ok(false);
        }
        let (trees, blobs): (Vec<_>, Vec<_>) =
            old.iter().partition(|entry| entry.kind == EntryKind::Tree);
        if !blobs
            .iter()
            .all(|entry| files.contains(&(&entry.name[..], &entry.mode, &entry.id)))
        {
            return Ok(false);
        }
        for entry in trees {
            let inner = folders.iter().find(|inner| inner.name == entry.name);
            match inner {
                Some(inner) if inner.holds_the_same(repo, entry.id)? => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}
