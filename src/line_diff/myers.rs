//! Shortest edit script in linear space (Myers 1986) over line numbers.

use std::collections::HashSet;

/// Edit distance after which a split is taken without proving it shortest.
const COST_LIMIT: usize = 4096;

/// Mark the lines of `old` and `new` that are not kept. Returns true if a
/// cost limit made the split coarser than the shortest one.
pub(super) fn mark(old: &[u32], new: &[u32], removed: &mut [bool], added: &mut [bool]) -> bool {
    // A line the other side does not have is changed whatever the path.
    let in_old: HashSet<u32> = old.iter().copied().collect();
    let in_new: HashSet<u32> = new.iter().copied().collect();
    let keep = |side: &[u32], other: &HashSet<u32>, flags: &mut [bool]| {
        let mut lines = Vec::new();
        let mut at = Vec::new();
        for (i, line) in side.iter().enumerate() {
            if other.contains(line) {
                lines.push(*line);
                at.push(i);
            } else {
                flags[i] = true;
            }
        }
        (lines, at)
    };
    let (a, a_at) = keep(old, &in_new, removed);
    let (b, b_at) = keep(new, &in_old, added);
    let mut a_changed = vec![false; a.len()];
    let mut b_changed = vec![false; b.len()];
    let coarse = split(&a, &b, &mut a_changed, &mut b_changed);
    for (i, changed) in a_changed.iter().enumerate() {
        removed[a_at[i]] = *changed;
    }
    for (i, changed) in b_changed.iter().enumerate() {
        added[b_at[i]] = *changed;
    }
    coarse
}

fn split(a: &[u32], b: &[u32], removed: &mut [bool], added: &mut [bool]) -> bool {
    let mut coarse = false;
    let mut pending = vec![(0, a.len(), 0, b.len())];
    while let Some((mut a0, mut a1, mut b0, mut b1)) = pending.pop() {
        while a0 < a1 && b0 < b1 && a[a0] == b[b0] {
            a0 += 1;
            b0 += 1;
        }
        while a0 < a1 && b0 < b1 && a[a1 - 1] == b[b1 - 1] {
            a1 -= 1;
            b1 -= 1;
        }
        if a0 == a1 || b0 == b1 {
            removed[a0..a1].fill(true);
            added[b0..b1].fill(true);
            continue;
        }
        let (x, y, limited) = middle(&a[a0..a1], &b[b0..b1]);
        coarse |= limited;
        if (x == 0 && y == 0) || (x == a1 - a0 && y == b1 - b0) {
            removed[a0..a1].fill(true);
            added[b0..b1].fill(true);
            continue;
        }
        pending.push((a0, a0 + x, b0, b0 + y));
        pending.push((a0 + x, a1, b0 + y, b1));
    }
    coarse
}

/// Furthest reach per diagonal from one end; -1 marks an unreached one.
struct Front {
    reach: Vec<isize>,
    offset: isize,
}

impl Front {
    fn new(size: isize) -> Self {
        Self {
            reach: vec![-1; usize::try_from(2 * size + 3).unwrap_or(0)],
            offset: size + 1,
        }
    }

    fn get(&self, k: isize) -> isize {
        usize::try_from(k + self.offset)
            .ok()
            .and_then(|i| self.reach.get(i).copied())
            .unwrap_or(-1)
    }

    /// One more edit onto diagonal `k` of an `n` by `m` grid, then the run of
    /// equal lines.
    #[allow(clippy::many_single_char_names)] // Myers' own letters
    fn step(
        &mut self,
        d: isize,
        k: isize,
        (n, m): (isize, isize),
        same: impl Fn(isize, isize) -> bool,
    ) -> isize {
        let mut x = if d == 0 { 0 } else { -1 };
        let below = self.get(k + 1);
        if k < d && below >= 0 && below - k <= m {
            x = below;
        }
        let left = self.get(k - 1);
        if k > -d && left >= 0 && left < n {
            x = x.max(left + 1);
        }
        if x >= 0 {
            while x < n && x - k < m && same(x, x - k) {
                x += 1;
            }
        }
        if let Ok(i) = usize::try_from(k + self.offset) {
            self.reach[i] = x;
        }
        x
    }
}

/// A point on a shortest path, with `true` if the cost limit cut the search.
#[allow(clippy::many_single_char_names)] // Myers' own letters
fn middle(a: &[u32], b: &[u32]) -> (usize, usize, bool) {
    let (n, m) = (a.len().cast_signed(), b.len().cast_signed());
    let delta = n - m;
    let limit = COST_LIMIT.cast_signed().min((n + m + 1) / 2);
    let mut forward = Front::new(limit);
    let mut backward = Front::new(limit);
    let at = |i: isize| i.cast_unsigned();
    let point = |x: isize, y: isize, cut: bool| (at(x), at(y), cut);
    let mut best = (0, 0);
    for d in 0..=limit {
        for k in (-d..=d).step_by(2) {
            let x = forward.step(d, k, (n, m), |x, y| a[at(x)] == b[at(y)]);
            if x < 0 {
                continue;
            }
            if x + x - k > best.0 + best.1 {
                best = (x, x - k);
            }
            let other = delta - k;
            if delta % 2 != 0
                && other.abs() < d
                && backward.get(other) >= 0
                && x + backward.get(other) >= n
            {
                return point(x, x - k, false);
            }
        }
        for k in (-d..=d).step_by(2) {
            let x = backward.step(d, k, (n, m), |x, y| a[at(n - 1 - x)] == b[at(m - 1 - y)]);
            if x < 0 {
                continue;
            }
            let other = delta - k;
            if delta % 2 == 0
                && other.abs() <= d
                && forward.get(other) >= 0
                && x + forward.get(other) >= n
            {
                return point(n - x, m - (x - k), false);
            }
        }
    }
    point(best.0, best.1, true)
}
