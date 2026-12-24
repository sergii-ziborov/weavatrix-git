//! Reading the index as a whole, changing entries, and writing it again.

use std::{collections::HashMap, fs, io};

use super::{
    disk::patient,
    reason::{Outcome, Reason},
    work_file::WorkFile,
};
use crate::{
    GitError, IndexEntry, ObjectId, Repository,
    config::Config,
    error::invalid,
    hash::Hasher,
    index::{
        EntryStat, file_time,
        raw::{RawEntry, RawIndex},
    },
};

/// Seconds a file must have been left alone before its time can be trusted.
/// Two, because some file systems store even seconds only.
const SETTLED: u32 = 2;

/// The index, and the second it was written in.
pub(super) fn load(repo: &Repository, reasons: &mut Vec<Reason>) -> Outcome<(RawIndex, u32)> {
    let path = repo.git_dir().join("index");
    let data = match patient(|| fs::read(&path)) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((RawIndex::empty(0), 0));
        }
        Err(error) => return Err(error.into()),
    };
    let written = file_time(fs::metadata(&path)?.modified()).0;
    let index = match RawIndex::parse(&data, repo) {
        Ok(index) => index,
        Err(GitError::InvalidFormat(_) | GitError::Unsupported(_)) => {
            reasons.push(unreadable(repo, &data));
            return Ok((RawIndex::empty(0), 0));
        }
        Err(error) => return Err(error.into()),
    };
    for (name, _) in &index.extensions {
        reasons.extend(match name {
            b"TREE" | b"REUC" | b"UNTR" | b"FSMN" | b"EOIE" | b"IEOT" => None,
            b"link" => Some(Reason::SplitIndex),
            b"sdir" => Some(Reason::SparseIndex),
            other => {
                let name = String::from_utf8_lossy(other).into_owned();
                Some(Reason::IndexExtension(name))
            }
        });
    }
    for (i, held) in index.entries.iter().enumerate() {
        let next = index.entries.get(i + 1);
        let twice = next.is_some_and(|next| next.entry.path == held.entry.path);
        let reason = match held.entry.mode {
            0o100_644 | 0o100_755 | 0o120_000 | 0o160_000 if held.entry.stage > 0 || !twice => {
                continue;
            }
            0o040_000 => Reason::SparseIndex,
            _ => Reason::IndexDamaged,
        };
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    Ok((index, written))
}

/// Split and sparse indexes hold names that no whole index may have.
fn unreadable(repo: &Repository, data: &[u8]) -> Reason {
    let holds = |name: &[u8]| data.windows(name.len()).any(|bytes| bytes == name);
    let shared = fs::read_dir(repo.git_dir()).is_ok_and(|entries| {
        let mut names = entries.flatten().map(|entry| entry.file_name());
        names.any(|name| name.to_string_lossy().starts_with("sharedindex."))
    });
    if shared && holds(b"link") {
        Reason::SplitIndex
    } else if holds(b"sdir\0\0\0\0") {
        Reason::SparseIndex
    } else {
        Reason::IndexDamaged
    }
}

/// The version for a repository without an index.
pub(super) fn new_version(config: &Config) -> u32 {
    let many = config.flag("feature.manyfiles") == Some(true);
    match config.get("index.version") {
        Some("4") => 4,
        None if many => 4,
        _ => 2,
    }
}

/// A path's new entry, or `None` to take it out.
pub(super) struct Change {
    pub path: Vec<u8>,
    pub new: Option<RawEntry>,
}

/// An entry without stat data: any later status reads the file.
pub(super) fn bare_entry(path: &[u8], mode: u32, id: ObjectId) -> RawEntry {
    RawEntry {
        entry: IndexEntry {
            ctime_seconds: 0,
            mtime_seconds: 0,
            mode,
            size: 0,
            id,
            stage: 0,
            assume_valid: false,
            skip_worktree: false,
            intent_to_add: false,
            path: path.to_vec(),
        },
        nanos: EntryStat::default(),
        owner: [0; 4],
    }
}

/// `clock` is a second before the file was read.
pub(super) fn file_entry(path: &[u8], file: &WorkFile, id: ObjectId, clock: u32) -> RawEntry {
    let mut made = bare_entry(path, file.mode, id);
    made.nanos = file.nanos();
    made.owner = file.owner;
    made.entry.ctime_seconds = file.stat.ctime.0;
    made.entry.mtime_seconds = file.stat.mtime.0;
    // git keeps the low 32 bits. Size 0 stands for "look at the content".
    #[allow(clippy::cast_possible_truncation)]
    if settled(file.stat.mtime.0, clock) {
        made.entry.size = file.stat.len as u32;
    }
    made
}

/// No later edit can carry this time: its second was over at `clock`.
pub(super) const fn settled(modified: u32, clock: u32) -> bool {
    modified.saturating_add(SETTLED) <= clock
}

/// The index with `changes` made, and whether a path came or went.
pub(super) fn apply(old: &RawIndex, changes: Vec<Change>) -> (RawIndex, bool) {
    let mut new: HashMap<Vec<u8>, Option<RawEntry>> = changes
        .into_iter()
        .map(|change| (change.path, change.new))
        .collect();
    let mut entries = Vec::with_capacity(old.entries.len() + new.len());
    let mut moved = false;
    for held in &old.entries {
        match new.remove(&held.entry.path) {
            None => entries.push(held.clone()),
            Some(Some(entry)) => entries.push(entry),
            Some(None) => moved = true,
        }
    }
    let added: Vec<_> = new.into_values().flatten().collect();
    moved |= !added.is_empty();
    entries.extend(added);
    entries.sort_by(|a, b| (&a.entry.path, a.entry.stage).cmp(&(&b.entry.path, b.entry.stage)));
    let index = RawIndex {
        version: old.version,
        entries,
        extensions: Vec::new(),
    };
    (index, moved)
}

/// Keep what is still true: resolved conflicts always, the untracked cache if
/// `untracked` says so. git makes the others again.
pub(super) fn extend(new: &mut RawIndex, old: &RawIndex, tree: Vec<u8>, untracked: bool) {
    new.extensions = vec![(*b"TREE", tree)];
    for (name, keep) in [(*b"REUC", true), (*b"UNTR", untracked)] {
        if let Some(data) = old.extension(name).filter(|_| keep) {
            new.extensions.push((name, data.to_vec()));
        }
    }
}

/// The bytes of the index file, read back to be sure of them.
pub(super) fn encode(repo: &Repository, index: &mut RawIndex) -> Outcome<Vec<u8>> {
    let extended = |held: &RawEntry| held.entry.skip_worktree || held.entry.intent_to_add;
    if index.version != 4 {
        index.version = if index.entries.iter().any(extended) {
            3
        } else {
            2
        };
    }
    let mut out = b"DIRC".to_vec();
    out.extend(index.version.to_be_bytes());
    let word = |value: usize| u32::try_from(value).map_err(|_| invalid("index is too large"));
    out.extend(word(index.entries.len())?.to_be_bytes());
    let mut previous: &[u8] = b"";
    for held in &index.entries {
        encode_entry(held, extended(held), index.version, previous, &mut out);
        previous = &held.entry.path;
    }
    for (name, data) in &index.extensions {
        out.extend(name);
        out.extend(word(data.len())?.to_be_bytes());
        out.extend(data);
    }
    let mut hasher = Hasher::new(repo.hash_kind());
    hasher.update(&out);
    out.extend(hasher.finish().as_bytes());
    if RawIndex::parse(&out, repo)? != *index {
        return Err(invalid("the new index did not read back").into());
    }
    Ok(out)
}

fn encode_entry(held: &RawEntry, extended: bool, version: u32, previous: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    let entry = &held.entry;
    let [device, inode, user, group] = held.owner;
    for word in [
        entry.ctime_seconds,
        held.nanos.ctime_nanos,
        entry.mtime_seconds,
        held.nanos.mtime_nanos,
        device,
        inode,
        entry.mode,
        user,
        group,
        entry.size,
    ] {
        out.extend(word.to_be_bytes());
    }
    out.extend(entry.id.as_bytes());
    let length = u16::try_from(entry.path.len()).unwrap_or(0xfff).min(0xfff);
    let flags = length
        | u16::from(entry.stage) << 12
        | u16::from(extended) << 14
        | u16::from(entry.assume_valid) << 15;
    out.extend(flags.to_be_bytes());
    if extended {
        let more = u16::from(entry.skip_worktree) << 14 | u16::from(entry.intent_to_add) << 13;
        out.extend(more.to_be_bytes());
    }
    if version == 4 {
        let shared = previous
            .iter()
            .zip(&entry.path)
            .take_while(|(a, b)| a == b)
            .count();
        variable_width(previous.len() - shared, out);
        out.extend(&entry.path[shared..]);
        out.push(0);
    } else {
        out.extend(&entry.path);
        // One to eight NULs, up to a multiple of eight.
        let padded = (out.len() - start + 8) / 8 * 8;
        out.resize(start + padded, 0);
    }
}

#[allow(clippy::cast_possible_truncation)] // seven bits
fn variable_width(mut value: usize, out: &mut Vec<u8>) {
    let mut bytes = vec![(value & 0x7f) as u8];
    value >>= 7;
    while value > 0 {
        value -= 1;
        bytes.push(0x80 | (value & 0x7f) as u8);
        value >>= 7;
    }
    bytes.reverse();
    out.extend(bytes);
}
