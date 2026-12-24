//! Move each run of changed lines where git would show it (xdiff's
//! `xdl_change_compact` with the indent heuristic).

use super::indent::best_split;

/// Lines of one side with their changed marks; `ids` equal means equal text.
pub(super) struct Side<'a> {
    pub ids: &'a [u32],
    pub text: &'a [&'a [u8]],
    pub changed: &'a mut [bool],
}

/// A run of changed lines, possibly empty.
#[derive(Clone, Copy)]
struct Group {
    start: usize,
    end: usize,
}

impl Side<'_> {
    fn is_changed(&self, i: usize) -> bool {
        self.changed.get(i).copied().unwrap_or(false)
    }

    fn first(&self) -> Group {
        let mut end = 0;
        while self.is_changed(end) {
            end += 1;
        }
        Group { start: 0, end }
    }

    fn next(&self, group: &mut Group) -> bool {
        if group.end >= self.ids.len() {
            return false;
        }
        group.start = group.end + 1;
        group.end = group.start;
        while self.is_changed(group.end) {
            group.end += 1;
        }
        true
    }

    fn previous(&self, group: &mut Group) -> bool {
        if group.start == 0 {
            return false;
        }
        group.end = group.start - 1;
        group.start = group.end;
        while group.start > 0 && self.is_changed(group.start - 1) {
            group.start -= 1;
        }
        true
    }

    fn slide_down(&mut self, group: &mut Group) -> bool {
        if group.end >= self.ids.len() || self.ids[group.start] != self.ids[group.end] {
            return false;
        }
        self.changed[group.start] = false;
        self.changed[group.end] = true;
        group.start += 1;
        group.end += 1;
        while self.is_changed(group.end) {
            group.end += 1;
        }
        true
    }

    fn slide_up(&mut self, group: &mut Group) -> bool {
        if group.start == 0 || self.ids[group.start - 1] != self.ids[group.end - 1] {
            return false;
        }
        group.start -= 1;
        group.end -= 1;
        self.changed[group.start] = true;
        self.changed[group.end] = false;
        while group.start > 0 && self.is_changed(group.start - 1) {
            group.start -= 1;
        }
        true
    }
}

pub(super) fn compact(side: &mut Side<'_>, other: &Side<'_>) {
    let mut group = side.first();
    let mut facing = other.first();
    loop {
        if group.end != group.start {
            settle(side, other, &mut group, &mut facing);
        }
        if !side.next(&mut group) || !other.next(&mut facing) {
            break;
        }
    }
}

/// Merge the group with neighbours it can reach, then place it: beside the
/// other side's change if there is one, else by indentation.
fn settle(side: &mut Side<'_>, other: &Side<'_>, group: &mut Group, facing: &mut Group) {
    let (mut length, mut earliest, mut beside);
    loop {
        length = group.end - group.start;
        beside = None;
        while side.slide_up(group) {
            other.previous(facing);
        }
        earliest = group.end;
        if facing.end > facing.start {
            beside = Some(group.end);
        }
        while side.slide_down(group) {
            other.next(facing);
            if facing.end > facing.start {
                beside = Some(group.end);
            }
        }
        if length == group.end - group.start {
            break;
        }
    }
    if group.end == earliest {
        return;
    }
    let target = if beside.is_some() {
        None
    } else {
        Some(best_split(side.text, earliest, group.end, length))
    };
    loop {
        let done = match target {
            Some(end) => group.end <= end,
            None => facing.end != facing.start,
        };
        if done || !side.slide_up(group) {
            break;
        }
        other.previous(facing);
    }
}
