//! The diff of one path between HEAD, the index and the work file.

mod sides;

use crate::{
    GitError, Hunk, Index, LineDiffOptions, ObjectId, Repository, Result, Undecided,
    attributes::Value,
    error::invalid,
    line_diff,
    work_rules::{self, WorkRules},
};
use sides::{Side, entry_at};

/// One side of a diff, as git would store it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffFile {
    pub mode: u32,
    pub id: ObjectId,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffBody {
    /// Same content; the modes may differ.
    Same,
    Binary,
    TooLarge,
    Undecided(Undecided),
    /// `coarse`: a cost limit gave a longer, still right, script.
    Lines {
        hunks: Vec<Hunk>,
        coarse: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    pub path: Vec<u8>,
    pub old: Option<DiffFile>,
    pub new: Option<DiffFile>,
    pub added: u32,
    pub removed: u32,
    pub body: DiffBody,
}

impl Repository {
    pub fn diff_blobs(
        &self,
        old: Option<ObjectId>,
        new: Option<ObjectId>,
        options: &LineDiffOptions,
    ) -> Result<FileDiff> {
        let side = |id: Option<ObjectId>| match id {
            Some(id) => self.stored_side(0o100_644, id, options),
            None => Ok(Side::Absent),
        };
        Ok(diff(Vec::new(), side(old)?, side(new)?, None, options))
    }

    /// HEAD to index: what a commit would record for `path`.
    pub fn diff_staged(&self, path: &[u8], options: &LineDiffOptions) -> Result<FileDiff> {
        check(path)?;
        let index = self.index_or_empty()?;
        let old = self.head_side(path, options)?;
        // An unmerged path has no stage 0; "ours" stands for it.
        let new = match entry_at(&index, path, 0).or_else(|| entry_at(&index, path, 2)) {
            Some((mode, id)) => self.stored_side(mode, id, options)?,
            None => Side::Absent,
        };
        self.finish(path, &index, old, new, options)
    }

    /// Index to work file: what `git add` would change.
    pub fn diff_unstaged(&self, path: &[u8], options: &LineDiffOptions) -> Result<FileDiff> {
        check(path)?;
        let index = self.index_or_empty()?;
        let held = entry_at(&index, path, 0).or_else(|| entry_at(&index, path, 2));
        let old = match held {
            Some((mode, id)) => self.stored_side(mode, id, options)?,
            None => Side::Absent,
        };
        let new = self.work_side(path, &index, options)?;
        self.finish(path, &index, old, new, options)
    }

    /// HEAD to work file: all that is not committed.
    pub fn diff_work(&self, path: &[u8], options: &LineDiffOptions) -> Result<FileDiff> {
        check(path)?;
        let index = self.index_or_empty()?;
        let old = self.head_side(path, options)?;
        let new = self.work_side(path, &index, options)?;
        self.finish(path, &index, old, new, options)
    }

    fn finish(
        &self,
        path: &[u8],
        index: &Index,
        old: Side,
        new: Side,
        options: &LineDiffOptions,
    ) -> Result<FileDiff> {
        if matches!((&old, &new), (Side::Absent, Side::Absent)) {
            return Err(GitError::NotFound(format!(
                "path {}",
                String::from_utf8_lossy(path)
            )));
        }
        // The `diff` attribute says text or binary; unset leaves it to content.
        let mut text = None;
        if self.work_dir().is_some() {
            let copy = work_rules::index_copy(self, index);
            match WorkRules::load(self, &copy)?
                .attributes
                .of(path)
                .get("diff")
            {
                Value::Unset => text = Some(false),
                Value::Set => text = Some(true),
                _ => {}
            }
        }
        Ok(diff(path.to_vec(), old, new, text, options))
    }
}

/// A path that stays inside the work tree.
fn check(path: &[u8]) -> Result<()> {
    let outside = path.split(|byte| *byte == b'/').any(|part| {
        matches!(part, b"" | b"." | b"..")
            || part.eq_ignore_ascii_case(b".git")
            || (cfg!(windows) && (part.contains(&b'\\') || part.contains(&b':')))
    });
    if outside {
        return Err(invalid("not a path inside the work tree"));
    }
    Ok(())
}

fn diff(
    path: Vec<u8>,
    old: Side,
    new: Side,
    text: Option<bool>,
    options: &LineDiffOptions,
) -> FileDiff {
    let mut out = FileDiff {
        path,
        old: None,
        new: None,
        added: 0,
        removed: 0,
        body: DiffBody::Same,
    };
    let mut blocked = None;
    let mut take = |side: Side, slot: &mut Option<DiffFile>| match side {
        Side::Absent => Vec::new(),
        Side::Held(file, data) => {
            *slot = Some(file);
            data
        }
        Side::Unread(why) => {
            blocked = Some(why);
            Vec::new()
        }
    };
    let before = take(old, &mut out.old);
    let after = take(new, &mut out.new);
    if let Some(why) = blocked {
        out.body = why;
        return out;
    }
    if out.old.map(|file| file.id) == out.new.map(|file| file.id) {
        return out;
    }
    let nul = |data: &[u8]| data[..data.len().min(8000)].contains(&0);
    if !text.unwrap_or_else(|| !nul(&before) && !nul(&after)) {
        out.body = DiffBody::Binary;
        return out;
    }
    let before = line_diff::lines(&before);
    let after = line_diff::lines(&after);
    if before.len().max(after.len()) > options.max_lines {
        out.body = DiffBody::TooLarge;
        return out;
    }
    let result = line_diff::compare(&before, &after, options);
    out.added = result.added;
    out.removed = result.removed;
    out.body = DiffBody::Lines {
        hunks: result.hunks,
        coarse: result.coarse,
    };
    out
}
