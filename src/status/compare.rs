//! One tracked path against what is on disk.

use std::{fs, path::Path};

use super::{
    State, Undecided,
    cache::Remembered,
    context::Scan,
    gathered::Gathered,
    stat::{self, Kind, Stat},
};
use crate::{IndexEntry, eol::Action, hash, work_rules::Conversion};

/// The work-tree column of index entry `i`, found on disk at `full`.
pub(super) fn entry(
    scan: &Scan<'_>,
    i: usize,
    stat: Stat,
    full: &Path,
    out: &mut Gathered,
) -> State {
    let entry = &scan.index.entries()[i];
    if entry.assume_valid || (entry.skip_worktree && !scan.rules.sparse) {
        return State::Unmodified;
    }
    if entry.intent_to_add {
        return State::Added;
    }
    let rules = scan.rules;
    let wanted = entry.mode & 0o170_000;
    let link_as_file = wanted == 0o120_000 && stat.kind == Kind::File && !rules.symlinks;
    match (wanted, stat.kind) {
        (0o160_000, Kind::Folder) => return submodule(full),
        (_, Kind::Folder) => return State::Deleted,
        (0o100_000, Kind::File) | (0o120_000, Kind::Link) => {}
        _ if link_as_file => {}
        _ => return State::TypeChanged,
    }
    if rules.file_mode && wanted == 0o100_000 && stat.executable != (entry.mode & 0o100 != 0) {
        return State::Modified;
    }
    if unchanged(scan, i, entry, stat) {
        return State::Unmodified;
    }
    // git decides a size change without reading the file; so do we.
    #[allow(clippy::cast_possible_truncation)] // the index keeps the low 32 bits
    if stat.kind == Kind::File && entry.size != 0 && entry.size != stat.len as u32 {
        return State::Modified;
    }
    content(scan, entry, stat, full, out)
}

/// The stat data matches and is older than the index, so it can be trusted.
fn unchanged(scan: &Scan<'_>, i: usize, entry: &IndexEntry, stat: Stat) -> bool {
    let rules = scan.rules;
    let nanos = scan.index.stat(i);
    #[allow(clippy::cast_possible_truncation)]
    let size = entry.size == stat.len as u32;
    let same = if rules.minimal_stat {
        size && entry.mtime_seconds == stat.mtime.0
    } else {
        size && (entry.mtime_seconds, nanos.mtime_nanos) == stat.mtime
            && (!rules.trust_ctime || (entry.ctime_seconds, nanos.ctime_nanos) == stat.ctime)
    };
    // Racy by whole seconds, as git judges it without `USE_NSEC`.
    same && entry.mtime_seconds < scan.index.written().0
}

fn content(
    scan: &Scan<'_>,
    entry: &IndexEntry,
    stat: Stat,
    full: &Path,
    out: &mut Gathered,
) -> State {
    let rules = scan.rules;
    let conversion = if entry.mode & 0o170_000 == 0o120_000 {
        Conversion::Known(Action::Keep)
    } else {
        rules.conversion(&entry.path)
    };
    if let Conversion::Blocked(why) = conversion {
        return State::Undecided(why);
    }
    if stat.len > scan.options.max_file_bytes {
        return State::Undecided(Undecided::TooLarge);
    }
    if let Some(state) = scan.cache.recall(&entry.path, stat, entry.id, &conversion) {
        return state;
    }
    let data = if stat.kind == Kind::Link {
        stat::link_target(full)
    } else {
        fs::read(full)
    };
    let Ok(data) = data else {
        return State::Undecided(Undecided::Unreadable);
    };
    out.hashed += 1;
    let state = match rules.stored(&data, &conversion, Some(entry.id)) {
        Err(why) => return State::Undecided(why),
        Ok(stored) if hash::blob_id(rules.repo.hash_kind(), &stored) == entry.id => {
            State::Unmodified
        }
        Ok(_) => State::Modified,
    };
    // A file written a moment ago may change again without a new time.
    if stat.mtime.0.saturating_add(2) < scan.now {
        out.remember.push((
            entry.path.clone(),
            Remembered {
                stat,
                id: entry.id,
                conversion,
                state: state.clone(),
            },
        ));
    }
    state
}

/// Not checked out is clean; a checked out one is not looked into.
fn submodule(full: &Path) -> State {
    if full.join(".git").exists() {
        State::Undecided(Undecided::Submodule)
    } else {
        State::Unmodified
    }
}
