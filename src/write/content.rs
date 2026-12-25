//! What a commit holds: its trees, new blobs, and the index that goes with it.

use std::collections::{HashMap, HashSet};

use super::{
    index_file::{self, Change},
    object::NewObject,
    pick::HunkPick,
    reason::{Outcome, Reason, WriteError, keep, refused},
    request::{PartlyStaged, Pick},
    select,
    session::{Chosen, Session},
    stage::settle_and_encode,
    trees::{self, Folder, Listing, Stored},
};
use crate::{ObjectId, ObjectKind};

pub(super) struct Content {
    pub tree: Folder,
    pub index: Vec<u8>,
    pub blobs: Vec<NewObject>,
    pub warnings: Vec<String>,
}

/// The tree is the index as it is.
pub(super) fn staged(session: &Session<'_>) -> Outcome<Content> {
    let (mut index, _) = index_file::apply(session.index, Vec::new());
    let known = session.index.known_trees(session.repo.hash_kind());
    let tree = trees::build(session.repo, &trees::indexed(&index), &known)?;
    let mut stored = HashSet::new();
    tree.ids(&mut stored);
    let extension = tree.extension(&stored);
    let index = settle_and_encode(session, &mut index, &[], extension, false)?;
    Ok(Content {
        tree,
        index,
        blobs: Vec::new(),
        warnings: Vec::new(),
    })
}

/// The tree is HEAD with the picks; the index keeps all else that is staged.
pub(super) fn only(
    session: &Session<'_>,
    picks: &[Pick],
    partly: PartlyStaged,
    parent_tree: Option<ObjectId>,
) -> Outcome<Content> {
    let repo = session.repo;
    let mut held = Stored::new();
    let mut files = match parent_tree {
        Some(tree) => trees::flatten(repo, tree, &mut held)?,
        None => Listing::new(),
    };
    let paths = picks.iter().filter_map(|pick| match pick {
        Pick::Path(path) => Some(path.as_slice()),
        Pick::Hunks(_) => None,
    });
    let mut chosen = session.choose(paths, Some(&files))?;
    let mut reasons = Vec::new();
    for one in &chosen {
        // Staged content that is not the work file's would be lost.
        let staged = one.held.index != one.held.head;
        if staged && one.held.index != one.new && partly == PartlyStaged::Refuse {
            reasons.push(Reason::PartlyStaged(one.path.clone()));
        }
    }
    let mut seen: HashSet<Vec<u8>> = chosen.iter().map(|one| one.path.clone()).collect();
    for pick in picks {
        let Pick::Hunks(pick) = pick else { continue };
        if !seen.insert(pick.path.clone()) {
            reasons.push(Reason::PickedTwice(pick.path.clone()));
            continue;
        }
        if let Some(one) = keep(partial(session, pick, &files), &mut reasons)? {
            chosen.push(one);
        }
    }
    if !reasons.is_empty() {
        return Err(refused(reasons));
    }

    let mut changes: Vec<Change> = Vec::new();
    let (mut names, mut blobs, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
    let old: HashSet<Vec<u8>> = files.keys().cloned().collect();
    for one in chosen {
        match one.new {
            Some(new) => files.insert(one.path.clone(), new),
            None => files.remove(&one.path),
        };
        names.push(one.path);
        changes.push(one.change);
        blobs.extend(one.blob);
        warnings.extend(one.warning);
    }
    one_spelling(&files, &old)?;
    let tree = trees::build(repo, &trees::listed(&files), &held)?;
    let mut stored = held.values().copied().collect();
    tree.ids(&mut stored);
    let (mut index, moved) = index_file::apply(session.index, changes);
    held.extend(session.index.known_trees(repo.hash_kind()));
    let whole = trees::build(repo, &trees::indexed(&index), &held)?;
    let extension = whole.extension(&stored);
    let index = settle_and_encode(session, &mut index, &names, extension, moved)?;
    Ok(Content {
        tree,
        index,
        blobs,
        warnings,
    })
}

/// A staged change of case, picked by its new name alone, would leave both
/// names in the tree. Here they are one file. Two names that HEAD holds already
/// are let be.
fn one_spelling(files: &Listing, old: &HashSet<Vec<u8>>) -> Outcome<()> {
    let new = || files.keys().filter(|path| !old.contains(*path));
    if !select::folds() || new().next().is_none() {
        return Ok(());
    }
    let new: HashMap<String, &Vec<u8>> = new().map(|path| (select::fold(path), path)).collect();
    for path in files.keys() {
        if let Some(added) = new.get(&select::fold(path))
            && *added != path
        {
            return Err(Reason::CaseRename((*added).clone()).into());
        }
    }
    Ok(())
}

/// Some hunks of one file: HEAD's content with only those changes.
fn partial(session: &Session<'_>, pick: &HunkPick, files: &Listing) -> Outcome<Chosen> {
    let path = pick.path.as_slice();
    // The same checks and the same reading as for a whole file.
    let mut all = session.choose([path], Some(files))?;
    let one = all.pop().filter(|one| all.is_empty() && one.path == path);
    let mut one = one.ok_or_else(|| Reason::NotFound(path.to_vec()))?;
    if one.held.index != one.held.head {
        return Err(Reason::PartlyStaged(path.to_vec()).into());
    }
    let unchanged = one.held.head == Some(pick.old) && one.new.map(|(_, id)| id) == Some(pick.new);
    if !unchanged {
        return Err(WriteError::Stale(path.to_vec()));
    }
    let (mode, old) = pick.old;
    let data = pick.apply(&session.repo.object_shared(old)?.data)?;
    let blob = NewObject::new(ObjectKind::Blob, data, session.repo.hash_kind());
    pick.verify(blob.id)?;
    one.new = Some((mode, blob.id));
    // Without stat data every status compares the work file with this.
    one.change.new = Some(index_file::bare_entry(path, mode, blob.id));
    one.blob = Some(blob);
    Ok(one)
}
