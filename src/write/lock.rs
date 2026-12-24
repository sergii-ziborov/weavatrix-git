//! git's lock files: `<name>.lock`, made only if absent, renamed into place.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::{
    disk::Disk,
    reason::{Outcome, Reason},
};
use crate::index::file_time;

/// A lock we made. Dropping it removes the file, unless it was renamed.
pub(super) struct Lock<'d> {
    disk: &'d Disk,
    path: PathBuf,
    /// `None` once it is closed for the rename.
    file: Option<File>,
    /// The name is still ours to remove.
    ours: bool,
}

/// `HEAD` to `HEAD.lock`.
pub(super) fn lock_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

/// The reason to give if `target` is locked now.
pub(super) fn held(target: &Path) -> Option<Reason> {
    let path = lock_path(target);
    fs::symlink_metadata(&path).is_ok().then(|| reason(path))
}

fn reason(path: PathBuf) -> Reason {
    let written = fs::symlink_metadata(&path).and_then(|metadata| metadata.modified());
    let age = written
        .ok()
        .and_then(|time| SystemTime::now().duration_since(time).ok());
    Reason::Locked {
        path,
        age_seconds: age.map(|age| age.as_secs()),
    }
}

impl<'d> Lock<'d> {
    /// Lock `target`, or say who holds it.
    pub(super) fn take(disk: &'d Disk, target: &Path) -> Outcome<Self> {
        let path = lock_path(target);
        match disk.create(&path) {
            Ok(file) => Ok(Self {
                disk,
                path,
                file: Some(file),
                ours: true,
            }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(reason(path).into()),
            Err(error) => Err(error.into()),
        }
    }

    /// Seconds at which the file system says the lock was made.
    pub(super) fn made_at(&self) -> u32 {
        let time = self.file.as_ref().map(|file| {
            let modified = file.metadata().and_then(|metadata| metadata.modified());
            file_time(modified).0
        });
        time.unwrap_or_default()
    }

    /// Write the whole new content and flush it.
    pub(super) fn fill(&mut self, data: &[u8]) -> io::Result<()> {
        let file = self.file.as_mut().expect("a held lock");
        self.disk.write(file, &self.path, data)?;
        self.disk.sync(file, &self.path)
    }

    /// Put the filled lock in place of `target`. After an error it stays locked
    /// until it is dropped, so the caller can still undo other things.
    pub(super) fn publish(&mut self, target: &Path) -> io::Result<()> {
        drop(self.file.take());
        let done = self.disk.rename(&self.path, target);
        // In place, or taken away: the name may now be someone else's lock.
        self.ours = done
            .as_ref()
            .is_err_and(|error| error.kind() != io::ErrorKind::NotFound);
        done
    }
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        drop(self.file.take());
        if self.ours {
            self.disk.remove(&self.path).ok();
        }
    }
}
