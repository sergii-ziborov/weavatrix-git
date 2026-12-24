//! Commits on each side of two tips, as `git rev-list --left-right --count`.

use std::collections::{BinaryHeap, HashMap, HashSet, hash_map::Entry};

use crate::{GitError, ObjectId, Repository, Result, refs};

/// Where a branch stands against its upstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracking {
    /// The upstream ref does not exist.
    Gone,
    Counted {
        ahead: u32,
        behind: u32,
    },
    /// More commits than the walk limit.
    TooFar,
}

const OURS: u8 = 1;
const THEIRS: u8 = 2;
const BOTH: u8 = OURS | THEIRS;

/// Extra commits walked once everything left is common, for skewed clocks.
const SLOP: usize = 32;

#[derive(Default)]
struct Paint {
    sides: HashMap<ObjectId, u8>,
    queue: BinaryHeap<(i64, ObjectId)>,
    queued: HashSet<ObjectId>,
    parents: HashMap<ObjectId, (i64, Vec<ObjectId>)>,
    /// Queued commits still on one side only.
    open: usize,
}

impl Paint {
    fn add(&mut self, repo: &Repository, id: ObjectId, sides: u8) -> Result<()> {
        let before = self.sides.get(&id).copied().unwrap_or(0);
        let after = before | sides;
        if before == after {
            return Ok(());
        }
        self.sides.insert(id, after);
        if self.queued.contains(&id) {
            if after == BOTH {
                self.open -= 1;
            }
            return Ok(());
        }
        let time = match self.parents.entry(id) {
            Entry::Occupied(known) => known.get().0,
            Entry::Vacant(slot) => {
                let commit = repo.commit_metadata(id)?;
                slot.insert((commit.committer_time, commit.parents)).0
            }
        };
        self.queue.push((time, id));
        self.queued.insert(id);
        self.open += usize::from(after != BOTH);
        Ok(())
    }
}

impl Repository {
    pub fn ahead_behind(
        &self,
        ours: ObjectId,
        theirs: ObjectId,
        max_walk: usize,
    ) -> Result<Tracking> {
        let shallow: HashSet<String> = refs::read_text(&self.common_dir().join("shallow"))?
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default();
        let mut paint = Paint::default();
        paint.add(self, ours, OURS)?;
        paint.add(self, theirs, THEIRS)?;
        let mut slop = SLOP;
        let mut walked = 0_usize;
        while let Some((_, id)) = paint.queue.pop() {
            paint.queued.remove(&id);
            let sides = paint.sides[&id];
            if sides != BOTH {
                paint.open -= 1;
                slop = SLOP;
            } else if paint.open == 0 {
                if slop == 0 {
                    break;
                }
                slop -= 1;
            }
            walked += 1;
            if walked > max_walk {
                return Ok(Tracking::TooFar);
            }
            if shallow.contains(&id.to_hex()) {
                continue;
            }
            for parent in paint.parents[&id].1.clone() {
                match paint.add(self, parent, sides) {
                    Err(GitError::NotFound(_)) if !shallow.is_empty() => {}
                    other => other?,
                }
            }
        }
        let count = |side: u8| {
            let found = paint.sides.values().filter(|value| **value == side).count();
            u32::try_from(found).unwrap_or(u32::MAX)
        };
        Ok(Tracking::Counted {
            ahead: count(OURS),
            behind: count(THEIRS),
        })
    }
}
