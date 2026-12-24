//! git's indent heuristic: score each place a changed run could end.

const MAX_INDENT: i32 = 200;
const MAX_BLANKS: i32 = 20;
const MAX_SLIDING: usize = 100;

/// Columns of leading blank space, or `None` for a blank line.
fn indent(line: &[u8]) -> Option<i32> {
    let mut width = 0;
    for byte in line {
        match byte {
            b' ' => width += 1,
            b'\t' => width += 8 - width % 8,
            b'\n' | b'\r' | 11 | 12 => {}
            _ => return Some(width),
        }
        if width >= MAX_INDENT {
            return Some(MAX_INDENT);
        }
    }
    None
}

/// Blank lines next to a split and the first indent beyond them.
fn around<'a>(lines: impl Iterator<Item = &'a &'a [u8]>) -> (i32, Option<i32>) {
    let mut blanks = 0;
    for line in lines {
        if let Some(width) = indent(line) {
            return (blanks, Some(width));
        }
        blanks += 1;
        if blanks == MAX_BLANKS {
            return (blanks, Some(0));
        }
    }
    (blanks, None)
}

#[derive(Default)]
struct Score {
    indent: i32,
    penalty: i32,
}

impl Score {
    fn add(&mut self, lines: &[&[u8]], split: usize) {
        let here = lines.get(split).and_then(|line| indent(line));
        let (before_blank, before) = around(lines[..split].iter().rev());
        let (after_blank, after) = around(lines.iter().skip(split + 1));
        if before.is_none() && before_blank == 0 {
            self.penalty += 1;
        }
        if split >= lines.len() {
            self.penalty += 21;
        }
        let trailing = if here.is_none() { 1 + after_blank } else { 0 };
        let blanks = before_blank + trailing;
        self.penalty += -30 * blanks + 6 * trailing;
        let width = here.or(after);
        self.indent += width.unwrap_or(-1);
        let (Some(width), Some(before)) = (width, before) else {
            return;
        };
        let blank = blanks != 0;
        self.penalty += if width > before {
            if blank { 10 } else { -4 }
        } else if width == before {
            0
        } else if after.is_some_and(|after| after > width) {
            if blank { 17 } else { 24 }
        } else if blank {
            17
        } else {
            23
        };
    }

    fn no_worse_than(&self, other: &Self) -> bool {
        let order = i32::from(self.indent > other.indent) - i32::from(self.indent < other.indent);
        60 * order + (self.penalty - other.penalty) <= 0
    }
}

/// The best end for a run of `size` lines that may end in `earliest..=latest`.
pub(super) fn best_split(lines: &[&[u8]], earliest: usize, latest: usize, size: usize) -> usize {
    let from = earliest
        .max(latest.saturating_sub(size + 1))
        .max(latest.saturating_sub(MAX_SLIDING));
    let mut best: Option<(usize, Score)> = None;
    for end in from..=latest {
        let mut score = Score::default();
        score.add(lines, end);
        score.add(lines, end.saturating_sub(size));
        if best
            .as_ref()
            .is_none_or(|(_, held)| score.no_worse_than(held))
        {
            best = Some((end, score));
        }
    }
    best.map_or(latest, |(end, _)| end)
}
