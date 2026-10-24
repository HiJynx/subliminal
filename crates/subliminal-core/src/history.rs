//! Undo/redo history built from transactions of text changes.

use std::time::{Duration, Instant};

use crate::selection::Selections;

/// A single replacement, recorded at the position it had when applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Plain typing; consecutive typing transactions merge into one undo step.
    Typing,
    Other,
}

#[derive(Clone, Debug)]
pub struct Transaction {
    /// Changes in application order.
    pub changes: Vec<Change>,
    pub before: Selections,
    pub after: Selections,
    kind: EditKind,
    time: Instant,
    id: u64,
}

const TYPING_MERGE_WINDOW: Duration = Duration::from_millis(1500);

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    next_id: u64,
    saved_id: u64,
    group_depth: usize,
    group_start: usize,
}

impl History {
    /// Id of the state the document is currently in (0 = pristine).
    pub fn state_id(&self) -> u64 {
        self.undo.last().map_or(0, |t| t.id)
    }

    pub fn mark_saved(&mut self) {
        self.saved_id = self.state_id();
    }

    /// Forces the document to read as modified until the next save.
    pub fn mark_unsaved(&mut self) {
        self.saved_id = u64::MAX;
    }

    pub fn is_dirty(&self) -> bool {
        self.state_id() != self.saved_id
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn record(&mut self, changes: Vec<Change>, before: Selections, after: Selections, kind: EditKind) {
        if changes.is_empty() {
            return;
        }
        self.redo.clear();
        self.next_id += 1;
        let now = Instant::now();

        if let Some(last) = self.undo.last_mut() {
            let mergeable = self.group_depth == 0
                && kind == EditKind::Typing
                && last.kind == EditKind::Typing
                && last.id != self.saved_id
                && now.duration_since(last.time) < TYPING_MERGE_WINDOW
                && last.after == before
                && !ends_word(&last.changes, &changes);
            if mergeable {
                last.changes.extend(changes);
                last.after = after;
                last.time = now;
                last.id = self.next_id;
                return;
            }
        }

        self.undo.push(Transaction { changes, before, after, kind, time: now, id: self.next_id });
    }

    /// Starts grouping every following transaction into one undo step.
    pub fn begin_group(&mut self) {
        if self.group_depth == 0 {
            self.group_start = self.undo.len();
        }
        self.group_depth += 1;
    }

    pub fn end_group(&mut self) {
        if self.group_depth == 0 {
            return;
        }
        self.group_depth -= 1;
        if self.group_depth > 0 || self.undo.len() <= self.group_start + 1 {
            return;
        }
        let mut grouped = self.undo.split_off(self.group_start);
        let mut first = grouped.remove(0);
        for t in grouped {
            first.changes.extend(t.changes);
            first.after = t.after;
            first.id = t.id;
        }
        first.kind = EditKind::Other;
        self.undo.push(first);
    }

    pub fn pop_undo(&mut self) -> Option<Transaction> {
        let t = self.undo.pop()?;
        self.redo.push(t.clone());
        Some(t)
    }

    pub fn pop_redo(&mut self) -> Option<Transaction> {
        let t = self.redo.pop()?;
        self.undo.push(t.clone());
        Some(t)
    }
}

/// Typing a space or newline after a word starts a new undo step, like Sublime.
fn ends_word(prev: &[Change], next: &[Change]) -> bool {
    let prev_ws = prev.last().and_then(|c| c.inserted.chars().last()).is_some_and(char::is_whitespace);
    let next_ws = next.first().and_then(|c| c.inserted.chars().next()).is_some_and(char::is_whitespace);
    !prev_ws && next_ws
}
