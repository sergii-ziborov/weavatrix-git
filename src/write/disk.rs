//! The only place that changes the disk. Each change is one step, so tests can
//! stop, fail or replay the work at any of them.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

/// How long to wait for a virus scanner or another reader to let go.
const PATIENCE: Duration = Duration::from_secs(1);

pub(super) struct Disk {
    #[cfg(test)]
    probe: super::probe::Probe,
}

#[allow(clippy::unused_self)] // the tests watch through it
impl Disk {
    pub(super) fn new() -> Self {
        Self {
            #[cfg(test)]
            probe: super::probe::Probe::current(),
        }
    }

    /// A new file; an existing one is an error.
    pub(super) fn create(&self, path: &Path) -> io::Result<File> {
        #[cfg(test)]
        self.probe.create(path)?;
        patient(|| OpenOptions::new().write(true).create_new(true).open(path))
    }

    pub(super) fn write(&self, file: &mut File, path: &Path, data: &[u8]) -> io::Result<()> {
        #[cfg(test)]
        self.probe.write(path, data)?;
        let _ = path;
        file.write_all(data)
    }

    /// Objects are read only, as git makes them.
    pub(super) fn protect(&self, file: &File) -> io::Result<()> {
        let mut permissions = file.metadata()?.permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions)
    }

    pub(super) fn sync(&self, file: &File, path: &Path) -> io::Result<()> {
        #[cfg(test)]
        self.probe.sync(path)?;
        let _ = path;
        file.sync_all()
    }

    pub(super) fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        #[cfg(test)]
        self.probe.rename(from, to)?;
        patient(|| fs::rename(from, to))?;
        // Windows gives std no way to flush a folder; NTFS logs the rename.
        // The rename is done, so a file system that cannot flush is no error.
        #[cfg(unix)]
        if let Some(folder) = to.parent()
            && let Ok(folder) = File::open(folder)
        {
            folder.sync_all().ok();
        }
        Ok(())
    }

    pub(super) fn remove(&self, path: &Path) -> io::Result<()> {
        #[cfg(test)]
        self.probe.remove(path)?;
        patient(|| fs::remove_file(path))
    }

    pub(super) fn create_folders(&self, path: &Path) -> io::Result<()> {
        if path.is_dir() {
            return Ok(());
        }
        #[cfg(test)]
        self.probe.folder(path)?;
        fs::create_dir_all(path)
    }

    /// Cut a file we appended to back to its old length.
    pub(super) fn cut(&self, file: &File, path: &Path, length: u64) -> io::Result<()> {
        #[cfg(test)]
        self.probe.cut(path, length)?;
        let _ = path;
        file.set_len(length)?;
        file.sync_all()
    }

    /// Give an object that is needed again a new time, so gc keeps it.
    pub(super) fn touch(&self, path: &Path) -> io::Result<()> {
        #[cfg(test)]
        self.probe.touch()?;
        patient(|| touch(path))
    }
}

/// Objects are read only; Windows then refuses to open them for a new time.
fn touch(path: &Path) -> io::Result<()> {
    let before = fs::metadata(path)?.permissions();
    #[cfg(windows)]
    {
        let mut open = before.clone();
        #[allow(clippy::permissions_set_readonly_false)] // Windows only
        open.set_readonly(false);
        fs::set_permissions(path, open)?;
    }
    #[cfg(windows)]
    let file = OpenOptions::new().write(true).open(path);
    #[cfg(not(windows))]
    let file = File::open(path);
    let done = file.and_then(|file| file.set_modified(SystemTime::now()));
    fs::set_permissions(path, before)?;
    done
}

/// On Windows a file someone has open cannot be replaced for a moment.
pub(super) fn patient<T>(mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    loop {
        match act() {
            Err(error) if busy(&error) && start.elapsed() < PATIENCE => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// Access denied, sharing violation, lock violation, or a delete that waits.
fn busy(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33 | 303))
}
