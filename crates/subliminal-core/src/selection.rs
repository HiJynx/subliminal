//! Selections and multi-cursor sets.
//!
//! All positions are char indices into the document rope.

use std::ops::Range;

/// A single selection. When `anchor == head` it is a plain cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    /// Visual column remembered across vertical movement.
    pub goal: Option<usize>,
}

impl Selection {
    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, goal: None }
    }

    pub fn cursor(pos: usize) -> Self {
        Self::new(pos, pos)
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    pub fn contains(&self, pos: usize) -> bool {
        pos >= self.start() && pos <= self.end()
    }

    /// Moves the head, keeping the anchor when `extend` is set.
    pub fn moved_to(&self, pos: usize, extend: bool) -> Self {
        if extend {
            Self::new(self.anchor, pos)
        } else {
            Self::cursor(pos)
        }
    }

    pub fn with_goal(mut self, goal: Option<usize>) -> Self {
        self.goal = goal;
        self
    }

    /// Clamps both ends to `max`.
    pub fn clamped(&self, max: usize) -> Self {
        Self { anchor: self.anchor.min(max), head: self.head.min(max), goal: self.goal }
    }
}

/// A non-empty, sorted, non-overlapping set of selections with one primary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    list: Vec<Selection>,
    primary: usize,
}

impl Default for Selections {
    fn default() -> Self {
        Self::single(Selection::cursor(0))
    }
}

impl Selections {
    pub fn single(sel: Selection) -> Self {
        Self { list: vec![sel], primary: 0 }
    }

    /// Builds a set from `list`; `primary` indexes into `list` before sorting.
    pub fn from_vec(list: Vec<Selection>, primary: usize) -> Self {
        if list.is_empty() {
            return Self::default();
        }
        let primary = primary.min(list.len() - 1);
        let mut s = Self { list, primary };
        s.normalize();
        s
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Selection> {
        self.list.iter()
    }

    pub fn as_slice(&self) -> &[Selection] {
        &self.list
    }

    pub fn primary(&self) -> Selection {
        self.list[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// Adds a selection and makes it primary.
    pub fn push(&mut self, sel: Selection) {
        self.list.push(sel);
        self.primary = self.list.len() - 1;
        self.normalize();
    }

    /// Removes the primary selection (unless it is the only one); the last remaining
    /// selection becomes primary.
    pub fn remove_primary(&mut self) -> Option<Selection> {
        if self.list.len() < 2 {
            return None;
        }
        let removed = self.list.remove(self.primary);
        self.primary = self.list.len() - 1;
        Some(removed)
    }

    /// Keeps only the primary selection.
    pub fn collapse_to_primary(&mut self) {
        let p = self.primary();
        self.list = vec![p];
        self.primary = 0;
    }

    /// Applies `f` to every selection and re-normalizes.
    pub fn map(&self, mut f: impl FnMut(&Selection) -> Selection) -> Self {
        Self::from_vec(self.list.iter().map(&mut f).collect(), self.primary)
    }

    pub fn clamped(&self, max: usize) -> Self {
        self.map(|s| s.clamped(max))
    }

    fn normalize(&mut self) {
        let primary_sel = self.list[self.primary];
        let mut tagged: Vec<(Selection, bool)> =
            self.list.iter().enumerate().map(|(i, s)| (*s, i == self.primary)).collect();
        tagged.sort_by_key(|(s, _)| (s.start(), s.end()));

        let mut out: Vec<(Selection, bool)> = Vec::with_capacity(tagged.len());
        for (sel, is_primary) in tagged {
            if let Some((last, last_primary)) = out.last_mut() {
                let overlaps =
                    sel.start() < last.end() || (sel.start() == last.end() && (sel.is_empty() || last.is_empty()));
                if overlaps {
                    let start = last.start().min(sel.start());
                    let end = last.end().max(sel.end());
                    *last = if last.is_reversed() { Selection::new(end, start) } else { Selection::new(start, end) };
                    *last_primary |= is_primary;
                    continue;
                }
            }
            out.push((sel, is_primary));
        }

        self.primary = out
            .iter()
            .position(|(_, p)| *p)
            .or_else(|| out.iter().position(|(s, _)| s.contains(primary_sel.head)))
            .unwrap_or(0);
        self.list = out.into_iter().map(|(s, _)| s).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_overlapping_and_duplicate_cursors() {
        let s = Selections::from_vec(
            vec![Selection::cursor(5), Selection::new(0, 3), Selection::cursor(5), Selection::new(2, 4)],
            0,
        );
        assert_eq!(s.as_slice(), &[Selection::new(0, 4), Selection::cursor(5)]);
        assert_eq!(s.primary(), Selection::cursor(5));
    }

    #[test]
    fn touching_non_empty_selections_stay_separate() {
        let s = Selections::from_vec(vec![Selection::new(0, 2), Selection::new(2, 4)], 1);
        assert_eq!(s.len(), 2);
        assert_eq!(s.primary_index(), 1);
    }

    #[test]
    fn primary_survives_merge() {
        let s = Selections::from_vec(vec![Selection::new(0, 3), Selection::new(1, 5)], 1);
        assert_eq!(s.len(), 1);
        assert_eq!(s.primary(), Selection::new(0, 5));
    }
}
