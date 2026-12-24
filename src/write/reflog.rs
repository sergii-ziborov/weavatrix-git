//! One line in the log of HEAD and one in that of its branch.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
};

use super::{
    disk::{Disk, patient},
    reason::{Outcome, Reason},
    refs::HeadRef,
};
use crate::{Repository, config::Config};

/// The logs, open and measured before anything else is moved.
pub(super) struct Logs<'d> {
    disk: &'d Disk,
    logs: Vec<Log>,
}

struct Log {
    path: PathBuf,
    /// `None` once it is closed for good.
    file: Option<File>,
    length: u64,
    made: bool,
    whole: bool,
}

/// `core.logAllRefUpdates`: off means that only existing logs go on.
fn paths(repo: &Repository, config: &Config, head: &HeadRef) -> Vec<PathBuf> {
    let wanted = config.get("core.logallrefupdates");
    let make = wanted.is_some_and(|value| value.eq_ignore_ascii_case("always"))
        || config.flag("core.logallrefupdates").unwrap_or(true);
    let own = repo.git_dir().join("logs").join("HEAD");
    let branch = head.branch.as_ref();
    let branch = branch.map(|name| repo.common_dir().join("logs").join(name));
    [Some(own), branch]
        .into_iter()
        .flatten()
        .filter(|path| make || path.exists())
        .collect()
}

pub(super) fn conflict(repo: &Repository, config: &Config, head: &HeadRef) -> Option<Reason> {
    let blocked = paths(repo, config, head)
        .iter()
        .any(|path| path.is_dir() || path.ancestors().skip(1).any(std::path::Path::is_file));
    blocked.then(|| Reason::RefConflict(head.branch.clone().unwrap_or_default()))
}

impl<'d> Logs<'d> {
    /// The refs are locked, so nobody else writes these files now.
    pub(super) fn open(
        disk: &'d Disk,
        repo: &Repository,
        config: &Config,
        head: &HeadRef,
    ) -> Outcome<Self> {
        let mut logs = Self {
            disk,
            logs: Vec::new(),
        };
        for path in paths(repo, config, head) {
            let made = !path.exists();
            if made {
                if let Some(folder) = path.parent() {
                    disk.create_folders(folder)?;
                }
                drop(disk.create(&path)?);
            }
            // Known from here on, so an error removes what was made.
            logs.logs.push(Log {
                path: path.clone(),
                file: None,
                length: 0,
                made,
                whole: true,
            });
            let log = logs.logs.last_mut().expect("just added");
            let mut file = patient(|| OpenOptions::new().read(true).write(true).open(&path))?;
            log.length = file.metadata()?.len();
            if log.length > 0 {
                file.seek(SeekFrom::End(-1))?;
                let mut last = [0];
                file.read_exact(&mut last)?;
                log.whole = last == *b"\n";
            }
            file.seek(SeekFrom::End(0))?;
            log.file = Some(file);
        }
        Ok(logs)
    }

    pub(super) fn append(&mut self, line: &str) -> io::Result<()> {
        for log in &mut self.logs {
            let gap = if log.whole { "" } else { "\n" };
            let file = log.file.as_mut().expect("an open log");
            let data = format!("{gap}{line}");
            self.disk.write(file, &log.path, data.as_bytes())?;
            self.disk.sync(file, &log.path)?;
        }
        Ok(())
    }

    /// The branch moved: the lines stay.
    pub(super) fn keep(mut self) {
        self.logs.clear();
    }
}

impl Drop for Logs<'_> {
    /// The branch did not move: take our lines out again.
    fn drop(&mut self) {
        for mut log in self.logs.drain(..) {
            let file = log.file.take();
            if log.made {
                drop(file);
                self.disk.remove(&log.path).ok();
            } else if let Some(file) = file {
                let grown = file.metadata().is_ok_and(|now| now.len() > log.length);
                if grown {
                    self.disk.cut(&file, &log.path, log.length).ok();
                }
            }
        }
    }
}
