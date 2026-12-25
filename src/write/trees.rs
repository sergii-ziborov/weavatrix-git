//! Tree objects from a sorted list of paths, and the `TREE` index extension.

mod same;

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    object::NewObject,
    reason::{Outcome, Reason},
};
use crate::{
    EntryKind, GitError, ObjectId, ObjectKind, Repository, TreeEntry, error::invalid,
    index::raw::RawIndex,
};

/// Path to mode and id.
pub(super) type Listing = BTreeMap<Vec<u8>, (u32, ObjectId)>;

/// Stored trees by folder; the names end with a slash, the root's is empty.
pub(super) type Stored = HashMap<Vec<u8>, ObjectId>;

pub(super) struct Item<'a> {
    pub path: &'a [u8],
    pub mode: u32,
    pub id: ObjectId,
    /// Intent-to-add: in the index, but in no tree.
    pub absent: bool,
}

/// One folder of a tree under construction.
pub(super) struct Folder {
    name: Vec<u8>,
    pub object: NewObject,
    /// Index entries below, and whether some of them are in no tree.
    count: usize,
    partial: bool,
    folders: Vec<Folder>,
    files: Vec<(Vec<u8>, u32, ObjectId)>,
}

/// All files of a stored tree. Trees met go to `stored`.
pub(super) fn flatten(repo: &Repository, root: ObjectId, stored: &mut Stored) -> Outcome<Listing> {
    fn walk(
        repo: &Repository,
        id: ObjectId,
        prefix: &mut Vec<u8>,
        depth: usize,
        out: (&mut Listing, &mut Stored),
    ) -> Outcome<()> {
        check_depth(repo, depth)?;
        let (listing, stored) = out;
        stored.insert(prefix.clone(), id);
        for entry in repo.tree(id)?.entries {
            let length = prefix.len();
            prefix.extend(&entry.name);
            if entry.kind == EntryKind::Tree {
                prefix.push(b'/');
                walk(repo, entry.id, prefix, depth + 1, (listing, stored))?;
            } else {
                listing.insert(prefix.clone(), (entry.mode, entry.id));
            }
            prefix.truncate(length);
        }
        Ok(())
    }
    let mut listing = Listing::new();
    walk(repo, root, &mut Vec::new(), 0, (&mut listing, stored))?;
    Ok(listing)
}

fn check_depth(repo: &Repository, depth: usize) -> Outcome<()> {
    let limit = repo.limits().max_tree_depth;
    if depth > limit {
        return Err(GitError::LimitExceeded {
            resource: "tree depth",
            limit,
        }
        .into());
    }
    Ok(())
}

pub(super) fn listed(listing: &Listing) -> Vec<Item<'_>> {
    listing
        .iter()
        .map(|(path, (mode, id))| Item {
            path,
            mode: *mode,
            id: *id,
            absent: false,
        })
        .collect()
}

pub(super) fn indexed(index: &RawIndex) -> Vec<Item<'_>> {
    index
        .entries
        .iter()
        .map(|held| Item {
            path: &held.entry.path,
            mode: held.entry.mode,
            id: held.entry.id,
            absent: held.entry.intent_to_add,
        })
        .collect()
}

/// `items` are sorted by path, as the index is. That is also tree order. A tree
/// in `stored` that says the same is kept, as git keeps it.
pub(super) fn build(repo: &Repository, items: &[Item<'_>], stored: &Stored) -> Outcome<Folder> {
    folder((repo, stored), items, 0, Vec::new(), 0)
}

fn folder(
    from: (&Repository, &Stored),
    items: &[Item<'_>],
    prefix: usize,
    name: Vec<u8>,
    depth: usize,
) -> Outcome<Folder> {
    let (repo, stored) = from;
    check_depth(repo, depth)?;
    let mut data = Vec::new();
    let mut names = HashSet::new();
    let mut folders = Vec::new();
    let mut files = Vec::new();
    let mut partial = false;
    let mut at = 0;
    while let Some(item) = items.get(at) {
        let rest = &item.path[prefix..];
        let slash = rest.iter().position(|byte| *byte == b'/');
        let own = &rest[..slash.unwrap_or(rest.len())];
        // The same name as file and folder, or twice, makes a broken tree.
        if own.is_empty() || !names.insert(own) {
            return Err(Reason::NameClash(item.path.to_vec()).into());
        }
        if slash.is_none() {
            at += 1;
            partial |= item.absent;
            if !item.absent {
                push(&mut data, item.mode, own, item.id);
                files.push((own.to_vec(), item.mode, item.id));
            }
            continue;
        }
        let end = prefix + own.len() + 1;
        let below = items[at..]
            .iter()
            .take_while(|other| other.path.get(..end) == Some(&item.path[..end]))
            .count();
        let inner = folder(from, &items[at..at + below], end, own.to_vec(), depth + 1)?;
        at += below;
        partial |= inner.partial;
        // Only intent-to-add files below: git leaves the folder out.
        if !inner.object.data.is_empty() {
            push(&mut data, 0o040_000, own, inner.object.id);
        }
        folders.push(inner);
    }
    let mut object = NewObject::new(ObjectKind::Tree, data, repo.hash_kind());
    let path = items.first().map_or(&b""[..], |item| &item.path[..prefix]);
    if let Some(old) = stored.get(path).filter(|old| **old != object.id)
        && let Some(data) = same::old_form(repo, *old, &object.data)
    {
        (object.id, object.data) = (*old, data);
    }
    Ok(Folder {
        name,
        object,
        count: items.len(),
        partial,
        folders,
        files,
    })
}

fn push(data: &mut Vec<u8>, mode: u32, name: &[u8], id: ObjectId) {
    data.extend(format!("{mode:o} ").bytes());
    data.extend(name);
    data.push(0);
    data.extend(id.as_bytes());
}

impl Folder {
    /// Trees that are not HEAD's, deepest first, moved out for writing. Every
    /// file that is not HEAD's must have its blob, here or in the repository.
    pub(super) fn take_new(
        &mut self,
        repo: &Repository,
        head: Option<ObjectId>,
        new_blobs: &HashSet<ObjectId>,
        out: &mut Vec<NewObject>,
    ) -> Outcome<()> {
        if head == Some(self.object.id) {
            return Ok(());
        }
        let old = head.map_or(Ok(Vec::new()), |id| repo.tree(id).map(|tree| tree.entries))?;
        let old: HashMap<&[u8], &TreeEntry> = old
            .iter()
            .map(|entry| (entry.name.as_slice(), entry))
            .collect();
        for (name, mode, id) in &self.files {
            let same = old
                .get(name.as_slice())
                .is_some_and(|old| old.id == *id && old.mode == *mode);
            let gitlink = *mode == 0o160_000;
            if gitlink || new_blobs.contains(id) || same {
                continue;
            }
            // Read it: a crash can leave an empty object file behind.
            if repo.object_shared(*id)?.kind != ObjectKind::Blob {
                return Err(invalid("a staged object is not a blob").into());
            }
        }
        for inner in &mut self.folders {
            let old = old.get(inner.name.as_slice());
            let old = old.filter(|old| old.kind == EntryKind::Tree);
            if !inner.object.data.is_empty() {
                inner.take_new(repo, old.map(|old| old.id), new_blobs, out)?;
            }
        }
        let data = std::mem::take(&mut self.object.data);
        out.push(NewObject {
            data,
            ..self.object
        });
        Ok(())
    }

    pub(super) fn ids(&self, out: &mut HashSet<ObjectId>) {
        out.insert(self.object.id);
        for inner in &self.folders {
            inner.ids(out);
        }
    }

    /// The `TREE` extension. A folder counts as known only if its tree is
    /// surely stored, as git and fsck expect.
    pub(super) fn extension(&self, stored: &HashSet<ObjectId>) -> Vec<u8> {
        let mut out = Vec::new();
        self.extend(stored, &mut out);
        out
    }

    fn extend(&self, stored: &HashSet<ObjectId>, out: &mut Vec<u8>) {
        out.extend(&self.name);
        out.push(0);
        let valid = !self.partial && stored.contains(&self.object.id);
        if valid {
            out.extend(format!("{} {}\n", self.count, self.folders.len()).bytes());
            out.extend(self.object.id.as_bytes());
        } else {
            out.extend(format!("-1 {}\n", self.folders.len()).bytes());
        }
        // git searches the children by length first, then by bytes.
        let mut folders: Vec<_> = self.folders.iter().collect();
        folders.sort_by(|a, b| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
        for inner in folders {
            inner.extend(stored, out);
        }
    }
}
