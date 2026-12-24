//! Entries as new as the old index are only trusted because the index is not
//! newer than they are. A new index is newer, so each must be proven or marked.

use std::collections::HashSet;

use super::{index_file, names, object::NewObject, work_file};
use crate::{ObjectKind, index::raw::RawIndex, parallel::map_slice, work_rules::WorkRules};

const MOST_FILES: usize = 4096;
const MOST_BYTES: u64 = 64 * 1024 * 1024;

/// `written` is the second of the old index, `clock` one before this call.
/// Entries of `fresh` were made just now and are right.
pub(super) fn settle(
    rules: &WorkRules<'_>,
    index: &mut RawIndex,
    fresh: &HashSet<&[u8]>,
    written: u32,
    clock: u32,
) {
    let (mut files, mut bytes) = (0, 0);
    let mut prove = Vec::new();
    for (i, held) in index.entries.iter_mut().enumerate() {
        let entry = &mut held.entry;
        let gitlink = entry.mode == 0o160_000;
        if entry.stage > 0 || entry.size == 0 || gitlink || entry.mtime_seconds < written {
            continue;
        }
        if fresh.contains(entry.path.as_slice()) {
            continue;
        }
        files += 1;
        bytes += u64::from(entry.size);
        if index_file::settled(entry.mtime_seconds, clock)
            && files <= MOST_FILES
            && bytes <= MOST_BYTES
        {
            prove.push(i);
        } else {
            entry.size = 0;
        }
    }
    let same = map_slice(&prove, |i| unchanged(rules, index, i));
    for (i, same) in prove.into_iter().zip(same) {
        if !same {
            index.entries[i].entry.size = 0;
        }
    }
}

/// The work file has the staged content.
fn unchanged(rules: &WorkRules<'_>, index: &RawIndex, i: usize) -> bool {
    let entry = &index.entries[i].entry;
    let held = work_file::Held {
        index: Some((entry.mode, entry.id)),
        ..work_file::Held::default()
    };
    if names::check(rules, &entry.path).is_err() {
        return false;
    }
    match work_file::read(rules, &entry.path, held) {
        Ok(work_file::Seen::File(file)) => {
            NewObject::new(ObjectKind::Blob, file.data, rules.repo.hash_kind()).id == entry.id
        }
        _ => false,
    }
}
