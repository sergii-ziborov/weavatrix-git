//! Stage, unstage and commit, only with the feature `write`.
//!
//! Everything git would do that this crate does not know to do exactly the
//! same way is a [`Reason`]; then nothing is written and git can be run
//! instead. Hooks, signing, filters and the network are always git's.
//!
//! ```no_run
//! use weavatrix_git::{Repository, write::{
//!     Author, CommitRequest, CommitTime, PartlyStaged, Pick, What, WriteError, Writer,
//! }};
//!
//! let repository = Repository::open(".")?;
//! let writer = Writer::new(&repository)?;
//! let request = CommitRequest {
//!     message: "Fix the parser".to_owned(),
//!     author: Author::FromConfig,
//!     time: CommitTime { seconds: 1_798_000_000, offset_minutes: 120 },
//!     what: What::Only(vec![Pick::Path(b"src/parser.rs".to_vec())]),
//!     partly_staged: PartlyStaged::Refuse,
//! };
//! match writer.commit(&request) {
//!     Ok(done) => println!("{}", done.id),
//!     Err(WriteError::Refused(reasons)) if reasons.iter().all(|r| r.git_can_do_it()) => {
//!         println!("run git commit instead");
//!     }
//!     Err(error) => println!("{error}"),
//! }
//! # Ok::<_, weavatrix_git::GitError>(())
//! ```

mod checks;
mod commit;
mod content;
#[cfg(test)]
mod crash_tests;
mod deflate;
mod disk;
mod hooks;
mod identity;
mod index_file;
mod lock;
mod message;
mod names;
mod object;
mod pick;
#[cfg(test)]
mod probe;
mod racy;
mod reason;
mod reflog;
mod refs;
mod request;
mod select;
mod session;
mod stage;
mod trees;
mod views;
mod work_file;

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub use pick::HunkPick;
pub use reason::{Readiness, Reason, WriteError};
pub use request::{
    Author, CommitDone, CommitRequest, CommitTime, PartlyStaged, Pick, StageDone, What,
};

use crate::{OpenOptions, Repository, Result, work_rules::WorkRules};
use checks::Purpose;
use disk::Disk;
use reason::Outcome;
use stage::Way;

/// Writes to one repository. It keeps only where that is and how to open it;
/// every call looks at the disk afresh.
#[derive(Clone, Debug)]
pub struct Writer {
    start: PathBuf,
    git_dir: PathBuf,
    options: OpenOptions,
}

impl Writer {
    pub fn new(repository: &Repository) -> Result<Self> {
        let start = repository.work_dir().unwrap_or(repository.git_dir());
        Ok(Self {
            start: start.to_owned(),
            git_dir: repository.git_dir().canonicalize()?,
            options: OpenOptions {
                limits: *repository.limits(),
                system_config: repository.system_config.clone(),
            },
        })
    }

    /// Whether `stage` would do these paths now. Advice: `stage` checks again.
    pub fn can_stage(&self, paths: &[&[u8]]) -> Result<Readiness> {
        readiness(self.open(Purpose::Stage).and_then(|repo| {
            unlocked(&repo, Purpose::Stage)?;
            stage::run(None, &repo, now(), paths, Way::In).map(|_| ())
        }))
    }

    /// Whether `commit` would do this now. Advice: `commit` checks again.
    pub fn can_commit(&self, request: &CommitRequest) -> Result<Readiness> {
        readiness(self.open(Purpose::Commit).and_then(|repo| {
            unlocked(&repo, Purpose::Commit)?;
            commit::look(&repo, now(), request)
        }))
    }

    /// Put the work files, or their deletion, into the index. `dir/` takes all
    /// changes below it.
    pub fn stage(&self, paths: &[&[u8]]) -> std::result::Result<StageDone, WriteError> {
        let repo = self.open(Purpose::Stage)?;
        stage::run(Some(&Disk::new()), &repo, 0, paths, Way::In)
    }

    /// Put HEAD's version back into the index. Work files stay as they are.
    pub fn unstage(&self, paths: &[&[u8]]) -> std::result::Result<StageDone, WriteError> {
        let repo = self.open(Purpose::Stage)?;
        stage::run(Some(&Disk::new()), &repo, 0, paths, Way::Out)
    }

    /// Commit to the current branch, or to a detached HEAD.
    pub fn commit(&self, request: &CommitRequest) -> std::result::Result<CommitDone, WriteError> {
        let repo = self.open(Purpose::Commit)?;
        commit::run(&Disk::new(), &repo, request)
    }

    /// Open anew and check the repository before a lock is made in it.
    fn open(&self, purpose: Purpose) -> Outcome<Repository> {
        let repo = Repository::open_with_options(&self.start, self.options.clone())?;
        if repo.git_dir().canonicalize()? != self.git_dir {
            let why = "another repository is there now".to_owned();
            return Err(Reason::WorkTreeUnproven(why).into());
        }
        if let Some(reason) = checks::unusable(&repo) {
            return Err(reason.into());
        }
        let mut reasons = Vec::new();
        let nothing = |_: &[u8]| None;
        let rules = WorkRules::load(&repo, &nothing)?;
        checks::repository(&repo, &rules, purpose, &mut reasons)?;
        drop(rules);
        if reasons.is_empty() {
            Ok(repo)
        } else {
            Err(WriteError::Refused(reasons))
        }
    }
}

fn unlocked(repo: &Repository, purpose: Purpose) -> Outcome<()> {
    let mut targets = vec![repo.git_dir().join("index")];
    if purpose == Purpose::Commit {
        targets.push(repo.git_dir().join("HEAD"));
        if let Some(name) = refs::read(repo)?.branch {
            targets.push(repo.common_dir().join(name));
        }
    }
    let held: Vec<_> = targets.iter().filter_map(|path| lock::held(path)).collect();
    if held.is_empty() {
        Ok(())
    } else {
        Err(WriteError::Refused(held))
    }
}

fn now() -> u32 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    #[allow(clippy::cast_possible_truncation)] // as the index stores it
    let seconds = since.unwrap_or_default().as_secs() as u32;
    seconds
}

fn readiness(result: Outcome<()>) -> Result<Readiness> {
    match result {
        Ok(()) => Ok(Readiness::Ready),
        Err(WriteError::Refused(reasons)) => Ok(Readiness::Reasons(reasons)),
        Err(WriteError::Stale(path)) => Ok(Readiness::Reasons(vec![Reason::Changed(path)])),
        Err(WriteError::Git(error)) => Err(error),
        Err(other) => Err(crate::error::invalid(other.to_string())),
    }
}
