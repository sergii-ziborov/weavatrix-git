//! For tests: stop the process, fail, or keep a record at a step on the disk.

use std::{
    cell::RefCell,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The step at which a child process of a test dies.
pub(super) const STOP: &str = "WEAVATRIX_TEST_STOP_AT";

#[derive(Clone, Debug)]
pub(super) enum Step {
    Create(PathBuf),
    Write(PathBuf, Vec<u8>),
    Sync(PathBuf),
    Rename(PathBuf, PathBuf),
    Remove(PathBuf),
    Folder(PathBuf),
    Cut(PathBuf, u64),
    Touch,
}

#[derive(Default)]
pub(super) struct Record {
    pub steps: Vec<Step>,
    /// Die, or fail with an error, at this step, counted from 0.
    pub stop_at: Option<usize>,
    pub fail_at: Option<usize>,
}

pub(super) type Shared = Arc<Mutex<Record>>;

thread_local! {
    // clippy does not see that it is const already.
    #[allow(clippy::missing_const_for_thread_local)]
    static CURRENT: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

#[derive(Clone)]
pub(super) struct Probe(Shared);

/// Watch the writers this thread makes from now on.
pub(super) fn watch(fail_at: Option<usize>) -> Shared {
    let shared = Shared::default();
    shared.lock().unwrap().fail_at = fail_at;
    CURRENT.set(Some(Arc::clone(&shared)));
    shared
}

impl Probe {
    pub(super) fn current() -> Self {
        let shared = CURRENT.with_borrow(Clone::clone).unwrap_or_default();
        if let Some(stop) = std::env::var(STOP).ok().and_then(|text| text.parse().ok()) {
            shared.lock().unwrap().stop_at = Some(stop);
        }
        Self(shared)
    }

    fn step(&self, step: Step) -> io::Result<()> {
        let mut record = self.0.lock().unwrap();
        let number = record.steps.len();
        if record.stop_at == Some(number) {
            // No destructor runs, like when the power goes.
            std::process::abort();
        }
        record.steps.push(step);
        if record.fail_at == Some(number) {
            return Err(io::Error::other("a test made this step fail"));
        }
        Ok(())
    }

    pub(super) fn create(&self, path: &Path) -> io::Result<()> {
        self.step(Step::Create(path.to_owned()))
    }

    pub(super) fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.step(Step::Write(path.to_owned(), data.to_vec()))
    }

    pub(super) fn sync(&self, path: &Path) -> io::Result<()> {
        self.step(Step::Sync(path.to_owned()))
    }

    pub(super) fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.step(Step::Rename(from.to_owned(), to.to_owned()))
    }

    pub(super) fn remove(&self, path: &Path) -> io::Result<()> {
        self.step(Step::Remove(path.to_owned()))
    }

    pub(super) fn folder(&self, path: &Path) -> io::Result<()> {
        self.step(Step::Folder(path.to_owned()))
    }

    pub(super) fn cut(&self, path: &Path, length: u64) -> io::Result<()> {
        self.step(Step::Cut(path.to_owned(), length))
    }

    pub(super) fn touch(&self) -> io::Result<()> {
        self.step(Step::Touch)
    }
}
