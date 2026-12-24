//! New loose objects.

use std::{
    collections::HashSet,
    io,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    deflate,
    disk::Disk,
    reason::{Outcome, WriteError},
};
use crate::{
    GitError, HashKind, ObjectId, ObjectKind, Repository, error::invalid, hash::Hasher, inflate,
    loose, parallel::map_slice,
};

pub(super) struct NewObject {
    pub kind: ObjectKind,
    pub id: ObjectId,
    pub data: Vec<u8>,
}

fn header(kind: ObjectKind, length: usize) -> Vec<u8> {
    format!("{} {length}\0", kind.as_str()).into_bytes()
}

impl NewObject {
    pub(super) fn new(kind: ObjectKind, data: Vec<u8>, hash: HashKind) -> Self {
        let mut hasher = Hasher::new(hash);
        hasher.update(&header(kind, data.len()));
        hasher.update(&data);
        Self {
            kind,
            id: hasher.finish(),
            data,
        }
    }
}

/// Write all, some at a time. After this each is on disk and flushed.
pub(super) fn store(disk: &Disk, repo: &Repository, objects: &[NewObject]) -> Outcome<()> {
    // Equal files are one object; two threads must not write it at once.
    let mut seen = HashSet::new();
    let objects: Vec<&NewObject> = objects
        .iter()
        .filter(|object| seen.insert(object.id))
        .collect();
    map_slice(&objects, |object| write_one(disk, repo, object))
        .into_iter()
        .collect()
}

fn write_one(disk: &Disk, repo: &Repository, object: &NewObject) -> Outcome<()> {
    let hex = object.id.to_hex();
    let objects = repo.common_dir().join("objects");
    let folder = objects.join(&hex[..2]);
    let path = folder.join(&hex[2..]);
    match loose::read(&objects, object.id, repo.limits().max_object_bytes) {
        Ok(Some(held)) => {
            same(object, held.kind, &held.data)?;
            // Pruned just now, or not ours to touch: write it again.
            if disk.touch(&path).is_ok() {
                return Ok(());
            }
        }
        // Cut short, say by a power failure: the right content takes its place.
        Ok(None) | Err(GitError::InvalidFormat(_)) => {}
        Err(error) => return Err(error.into()),
    }
    // An object that is only in a pack or an alternate gets a loose copy: gc
    // could be about to drop the old one. git packs it again later.
    if repo.contains(object.id)
        && let Ok(held) = repo.object_shared(object.id)
    {
        same(object, held.kind, &held.data)?;
    }
    let packed = pack(object)?;
    let temporary = folder.join(temporary_name());
    let mut done = Ok(());
    for _ in 0..3 {
        disk.create_folders(&folder)?;
        done = place(disk, &temporary, &path, &packed);
        // `git gc` removes a folder that it emptied.
        let gone = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        if !done.as_ref().is_err_and(gone) {
            break;
        }
    }
    if done.is_err() {
        disk.remove(&temporary).ok();
        // Another program may have stored the same object just now.
        if let Ok(Some(held)) = loose::read(&objects, object.id, repo.limits().max_object_bytes) {
            return same(object, held.kind, &held.data);
        }
    }
    Ok(done?)
}

fn same(object: &NewObject, kind: ObjectKind, data: &[u8]) -> Outcome<()> {
    if object.kind == kind && object.data == data {
        Ok(())
    } else {
        Err(WriteError::IdCollision(object.id))
    }
}

/// The zlib stream, read back to be sure of it.
fn pack(object: &NewObject) -> Outcome<Vec<u8>> {
    let mut raw = header(object.kind, object.data.len());
    raw.extend(&object.data);
    let packed = deflate::zlib(&raw);
    let (back, used) = inflate::zlib(&packed, raw.len())?;
    if back != raw || used != packed.len() {
        return Err(invalid("a new object did not read back").into());
    }
    Ok(packed)
}

fn place(disk: &Disk, temporary: &Path, path: &Path, packed: &[u8]) -> io::Result<()> {
    let mut file = disk.create(temporary)?;
    disk.write(&mut file, temporary, packed)?;
    disk.protect(&file)?;
    disk.sync(&file, temporary)?;
    drop(file);
    disk.rename(temporary, path)
}

/// git prunes stale files of this name.
fn temporary_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    format!(
        "tmp_obj_{:x}_{:x}_{:x}",
        std::process::id(),
        now.unwrap_or_default().as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}
