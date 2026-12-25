//! A `.gitattributes` that is gone from disk is read by git out of an index or
//! out of HEAD, and which one depends on the command and on the order in which
//! it takes the files. Where the copies would store a chosen file differently,
//! git has to do it.

use std::collections::BTreeSet;

use super::{
    reason::{Outcome, Reason, WriteError},
    session::{Chosen, Session},
    trees::Listing,
    work_file::{self, Seen},
};
use crate::{ObjectId, work_rules::WorkRules};

const NAME: &[u8] = b".gitattributes";

/// One place git may take the missing files from.
#[derive(Clone, Copy)]
struct View {
    /// HEAD, as for the commit of paths, and not the index.
    head: bool,
    /// The chosen deletions are made already.
    removed: bool,
}

pub(super) fn check(
    session: &Session<'_>,
    chosen: &[Chosen],
    head: Option<&Listing>,
) -> Outcome<()> {
    let gone = missing(session, chosen);
    if gone.is_empty() {
        return Ok(());
    }
    let removed: BTreeSet<&[u8]> = chosen
        .iter()
        .filter(|one| one.new.is_none())
        .map(|one| one.path.as_slice())
        .collect();
    let copy_of = |view: View, path: &[u8]| -> Option<ObjectId> {
        if view.removed && removed.contains(path) {
            return None;
        }
        if view.head {
            return head?.get(path).map(|(_, id)| *id);
        }
        let index = session.index;
        index.find(path).map(|i| index.entries[i].entry.id)
    };
    // What the chosen files were read with.
    let read_with = View {
        head: false,
        removed: false,
    };
    let mut reasons = Vec::new();
    for (in_head, after) in [(false, true), (true, false), (true, true)] {
        if in_head && head.is_none() {
            continue;
        }
        let view = View {
            head: in_head,
            removed: after,
        };
        let changed: Vec<&Vec<u8>> = gone
            .iter()
            .filter(|path| copy_of(view, path) != copy_of(read_with, path))
            .collect();
        if changed.is_empty() {
            continue;
        }
        let copy = |path: &[u8]| {
            let object = session.repo.object_shared(copy_of(view, path)?).ok()?;
            Some(object.data.clone())
        };
        let other = WorkRules::load(session.repo, &copy)?;
        for one in chosen.iter().filter(|one| one.new.is_some()) {
            let below = |name: &&Vec<u8>| one.path.starts_with(&name[..name.len() - NAME.len()]);
            if changed.iter().any(below) {
                compare(session, &other, one, &mut reasons)?;
            }
        }
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(WriteError::Refused(reasons))
    }
}

/// The `.gitattributes` above a chosen file that are not on disk.
fn missing(session: &Session<'_>, chosen: &[Chosen]) -> Vec<Vec<u8>> {
    let mut names = BTreeSet::new();
    for one in chosen.iter().filter(|one| one.new.is_some()) {
        names.insert(NAME.to_vec());
        let slashes = one
            .path
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'/');
        for (slash, _) in slashes {
            names.insert([&one.path[..=slash], NAME].concat());
        }
    }
    let on_disk = |name: &Vec<u8>| work_file::full_path(session.rules, name).is_file();
    names.into_iter().filter(|name| !on_disk(name)).collect()
}

/// Would `other` rules store the file as the rules it was read with do?
fn compare(
    session: &Session<'_>,
    other: &WorkRules<'_>,
    one: &Chosen,
    reasons: &mut Vec<Reason>,
) -> Outcome<()> {
    let read = |rules: &WorkRules<'_>| match work_file::read(rules, &one.path, one.held)? {
        Seen::File(file) => Ok(Some((file.mode, file.data))),
        Seen::Gone | Seen::Folder => Ok(None),
    };
    let found: Outcome<bool> = read(other).and_then(|theirs| Ok(theirs == read(session.rules)?));
    let more = match found {
        Ok(true) => return Ok(()),
        Ok(false) => vec![Reason::SafeCrlf(one.path.clone())],
        Err(WriteError::Refused(more)) => more,
        Err(error) => return Err(error),
    };
    for reason in more {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    Ok(())
}
