//! The findings of a scan, gathered per thread.

use super::{State, Undecided, cache::Remembered};

/// What one thread found; merged at the end.
#[derive(Default)]
pub(super) struct Gathered {
    pub matched: Vec<usize>,
    pub changed: Vec<(usize, State)>,
    pub remember: Vec<(Vec<u8>, Remembered)>,
    pub untracked: Vec<Vec<u8>>,
    pub ignored: Vec<Vec<u8>>,
    pub odd: Vec<(Vec<u8>, Undecided)>,
    /// Tracked folders that turned out to be links.
    pub links: Vec<Vec<u8>>,
    pub hashed: u64,
    pub seen: u64,
    /// Order-free digest of every name, size and time met.
    pub digest: u64,
}

impl Gathered {
    pub(super) fn merge(&mut self, other: Self) {
        self.matched.extend(other.matched);
        self.changed.extend(other.changed);
        self.remember.extend(other.remember);
        self.untracked.extend(other.untracked);
        self.ignored.extend(other.ignored);
        self.odd.extend(other.odd);
        self.links.extend(other.links);
        self.hashed += other.hashed;
        self.seen += other.seen;
        self.digest = self.digest.wrapping_add(other.digest);
    }
}
