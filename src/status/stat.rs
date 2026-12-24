//! What a folder listing says about one name, in the index's terms.

use std::{
    fs::{self, FileType, Metadata},
    path::Path,
};

use crate::index::file_time;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Folder,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stat {
    pub kind: Kind,
    pub len: u64,
    pub mtime: (u32, u32),
    pub ctime: (u32, u32),
    pub executable: bool,
}

/// `path` is only asked for a reparse point, to tell a junction from a link.
pub(crate) fn of(metadata: &Metadata, path: impl FnOnce() -> std::path::PathBuf) -> Stat {
    let file_type = metadata.file_type();
    let kind = if file_type.is_symlink() {
        if junction(file_type, path) {
            Kind::Folder
        } else {
            Kind::Link
        }
    } else if file_type.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    };
    let (mtime, ctime, executable) = times(metadata);
    Stat {
        kind,
        len: metadata.len(),
        mtime,
        ctime,
        executable,
    }
}

/// git on Windows walks into a junction as into any folder. Its target is
/// always absolute, unlike that of the links git itself makes.
#[cfg(windows)]
fn junction(file_type: FileType, path: impl FnOnce() -> std::path::PathBuf) -> bool {
    use std::os::windows::fs::FileTypeExt;
    file_type.is_symlink_dir() && fs::read_link(path()).is_ok_and(|to| Path::new(&to).is_absolute())
}

#[cfg(not(windows))]
fn junction(_: FileType, _: impl FnOnce() -> std::path::PathBuf) -> bool {
    false
}

#[cfg(unix)]
fn times(metadata: &Metadata) -> ((u32, u32), (u32, u32), bool) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ctime = (metadata.ctime() as u32, metadata.ctime_nsec() as u32);
    let executable = metadata.permissions().mode() & 0o100 != 0;
    (file_time(metadata.modified()), ctime, executable)
}

#[cfg(not(unix))]
fn times(metadata: &Metadata) -> ((u32, u32), (u32, u32), bool) {
    let modified = file_time(metadata.modified());
    (modified, file_time(metadata.created()), false)
}

/// The bytes a link stores: its target with forward slashes.
pub(crate) fn link_target(path: &Path) -> std::io::Result<Vec<u8>> {
    let target = fs::read_link(path)?;
    Ok(target.to_string_lossy().replace('\\', "/").into_bytes())
}
