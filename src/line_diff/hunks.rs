//! Changed marks into hunks with context.

use super::{DiffLine, Hunk, LineEnd, LineKind};

/// Old lines `old` are replaced by new lines `new`.
struct Change {
    old: std::ops::Range<usize>,
    new: std::ops::Range<usize>,
}

fn changes(removed: &[bool], added: &[bool]) -> Vec<Change> {
    let at = |flags: &[bool], i: usize| flags.get(i).copied().unwrap_or(false);
    let (mut i, mut j) = (0, 0);
    let mut found = Vec::new();
    while i < removed.len() || j < added.len() {
        if !at(removed, i) && !at(added, j) {
            i += 1;
            j += 1;
            continue;
        }
        let (from_old, from_new) = (i, j);
        while at(removed, i) {
            i += 1;
        }
        while at(added, j) {
            j += 1;
        }
        found.push(Change {
            old: from_old..i,
            new: from_new..j,
        });
    }
    found
}

fn line(kind: LineKind, raw: &[u8], old: Option<usize>, new: Option<usize>) -> DiffLine {
    let (text, end) = if let Some(text) = raw.strip_suffix(b"\r\n") {
        (text, LineEnd::CrLf)
    } else if let Some(text) = raw.strip_suffix(b"\n") {
        (text, LineEnd::Lf)
    } else {
        (raw, LineEnd::Missing)
    };
    let number = |i: usize| u32::try_from(i + 1).unwrap_or(u32::MAX);
    DiffLine {
        kind,
        old: old.map(number),
        new: new.map(number),
        text: text.to_vec(),
        end,
    }
}

pub(super) fn build(
    old: &[&[u8]],
    new: &[&[u8]],
    removed: &[bool],
    added: &[bool],
    context: usize,
) -> Vec<Hunk> {
    let changes = changes(removed, added);
    let mut hunks = Vec::new();
    let mut first = 0;
    while first < changes.len() {
        let mut last = first;
        while changes
            .get(last + 1)
            .is_some_and(|next| next.old.start - changes[last].old.end <= context.saturating_mul(2))
        {
            last += 1;
        }
        hunks.push(hunk(old, new, &changes[first..=last], context));
        first = last + 1;
    }
    hunks
}

fn hunk(old: &[&[u8]], new: &[&[u8]], changes: &[Change], context: usize) -> Hunk {
    let lead = changes[0].old.start.min(context);
    let (old_from, new_from) = (changes[0].old.start - lead, changes[0].new.start - lead);
    let (mut i, mut j) = (old_from, new_from);
    let mut lines = Vec::new();
    for change in changes {
        while i < change.old.start {
            lines.push(line(LineKind::Context, old[i], Some(i), Some(j)));
            i += 1;
            j += 1;
        }
        for i in change.old.clone() {
            lines.push(line(LineKind::Removed, old[i], Some(i), None));
        }
        for j in change.new.clone() {
            lines.push(line(LineKind::Added, new[j], None, Some(j)));
        }
        i = change.old.end;
        j = change.new.end;
    }
    let until = i.saturating_add(context).min(old.len());
    while i < until {
        lines.push(line(LineKind::Context, old[i], Some(i), Some(j)));
        i += 1;
        j += 1;
    }
    // git names the line before an empty side.
    let span = |from: usize, to: usize| {
        let count = u32::try_from(to - from).unwrap_or(u32::MAX);
        let start = u32::try_from(from).unwrap_or(u32::MAX);
        (start.saturating_add(u32::from(count > 0)), count)
    };
    let (old_start, old_lines) = span(old_from, i);
    let (new_start, new_lines) = span(new_from, j);
    Hunk {
        old_start,
        old_lines,
        new_start,
        new_lines,
        lines,
    }
}
