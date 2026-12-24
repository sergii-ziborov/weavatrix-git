//! Line diff of two byte strings.

mod hunks;
mod indent;
mod myers;
mod slide;

use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct LineDiffOptions {
    /// Unchanged lines around each change.
    pub context: u32,
    /// Either side larger than this is `TooLarge`.
    pub max_bytes: usize,
    pub max_lines: usize,
    /// Treat CR LF and LF endings as equal.
    pub ignore_cr_at_eol: bool,
}

impl Default for LineDiffOptions {
    fn default() -> Self {
        Self {
            context: 3,
            max_bytes: 2 * 1024 * 1024,
            max_lines: 50_000,
            ignore_cr_at_eol: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnd {
    Lf,
    CrLf,
    /// The last line of a file that does not end with a newline.
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Line number on the old side, from 1.
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: Vec<u8>,
    pub end: LineEnd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

pub(crate) struct LineDiff {
    pub hunks: Vec<Hunk>,
    pub added: u32,
    pub removed: u32,
    pub coarse: bool,
}

/// Lines with their endings.
pub(crate) fn lines(data: &[u8]) -> Vec<&[u8]> {
    data.split_inclusive(|byte| *byte == b'\n').collect()
}

pub(crate) fn compare(old: &[&[u8]], new: &[&[u8]], options: &LineDiffOptions) -> LineDiff {
    let mut known: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut number = |line: &&[u8]| {
        let key = match line.strip_suffix(b"\r\n") {
            Some(text) if options.ignore_cr_at_eol => [text, b"\n"].concat(),
            _ => line.to_vec(),
        };
        let next = u32::try_from(known.len()).unwrap_or(u32::MAX);
        *known.entry(key).or_insert(next)
    };
    let a: Vec<u32> = old.iter().map(&mut number).collect();
    let b: Vec<u32> = new.iter().map(&mut number).collect();
    let mut removed = vec![false; a.len()];
    let mut added = vec![false; b.len()];
    let coarse = myers::mark(&a, &b, &mut removed, &mut added);
    let mut left = slide::Side {
        ids: &a,
        text: old,
        changed: &mut removed,
    };
    let mut right = slide::Side {
        ids: &b,
        text: new,
        changed: &mut added,
    };
    slide::compact(&mut left, &right);
    slide::compact(&mut right, &left);
    let count = |flags: &[bool]| {
        u32::try_from(flags.iter().filter(|changed| **changed).count()).unwrap_or(u32::MAX)
    };
    LineDiff {
        hunks: hunks::build(old, new, &removed, &added, options.context as usize),
        added: count(&added),
        removed: count(&removed),
        coarse,
    }
}

#[cfg(test)]
mod tests {
    use super::{LineDiffOptions, LineKind, compare, lines};

    /// Applying the hunks to the old lines must give the new ones.
    fn apply(old: &[&[u8]], new: &[u8], options: &LineDiffOptions) {
        let new_lines = lines(new);
        let diff = compare(old, &new_lines, options);
        let mut out = Vec::new();
        let mut at = 0;
        for hunk in &diff.hunks {
            let start = (hunk.old_start as usize) - usize::from(hunk.old_lines > 0);
            out.extend(old[at..start].concat());
            at = start + hunk.old_lines as usize;
            for line in &hunk.lines {
                if line.kind == LineKind::Removed {
                    continue;
                }
                out.extend(&line.text);
                out.extend(match line.end {
                    super::LineEnd::Lf => &b"\n"[..],
                    super::LineEnd::CrLf => b"\r\n",
                    super::LineEnd::Missing => b"",
                });
            }
        }
        out.extend(old[at..].concat());
        assert_eq!(out, new);
    }

    #[test]
    fn hunks_rebuild_the_new_side() {
        let mut seed = 7_u64;
        let mut next = move |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        let words = ["a\n", "  b\n", "\n", "c\r\n", "}\n", "    d\n"];
        for round in 0..600 {
            let mut text = |length: u64| -> Vec<u8> {
                let mut out: Vec<u8> = (0..length)
                    .flat_map(|_| words[usize::try_from(next(6)).unwrap()].bytes())
                    .collect();
                if next(4) == 0 {
                    out.pop();
                }
                out
            };
            let old = text(round % 40);
            let new = text((round * 7) % 40);
            let options = LineDiffOptions {
                context: u32::try_from(round % 4).unwrap(),
                ..LineDiffOptions::default()
            };
            apply(&lines(&old), &new, &options);
        }
    }
}
