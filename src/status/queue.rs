//! The threads of a scan and the folders waiting for them.

use std::sync::{Condvar, Mutex, PoisonError};

use super::{context::Scan, gathered::Gathered};
use crate::{Result, ignore::Chain};

/// One folder to read.
pub(super) struct Task {
    /// Empty for the root, else ending in `/`.
    pub folder: Vec<u8>,
    pub chain: Chain,
    pub ignored: bool,
    pub depth: usize,
}

/// Folders waiting, and how many are being read.
struct Queue {
    tasks: Mutex<(Vec<Task>, usize)>,
    wake: Condvar,
}

impl Queue {
    fn take(&self) -> Option<Task> {
        let mut state = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(task) = state.0.pop() {
                state.1 += 1;
                return Some(task);
            }
            if state.1 == 0 {
                self.wake.notify_all();
                return None;
            }
            state = self
                .wake
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn done(&self, next: Vec<Task>) {
        let mut state = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        state.0.extend(next);
        state.1 -= 1;
        self.wake.notify_all();
    }
}

impl Scan<'_> {
    pub(super) fn run(&self) -> Result<Gathered> {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let workers = match self.options.workers {
            0 => cores.min(8).min(1 + self.folders.len() / 4),
            chosen => chosen.min(64),
        };
        let root = Task {
            folder: Vec::new(),
            chain: self.rules.ignore_base.clone(),
            ignored: false,
            depth: 0,
        };
        let queue = Queue {
            tasks: Mutex::new((vec![root], 0)),
            wake: Condvar::new(),
        };
        let parts: Vec<Result<Gathered>> = std::thread::scope(|scope| {
            let others: Vec<_> = (1..workers)
                .map(|_| scope.spawn(|| self.work(&queue)))
                .collect();
            let mine = self.work(&queue);
            others
                .into_iter()
                .map(|handle| handle.join().expect("scan thread"))
                .chain([mine])
                .collect()
        });
        let mut all = Gathered::default();
        for part in parts {
            all.merge(part?);
        }
        Ok(all)
    }

    fn work(&self, queue: &Queue) -> Result<Gathered> {
        let mut out = Gathered::default();
        let mut failed = None;
        while let Some(task) = queue.take() {
            let mut next = Vec::new();
            if failed.is_none() {
                failed = self.folder(&task, &mut out, &mut next).err();
            }
            queue.done(next);
        }
        failed.map_or(Ok(out), Err)
    }
}
