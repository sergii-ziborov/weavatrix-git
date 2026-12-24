//! Some hunks of one file's diff.

use super::reason::{Outcome, WriteError};
use crate::{DiffBody, FileDiff, Hunk, LineEnd, LineKind, ObjectId, error::invalid};

/// Chosen hunks of a `diff_work` result. The commit takes HEAD's file with
/// just these changes, and only while the work file is still the diffed one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HunkPick {
    pub(super) path: Vec<u8>,
    pub(super) old: (u32, ObjectId),
    pub(super) new: ObjectId,
    edits: Vec<Edit>,
    /// Every hunk was chosen: the result must be the work file itself.
    whole: bool,
}

/// Old lines `from..from + removed.len()` give way to `added`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Edit {
    from: usize,
    removed: Vec<Vec<u8>>,
    added: Vec<Vec<u8>>,
}

impl HunkPick {
    /// `diff` comes from `diff_work`, `hunks` are positions in it. `None` if
    /// the file is new, gone, binary or of another type, or a position is not
    /// there: pick the whole path then.
    #[must_use]
    pub fn new(diff: &FileDiff, hunks: &[usize]) -> Option<Self> {
        let DiffBody::Lines { hunks: all, .. } = &diff.body else {
            return None;
        };
        let (old, new) = (diff.old?, diff.new?);
        let regular = |mode: u32| mode & 0o170_000 == 0o100_000;
        if !regular(old.mode) || !regular(new.mode) || diff.path.is_empty() {
            return None;
        }
        let mut chosen = hunks.to_vec();
        chosen.sort_unstable();
        chosen.dedup();
        if chosen.is_empty() {
            return None;
        }
        let mut edits = Vec::new();
        for i in &chosen {
            edits_of(all.get(*i)?, &mut edits)?;
        }
        Some(Self {
            path: diff.path.clone(),
            old: (old.mode, old.id),
            new: new.id,
            edits,
            whole: chosen.len() == all.len(),
        })
    }

    /// The old content with the chosen changes.
    pub(super) fn apply(&self, old: &[u8]) -> Outcome<Vec<u8>> {
        let stale = || WriteError::Stale(self.path.clone());
        let lines: Vec<&[u8]> = old.split_inclusive(|byte| *byte == b'\n').collect();
        let mut out: Vec<&[u8]> = Vec::with_capacity(lines.len());
        let mut at = 0;
        for edit in &self.edits {
            let end = edit.from + edit.removed.len();
            if edit.from < at || end > lines.len() {
                return Err(stale());
            }
            out.extend(&lines[at..edit.from]);
            if lines[edit.from..end] != edit.removed[..] {
                return Err(stale());
            }
            out.extend(edit.added.iter().map(Vec::as_slice));
            at = end;
        }
        out.extend(&lines[at..]);
        // Only the last line of a file can lack its newline.
        let cut = out.len().saturating_sub(1);
        if out[..cut].iter().any(|line| !line.ends_with(b"\n")) {
            return Err(stale());
        }
        Ok(out.concat())
    }

    /// Check a full pick against the id the diff named.
    pub(super) fn verify(&self, made: ObjectId) -> Outcome<()> {
        if self.whole && made != self.new {
            return Err(
                invalid("hunks do not give the file; diff with ignore_cr_at_eol off").into(),
            );
        }
        Ok(())
    }
}

fn edits_of(hunk: &Hunk, edits: &mut Vec<Edit>) -> Option<()> {
    let number = |value: u32| usize::try_from(value).ok();
    // The old line the hunk stands before; git counts an empty side from 0.
    let mut at = number(hunk.old_start)?.checked_sub(usize::from(hunk.old_lines > 0))?;
    let mut open: Option<Edit> = None;
    for line in &hunk.lines {
        let mut raw = line.text.clone();
        raw.extend_from_slice(match line.end {
            LineEnd::Lf => b"\n",
            LineEnd::CrLf => b"\r\n",
            LineEnd::Missing => b"",
        });
        if line.kind == LineKind::Context {
            edits.extend(open.take());
            at += 1;
            continue;
        }
        let edit = open.get_or_insert_with(|| Edit {
            from: at,
            removed: Vec::new(),
            added: Vec::new(),
        });
        if line.kind == LineKind::Removed {
            if number(line.old?)? != at + 1 {
                return None;
            }
            edit.removed.push(raw);
            at += 1;
        } else {
            edit.added.push(raw);
        }
    }
    edits.extend(open);
    Some(())
}
