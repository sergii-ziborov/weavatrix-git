//! `git add` and `git reset` for chosen paths.

use std::collections::HashSet;

use super::{
    checks::Purpose,
    disk::Disk,
    index_file::{self, Change},
    lock::Lock,
    names,
    object::{self, NewObject},
    racy,
    reason::{Outcome, Reason, WriteError},
    refs,
    request::StageDone,
    session::{self, Session},
    trees::{self, Listing, Stored},
};
use crate::{Repository, index::raw::RawIndex};

/// A new index file, and the blobs it needs.
pub(super) struct Plan {
    pub index: Vec<u8>,
    pub blobs: Vec<NewObject>,
    pub done: StageDone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    In,
    Out,
}

/// `disk: None` only looks.
pub(super) fn run(
    disk: Option<&Disk>,
    repo: &Repository,
    clock: u32,
    paths: &[&[u8]],
    way: Way,
) -> Outcome<StageDone> {
    let target = repo.git_dir().join("index");
    let lock = disk.map(|disk| Lock::take(disk, &target)).transpose()?;
    let clock = lock.as_ref().map_or(clock, Lock::made_at);
    let plan = session::again(|| {
        let plan = session::with(repo, Purpose::Stage, clock, |session| match way {
            Way::In => stage(session, paths),
            Way::Out => unstage(session, paths),
        })?;
        if let Some(disk) = disk {
            object::store(disk, repo, &plan.blobs)?;
        }
        Ok(plan)
    })?;
    if let Some(mut lock) = lock {
        lock.fill(&plan.index)?;
        lock.publish(&target)?;
    }
    Ok(plan.done)
}

fn stage(session: &Session<'_>, paths: &[&[u8]]) -> Outcome<Plan> {
    let mut changes = Vec::new();
    let mut blobs = Vec::new();
    let mut done = StageDone::default();
    for one in session.choose(paths.iter().copied(), None)? {
        if one.held.index != one.new {
            done.changed.push(one.path);
        }
        done.warnings.extend(one.warning);
        changes.push(one.change);
        blobs.extend(one.blob);
    }
    let index = finish(session, changes)?;
    Ok(Plan { index, blobs, done })
}

/// The bytes of the index with `changes` made.
fn finish(session: &Session<'_>, changes: Vec<Change>) -> Outcome<Vec<u8>> {
    let names: Vec<Vec<u8>> = changes.iter().map(|change| change.path.clone()).collect();
    let (mut index, moved) = index_file::apply(session.index, changes);
    // Trees are only computed to find clashes and to keep the cache honest.
    let known = session.index.known_trees(session.repo.hash_kind());
    let root = trees::build(session.repo, &trees::indexed(&index), &known)?;
    let tree = root.extension(&known.into_values().collect());
    settle_and_encode(session, &mut index, &names, tree, moved)
}

pub(super) fn settle_and_encode(
    session: &Session<'_>,
    index: &mut RawIndex,
    changed: &[Vec<u8>],
    tree: Vec<u8>,
    moved: bool,
) -> Outcome<Vec<u8>> {
    let fresh: HashSet<&[u8]> = changed.iter().map(Vec::as_slice).collect();
    racy::settle(session.rules, index, &fresh, session.written, session.clock);
    // The untracked cache lists what the index did not hold, by ignore rules.
    let rules_changed = changed.iter().any(|path| path.ends_with(b".gitignore"));
    index_file::extend(index, session.index, tree, !moved && !rules_changed);
    index_file::encode(session.repo, index)
}

#[allow(clippy::similar_names)] // held by the index, and HEAD
fn unstage(session: &Session<'_>, paths: &[&[u8]]) -> Outcome<Plan> {
    let head = refs::read(session.repo)?;
    let head = match head.target {
        Some(id) => {
            let tree = session.repo.commit(id)?.tree;
            trees::flatten(session.repo, tree, &mut Stored::new())?
        }
        None => Listing::new(),
    };
    let mut changes: Vec<Change> = Vec::new();
    let mut done = StageDone::default();
    for path in back_to_head(session, &head, paths)? {
        let held = session.index.find(&path);
        let held = held.map(|i| &session.index.entries[i].entry);
        let old = held
            .filter(|entry| !entry.intent_to_add)
            .map(|entry| (entry.mode, entry.id));
        let new = head.get(&path).copied();
        if [old, new]
            .iter()
            .flatten()
            .any(|(mode, _)| *mode == 0o160_000)
        {
            return Err(Reason::Submodule(path).into());
        }
        if old == new && held.is_none_or(|entry| !entry.intent_to_add) {
            continue;
        }
        changes.push(Change {
            path: path.clone(),
            new: new.map(|(mode, id)| index_file::bare_entry(&path, mode, id)),
        });
        done.changed.push(path);
    }
    let index = finish(session, changes)?;
    Ok(Plan {
        index,
        blobs: Vec::new(),
        done,
    })
}

/// Exact names from the index and HEAD; the disk does not matter here.
fn back_to_head(session: &Session<'_>, head: &Listing, paths: &[&[u8]]) -> Outcome<Vec<Vec<u8>>> {
    let mut found = std::collections::BTreeSet::new();
    let mut reasons = Vec::new();
    let fold = session.rules.ignore_case;
    let same = |a: &[u8], b: &[u8]| a == b || (fold && a.eq_ignore_ascii_case(b));
    for path in paths {
        let bare = path.strip_suffix(b"/").unwrap_or(path);
        if let Err(reason) = names::check(session.rules, bare) {
            // A bad name may be staged already; taking it out is right.
            if session.index.find(bare).is_none() {
                reasons.push(reason);
                continue;
            }
        }
        let below = [bare, b"/"].concat();
        let entries = session.index.entries.iter();
        let mut any = false;
        for (name, stage) in entries
            .map(|held| (&held.entry.path, held.entry.stage))
            .chain(head.keys().map(|name| (name, 0)))
        {
            let inside = name
                .get(..below.len())
                .is_some_and(|start| same(start, &below));
            // `dir/` never means a file of that name.
            if !inside && (bare.len() < path.len() || !same(name, bare)) {
                continue;
            }
            any = true;
            if stage > 0 {
                let reason = Reason::Unmerged(name.clone());
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            } else {
                found.insert(name.clone());
            }
        }
        if !any {
            reasons.push(Reason::NotFound(bare.to_vec()));
        }
    }
    if reasons.is_empty() {
        Ok(found.into_iter().collect())
    } else {
        Err(WriteError::Refused(reasons))
    }
}
