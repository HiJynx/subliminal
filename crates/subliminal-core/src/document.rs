//! The text document: a rope, its selections, undo history and file state.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ropey::Rope;

use crate::history::{Change, EditKind, History};
use crate::selection::{Selection, Selections};

/// A replacement of the char range `start..end` with `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl Edit {
    pub fn new(start: usize, end: usize, text: impl Into<String>) -> Self {
        Self { start, end, text: text.into() }
    }

    pub fn insert(pos: usize, text: impl Into<String>) -> Self {
        Self::new(pos, pos, text)
    }

    pub fn delete(start: usize, end: usize) -> Self {
        Self::new(start, end, "")
    }

    fn is_noop(&self) -> bool {
        self.start == self.end && self.text.is_empty()
    }
}

/// Maps positions from before a set of edits to after them.
pub struct Mapper {
    /// (start, end, inserted char count), sorted and non-overlapping.
    edits: Vec<(usize, usize, usize)>,
    /// Net length change caused by all edits before index `i`.
    prefix: Vec<isize>,
}

impl Mapper {
    fn new(edits: &[Edit]) -> Self {
        let mut prefix = Vec::with_capacity(edits.len() + 1);
        let mut delta = 0isize;
        let mut spans = Vec::with_capacity(edits.len());
        for e in edits {
            prefix.push(delta);
            let ins = e.text.chars().count();
            delta += ins as isize - (e.end - e.start) as isize;
            spans.push((e.start, e.end, ins));
        }
        prefix.push(delta);
        Self { edits: spans, prefix }
    }

    fn shifted(p: usize, delta: isize) -> usize {
        (p as isize + delta).max(0) as usize
    }

    /// Maps a position; positions at an insertion point move past the inserted text.
    pub fn map(&self, p: usize) -> usize {
        let k = self.edits.partition_point(|e| e.1 <= p);
        if let Some(&(start, _, ins)) = self.edits.get(k) {
            if p > start {
                return Self::shifted(start, self.prefix[k]) + ins;
            }
        }
        Self::shifted(p, self.prefix[k])
    }

    /// Like [`map`](Self::map) but positions at an insertion point stay before it.
    pub fn map_before(&self, p: usize) -> usize {
        let k = self.edits.partition_point(|e| e.0 < p);
        if k > 0 {
            let (start, end, ins) = self.edits[k - 1];
            if end > p {
                return Self::shifted(start, self.prefix[k - 1]) + ins;
            }
        }
        Self::shifted(p, self.prefix[k])
    }

    /// Where edit `i` starts once all edits are applied.
    pub fn new_start(&self, i: usize) -> usize {
        Self::shifted(self.edits[i].0, self.prefix[i])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn as_str(&self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            LineEnding::Lf => "Unix",
            LineEnding::CrLf => "Windows",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharClass {
    Word,
    Punct,
    Space,
    Newline,
}

pub fn char_class(c: char) -> CharClass {
    if c == '\n' {
        CharClass::Newline
    } else if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

pub fn is_word_char(c: char) -> bool {
    char_class(c) == CharClass::Word
}

pub struct Document {
    rope: Rope,
    pub sels: Selections,
    history: History,
    path: Option<PathBuf>,
    pub line_ending: LineEnding,
    has_bom: bool,
    /// True when the file was not valid UTF-8 and was decoded lossily.
    pub lossy: bool,
    revision: u64,
    changed_line: Option<usize>,
    /// Name of the syntax highlighting definition in use.
    pub syntax: Option<String>,
    pub tab_size: usize,
    pub translate_tabs: bool,
    pub auto_indent: bool,
    pub auto_pair: bool,
    /// Lines visible in the viewport; used for page movement.
    pub viewport_lines: usize,
    find_under_whole_word: bool,
    text_cache: RefCell<Option<(u64, Rc<String>)>>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self::from_text("")
    }

    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            sels: Selections::default(),
            history: History::default(),
            path: None,
            line_ending: native_line_ending(),
            has_bom: false,
            lossy: false,
            revision: 0,
            changed_line: Some(0),
            syntax: None,
            tab_size: 4,
            translate_tabs: true,
            auto_indent: true,
            auto_pair: true,
            viewport_lines: 30,
            find_under_whole_word: false,
            text_cache: RefCell::new(None),
        }
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let (bytes, has_bom) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
            Some(rest) => (rest.to_vec(), true),
            None => (bytes, false),
        };
        let (text, lossy) = match String::from_utf8(bytes) {
            Ok(s) => (s, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        let line_ending = if text.contains("\r\n") { LineEnding::CrLf } else { LineEnding::Lf };
        let text = if line_ending == LineEnding::CrLf { text.replace("\r\n", "\n") } else { text };
        let mut doc = Self::from_text(&text);
        doc.line_ending = line_ending;
        doc.has_bom = has_bom;
        doc.lossy = lossy;
        doc.path = Some(path.to_path_buf());
        Ok(doc)
    }

    /// Writes the document to its path, or to `path` when given (becoming "save as").
    pub fn save(&mut self, path: Option<&Path>) -> io::Result<()> {
        if let Some(p) = path {
            self.path = Some(p.to_path_buf());
        }
        let Some(path) = self.path.clone() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "document has no path"));
        };
        let mut out = String::with_capacity(self.rope.len_bytes() + 3);
        if self.has_bom {
            out.push('\u{FEFF}');
        }
        for chunk in self.rope.chunks() {
            match self.line_ending {
                LineEnding::Lf => out.push_str(chunk),
                LineEnding::CrLf => out.push_str(&chunk.replace('\n', "\r\n")),
            }
        }
        fs::write(&path, out)?;
        self.history.mark_saved();
        self.lossy = false;
        Ok(())
    }

    /// Replaces the contents with the file on disk as one undoable step.
    pub fn reload(&mut self) -> io::Result<()> {
        let Some(path) = self.path.clone() else { return Ok(()) };
        let fresh = Self::open(&path)?;
        let text = fresh.rope.to_string();
        let head = self.sels.primary().head;
        let len = self.len();
        self.apply(vec![Edit::new(0, len, text)], EditKind::Other, |m| {
            Selections::single(Selection::cursor(m.map_before(0)))
        });
        let head = head.min(self.len());
        self.sels = Selections::single(Selection::cursor(head));
        self.line_ending = fresh.line_ending;
        self.has_bom = fresh.has_bom;
        self.history.mark_saved();
        Ok(())
    }

    // ---- accessors -------------------------------------------------------

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
    }

    pub fn file_name(&self) -> Option<String> {
        self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    pub fn mark_unsaved(&mut self) {
        self.history.mark_unsaved();
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn char_at(&self, pos: usize) -> Option<char> {
        (pos < self.len()).then(|| self.rope.char(pos))
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        let end = end.min(self.len());
        let start = start.min(end);
        self.rope.slice(start..end).to_string()
    }

    /// The whole text, cached per revision for searching.
    pub fn text(&self) -> Rc<String> {
        let mut cache = self.text_cache.borrow_mut();
        if let Some((rev, text)) = cache.as_ref() {
            if *rev == self.revision {
                return text.clone();
            }
        }
        let text = Rc::new(self.rope.to_string());
        *cache = Some((self.revision, text.clone()));
        text
    }

    pub fn byte_to_char(&self, byte: usize) -> usize {
        self.rope.byte_to_char(byte.min(self.rope.len_bytes()))
    }

    pub fn char_to_byte(&self, pos: usize) -> usize {
        self.rope.char_to_byte(pos.min(self.len()))
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn line_of(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.len()))
    }

    pub fn line_start(&self, line: usize) -> usize {
        if line >= self.line_count() {
            self.len()
        } else {
            self.rope.line_to_char(line)
        }
    }

    /// Position just before the line's newline.
    pub fn line_end(&self, line: usize) -> usize {
        if line + 1 >= self.line_count() {
            self.len()
        } else {
            self.rope.line_to_char(line + 1) - 1
        }
    }

    /// Line text without its trailing newline.
    pub fn line_text(&self, line: usize) -> String {
        self.slice(self.line_start(line), self.line_end(line))
    }

    pub fn line_len(&self, line: usize) -> usize {
        self.line_end(line) - self.line_start(line)
    }

    /// (line, char column) for a position.
    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let line = self.line_of(pos);
        (line, pos.min(self.len()) - self.line_start(line))
    }

    pub fn pos_at(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        (self.line_start(line) + col).min(self.line_end(line))
    }

    /// Visual column of `pos`, expanding tabs.
    pub fn visual_col(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let start = self.line_start(line);
        let mut col = 0;
        for c in self.rope.slice(start..pos.min(self.len())).chars() {
            col = self.advance_col(col, c);
        }
        col
    }

    pub fn advance_col(&self, col: usize, c: char) -> usize {
        if c == '\t' {
            col + self.tab_size - col % self.tab_size.max(1)
        } else {
            col + 1
        }
    }

    /// The position on `line` whose visual column is closest to `vcol` without passing it.
    pub fn pos_at_visual(&self, line: usize, vcol: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        let start = self.line_start(line);
        let end = self.line_end(line);
        let mut col = 0;
        let mut pos = start;
        for c in self.rope.slice(start..end).chars() {
            let next = self.advance_col(col, c);
            if next > vcol {
                // Snap to whichever side of the char is nearer.
                if vcol - col > (next - col) / 2 {
                    pos += 1;
                }
                return pos;
            }
            col = next;
            pos += 1;
        }
        end
    }

    pub fn indent_unit(&self) -> String {
        if self.translate_tabs {
            " ".repeat(self.tab_size)
        } else {
            "\t".to_string()
        }
    }

    /// Leading whitespace of a line.
    pub fn line_indent(&self, line: usize) -> String {
        self.line_text(line).chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    /// The word around `pos`, or an empty range when there is none.
    pub fn word_range(&self, pos: usize) -> (usize, usize) {
        let len = self.len();
        let pos = pos.min(len);
        let at_word = self.char_at(pos).is_some_and(is_word_char);
        let before_word = pos > 0 && self.char_at(pos - 1).is_some_and(is_word_char);
        if !at_word && !before_word {
            return (pos, pos);
        }
        let mut start = pos;
        while start > 0 && is_word_char(self.rope.char(start - 1)) {
            start -= 1;
        }
        let mut end = pos;
        while end < len && is_word_char(self.rope.char(end)) {
            end += 1;
        }
        (start, end)
    }

    pub fn next_word_boundary(&self, pos: usize) -> usize {
        let len = self.len();
        let mut p = pos;
        while p < len && char_class(self.rope.char(p)) == CharClass::Space {
            p += 1;
        }
        if p >= len {
            return len;
        }
        let class = char_class(self.rope.char(p));
        if class == CharClass::Newline {
            return if p == pos { p + 1 } else { p };
        }
        while p < len && char_class(self.rope.char(p)) == class {
            p += 1;
        }
        p
    }

    pub fn prev_word_boundary(&self, pos: usize) -> usize {
        let mut p = pos.min(self.len());
        while p > 0 && char_class(self.rope.char(p - 1)) == CharClass::Space {
            p -= 1;
        }
        if p == 0 {
            return 0;
        }
        let class = char_class(self.rope.char(p - 1));
        if class == CharClass::Newline {
            return if p == pos { p - 1 } else { p };
        }
        while p > 0 && char_class(self.rope.char(p - 1)) == class {
            p -= 1;
        }
        p
    }

    /// Returns and clears the lowest line changed since the last call.
    pub fn take_changed_line(&mut self) -> Option<usize> {
        self.changed_line.take()
    }

    fn note_changed(&mut self, line: usize) {
        self.changed_line = Some(self.changed_line.map_or(line, |l| l.min(line)));
    }

    // ---- editing primitives ---------------------------------------------

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Groups all edits until [`end_group`](Self::end_group) into one undo step.
    pub fn begin_group(&mut self) {
        self.history.begin_group();
    }

    pub fn end_group(&mut self) {
        self.history.end_group();
    }

    /// Applies arbitrary edits as one transaction. `sels` computes the new selections.
    pub fn apply(&mut self, edits: Vec<Edit>, kind: EditKind, sels: impl FnOnce(&Mapper) -> Selections) {
        let edits = normalize_edits(edits, self.len());
        let mapper = Mapper::new(&edits);
        let after = sels(&mapper);
        self.commit(&edits, kind, after);
    }

    /// Applies edits and maps the existing selections through them.
    pub fn apply_mapped(&mut self, edits: Vec<Edit>, kind: EditKind) {
        let sels = self.sels.clone();
        self.apply(edits, kind, |m| sels.map(|s| Selection::new(m.map_before(s.anchor), m.map_before(s.head))));
    }

    /// Runs `f` for every selection, producing one edit per selection plus the new
    /// selection as (anchor, head) offsets from where the edit's text starts.
    fn edit_each(&mut self, kind: EditKind, mut f: impl FnMut(&Self, &Selection) -> (Edit, usize, usize)) {
        let sels = self.sels.clone();
        let items: Vec<(Edit, usize, usize)> = sels.iter().map(|s| f(self, s)).collect();
        let edits: Vec<Edit> = items.iter().map(|(e, ..)| e.clone()).collect();
        let well_formed = edits.windows(2).all(|w| w[0].end <= w[1].start)
            && edits.iter().all(|e| e.start <= e.end && e.end <= self.len());
        if well_formed {
            let mapper = Mapper::new(&edits);
            let new = items
                .iter()
                .enumerate()
                .map(|(i, (_, a, h))| {
                    let base = mapper.new_start(i);
                    Selection::new(base + a, base + h)
                })
                .collect();
            self.commit(&edits, kind, Selections::from_vec(new, sels.primary_index()));
        } else {
            self.apply(edits, kind, |m| sels.map(|s| Selection::cursor(m.map(s.head))));
        }
    }

    fn commit(&mut self, edits: &[Edit], kind: EditKind, after: Selections) {
        let before = self.sels.clone();
        let mut changes = Vec::new();
        for e in edits.iter().rev().filter(|e| !e.is_noop()) {
            let line = self.line_of(e.start);
            let removed = self.slice(e.start, e.end);
            if e.start < e.end {
                self.rope.remove(e.start..e.end);
            }
            if !e.text.is_empty() {
                self.rope.insert(e.start, &e.text);
            }
            self.note_changed(line);
            changes.push(Change { start: e.start, removed, inserted: e.text.clone() });
        }
        if !changes.is_empty() {
            self.revision += 1;
        }
        self.sels = after.clamped(self.len());
        self.history.record(changes, before, self.sels.clone(), kind);
        if kind != EditKind::Typing {
            self.find_under_whole_word = false;
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(t) = self.history.pop_undo() else { return false };
        for c in t.changes.iter().rev() {
            let line = self.line_of(c.start);
            let ins = c.inserted.chars().count();
            self.rope.remove(c.start..c.start + ins);
            self.rope.insert(c.start, &c.removed);
            self.note_changed(line);
        }
        self.revision += 1;
        self.sels = t.before.clamped(self.len());
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(t) = self.history.pop_redo() else { return false };
        for c in &t.changes {
            let line = self.line_of(c.start);
            let rem = c.removed.chars().count();
            self.rope.remove(c.start..c.start + rem);
            self.rope.insert(c.start, &c.inserted);
            self.note_changed(line);
        }
        self.revision += 1;
        self.sels = t.after.clamped(self.len());
        true
    }

    pub fn set_selections(&mut self, sels: Selections) {
        self.sels = sels.clamped(self.len());
    }

    // ---- text input -----------------------------------------------------

    /// Types `text` at every selection, with bracket auto-pairing for single chars.
    pub fn insert_text(&mut self, text: &str) {
        let mut chars = text.chars();
        if let (Some(c), None, true) = (chars.next(), chars.next(), self.auto_pair) {
            if self.try_auto_pair(c) {
                return;
            }
        }
        let n = text.chars().count();
        self.edit_each(EditKind::Typing, |_, s| (Edit::new(s.start(), s.end(), text), n, n));
    }

    fn try_auto_pair(&mut self, c: char) -> bool {
        // Typing a closer just before the same closer steps over it.
        if matches!(c, ')' | ']' | '}' | '"' | '\'' | '`')
            && self.sels.iter().all(|s| s.is_empty() && self.char_at(s.head) == Some(c))
        {
            self.sels = self.sels.map(|s| Selection::cursor(s.head + 1));
            return true;
        }
        let Some(close) = closing_pair(c) else { return false };
        let is_quote = c == close;
        let pairable = self.sels.iter().all(|s| {
            if !s.is_empty() {
                return true;
            }
            let next_ok = self
                .char_at(s.head)
                .is_none_or(|n| n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';' | ':'));
            let prev = s.head.checked_sub(1).and_then(|p| self.char_at(p));
            let prev_ok = !is_quote || prev.is_none_or(|p| !is_word_char(p) && p != c);
            next_ok && prev_ok
        });
        if !pairable {
            return false;
        }
        self.edit_each(EditKind::Typing, |doc, s| {
            let inner = doc.slice(s.start(), s.end());
            let n = inner.chars().count();
            let text = format!("{c}{inner}{close}");
            let (a, h) = if s.is_reversed() { (1 + n, 1) } else { (1, 1 + n) };
            (Edit::new(s.start(), s.end(), text), a, h)
        });
        true
    }

    pub fn newline(&mut self) {
        let auto_indent = self.auto_indent;
        let unit = self.indent_unit();
        self.edit_each(EditKind::Other, |doc, s| {
            let line = doc.line_of(s.start());
            let col = s.start() - doc.line_start(line);
            let indent: String =
                if auto_indent { doc.line_indent(line).chars().take(col).collect() } else { String::new() };
            let before = s.start().checked_sub(1).and_then(|p| doc.char_at(p));
            let after = doc.char_at(s.end());
            let opens = auto_indent && before.is_some_and(|b| matches!(b, '{' | '[' | '('));
            let mut text = format!("\n{indent}");
            if opens {
                text.push_str(&unit);
            }
            let cursor = text.chars().count();
            if opens && after.is_some() && after == before.and_then(closing_pair) {
                text.push('\n');
                text.push_str(&indent);
            }
            (Edit::new(s.start(), s.end(), text), cursor, cursor)
        });
    }

    pub fn insert_line_after(&mut self) {
        self.edit_each(EditKind::Other, |doc, s| {
            let line = doc.line_of(s.end());
            let text = format!("\n{}", doc.line_indent(line));
            let n = text.chars().count();
            (Edit::insert(doc.line_end(line), text), n, n)
        });
    }

    pub fn insert_line_before(&mut self) {
        self.edit_each(EditKind::Other, |doc, s| {
            let line = doc.line_of(s.start());
            let indent = doc.line_indent(line);
            let n = indent.chars().count();
            (Edit::insert(doc.line_start(line), format!("{indent}\n")), n, n)
        });
    }

    pub fn delete_backward(&mut self) {
        let tab = self.tab_size;
        let soft_tabs = self.translate_tabs;
        let auto_pair = self.auto_pair;
        self.edit_each(EditKind::Typing, |doc, s| {
            if !s.is_empty() || s.head == 0 {
                return (Edit::delete(s.start(), s.end()), 0, 0);
            }
            let p = s.head;
            let line_start = doc.line_start(doc.line_of(p));
            let before = doc.slice(line_start, p);
            if soft_tabs && !before.is_empty() && before.chars().all(|c| c == ' ') {
                let n = before.len() % tab;
                let n = if n == 0 { tab } else { n };
                return (Edit::delete(p - n.min(before.len()), p), 0, 0);
            }
            let prev = doc.rope.char(p - 1);
            if auto_pair && closing_pair(prev).is_some() && doc.char_at(p) == closing_pair(prev) {
                return (Edit::delete(p - 1, p + 1), 0, 0);
            }
            (Edit::delete(p - 1, p), 0, 0)
        });
    }

    pub fn delete_forward(&mut self) {
        self.edit_each(EditKind::Typing, |doc, s| {
            if !s.is_empty() {
                return (Edit::delete(s.start(), s.end()), 0, 0);
            }
            (Edit::delete(s.head, (s.head + 1).min(doc.len())), 0, 0)
        });
    }

    pub fn delete_word(&mut self, forward: bool) {
        self.edit_each(EditKind::Other, |doc, s| {
            if !s.is_empty() {
                return (Edit::delete(s.start(), s.end()), 0, 0);
            }
            if forward {
                (Edit::delete(s.head, doc.next_word_boundary(s.head)), 0, 0)
            } else {
                (Edit::delete(doc.prev_word_boundary(s.head), s.head), 0, 0)
            }
        });
    }

    /// Deletes from each cursor to the start (or end) of its line.
    pub fn delete_to_line_edge(&mut self, forward: bool) {
        self.edit_each(EditKind::Other, |doc, s| {
            if !s.is_empty() {
                return (Edit::delete(s.start(), s.end()), 0, 0);
            }
            let line = doc.line_of(s.head);
            if forward {
                (Edit::delete(s.head, doc.line_end(line)), 0, 0)
            } else {
                (Edit::delete(doc.line_start(line), s.head), 0, 0)
            }
        });
    }

    // ---- indentation & lines ---------------------------------------------

    /// Line indices covered by the selections, ascending and unique.
    pub fn selected_lines(&self) -> Vec<usize> {
        let mut lines = Vec::new();
        for s in self.sels.iter() {
            let first = self.line_of(s.start());
            let mut last = self.line_of(s.end());
            if last > first && s.end() == self.line_start(last) {
                last -= 1;
            }
            for l in first..=last {
                if lines.last() != Some(&l) {
                    lines.push(l);
                }
            }
        }
        lines.dedup();
        lines
    }

    /// Selections merged into contiguous line blocks (first, last).
    fn line_blocks(&self) -> Vec<(usize, usize)> {
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        for l in self.selected_lines() {
            match blocks.last_mut() {
                Some(b) if b.1 + 1 >= l => b.1 = b.1.max(l),
                _ => blocks.push((l, l)),
            }
        }
        blocks
    }

    /// Tab: indents multi-line selections, otherwise inserts an indent at each cursor.
    pub fn tab(&mut self) {
        let multi_line = self.sels.iter().any(|s| self.line_of(s.start()) != self.line_of(s.end()));
        if multi_line {
            return self.indent();
        }
        let soft = self.translate_tabs;
        let tab = self.tab_size;
        self.edit_each(EditKind::Typing, |doc, s| {
            let text = if soft {
                let col = doc.visual_col(s.start());
                " ".repeat(tab - col % tab)
            } else {
                "\t".to_string()
            };
            let n = text.chars().count();
            (Edit::new(s.start(), s.end(), text), n, n)
        });
    }

    pub fn indent(&mut self) {
        let unit = self.indent_unit();
        let lines = self.selected_lines();
        let multiple = lines.len() > 1;
        let edits = lines
            .into_iter()
            .filter(|&l| !multiple || self.line_len(l) > 0)
            .map(|l| Edit::insert(self.line_start(l), unit.clone()))
            .collect();
        let sels = self.sels.clone();
        let line_start = |doc: &Self, p: usize| doc.line_start(doc.line_of(p)) == p;
        let at_start: Vec<(bool, bool)> = sels
            .iter()
            .map(|s| (!s.is_empty() && line_start(self, s.anchor), !s.is_empty() && line_start(self, s.head)))
            .collect();
        self.apply(edits, EditKind::Other, |m| {
            let new = sels
                .iter()
                .zip(at_start)
                .map(|(s, (a0, h0))| {
                    let a = if a0 { m.map_before(s.anchor) } else { m.map(s.anchor) };
                    let h = if h0 { m.map_before(s.head) } else { m.map(s.head) };
                    Selection::new(a, h)
                })
                .collect();
            Selections::from_vec(new, sels.primary_index())
        });
    }

    pub fn unindent(&mut self) {
        let tab = self.tab_size;
        let edits = self
            .selected_lines()
            .into_iter()
            .filter_map(|l| {
                let text = self.line_text(l);
                let n =
                    if text.starts_with('\t') { 1 } else { text.chars().take(tab).take_while(|c| *c == ' ').count() };
                let start = self.line_start(l);
                (n > 0).then(|| Edit::delete(start, start + n))
            })
            .collect();
        self.apply_mapped(edits, EditKind::Other);
    }

    pub fn toggle_comment(&mut self) {
        let Some((open, close)) = self.syntax.as_deref().and_then(crate::lang::comment_tokens) else {
            return;
        };
        let lines: Vec<usize> =
            self.selected_lines().into_iter().filter(|&l| !self.line_text(l).trim().is_empty()).collect();
        if lines.is_empty() {
            return;
        }
        let commented = lines.iter().all(|&l| {
            let t = self.line_text(l);
            let t = t.trim();
            t.starts_with(open) && close.is_none_or(|c| t.ends_with(c))
        });
        let mut edits = Vec::new();
        if commented {
            for &l in &lines {
                let text = self.line_text(l);
                let start = self.line_start(l);
                let indent = text.len() - text.trim_start().len();
                let body = &text[indent..];
                let mut n = open.len();
                if body[n..].starts_with(' ') {
                    n += 1;
                }
                let s = start + text[..indent].chars().count();
                edits.push(Edit::delete(s, s + open.chars().count() + (n - open.len())));
                if let Some(c) = close {
                    let trimmed = text.trim_end();
                    let mut cut = c.len();
                    if trimmed[..trimmed.len() - c.len()].ends_with(' ') {
                        cut += 1;
                    }
                    let end = start + trimmed.chars().count();
                    let cut_chars = trimmed[trimmed.len() - cut..].chars().count();
                    edits.push(Edit::delete(end - cut_chars, end));
                }
            }
        } else {
            let min_indent = lines.iter().map(|&l| self.line_indent(l).chars().count()).min().unwrap_or(0);
            for &l in &lines {
                let start = self.line_start(l);
                edits.push(Edit::insert(start + min_indent, format!("{open} ")));
                if let Some(c) = close {
                    edits.push(Edit::insert(self.line_end(l), format!(" {c}")));
                }
            }
        }
        self.apply_mapped(edits, EditKind::Other);
    }

    pub fn duplicate(&mut self) {
        if self.sels.iter().all(|s| s.is_empty()) {
            let lines = self.selected_lines();
            let edits =
                lines.iter().map(|&l| Edit::insert(self.line_start(l), format!("{}\n", self.line_text(l)))).collect();
            let sels = self.sels.clone();
            self.apply(edits, EditKind::Other, |m| sels.map(|s| Selection::cursor(m.map(s.head))));
        } else {
            self.edit_each(EditKind::Other, |doc, s| {
                let text = doc.slice(s.start(), s.end());
                let n = text.chars().count();
                let (a, h) = if s.is_reversed() { (n, 0) } else { (0, n) };
                // Insert the copy before the original so the selection lands on the copy's twin.
                (Edit::insert(s.start(), text), n + a, n + h)
            });
        }
    }

    pub fn delete_lines(&mut self) {
        let last_line = self.line_count() - 1;
        let edits = self
            .line_blocks()
            .into_iter()
            .map(|(a, b)| {
                if b < last_line {
                    Edit::delete(self.line_start(a), self.line_start(b + 1))
                } else if a > 0 {
                    Edit::delete(self.line_end(a - 1), self.len())
                } else {
                    Edit::delete(0, self.len())
                }
            })
            .collect();
        let sels = self.sels.clone();
        self.apply(edits, EditKind::Other, |m| sels.map(|s| Selection::cursor(m.map(s.start()))));
        // Land on the start of the line that moved into place.
        self.sels = self.sels.map(|s| {
            let l = self.line_of(s.head);
            Selection::cursor(self.line_start(l))
        });
    }

    /// Moves the selected lines one line up or down.
    pub fn swap_lines(&mut self, down: bool) {
        let blocks = self.line_blocks();
        let last = self.line_count() - 1;
        if blocks.is_empty() || (!down && blocks[0].0 == 0) || (down && blocks[blocks.len() - 1].1 >= last) {
            return;
        }
        let mut edits = Vec::new();
        let mut shifts: Vec<(usize, usize, isize)> = Vec::new();
        for &(a, b) in &blocks {
            let block: Vec<String> = (a..=b).map(|l| self.line_text(l)).collect();
            let block = block.join("\n");
            if down {
                let next = self.line_text(b + 1);
                let start = self.line_start(a);
                let end = self.line_end(b + 1);
                shifts.push((start, self.line_end(b), next.chars().count() as isize + 1));
                edits.push(Edit::new(start, end, format!("{next}\n{block}")));
            } else {
                let prev = self.line_text(a - 1);
                let start = self.line_start(a - 1);
                let end = self.line_end(b);
                shifts.push((self.line_start(a), end, -(prev.chars().count() as isize + 1)));
                edits.push(Edit::new(start, end, format!("{block}\n{prev}")));
            }
        }
        let sels = self.sels.clone();
        let moved = sels.map(|s| {
            let shift = |p: usize| {
                shifts.iter().find(|(lo, hi, _)| p >= *lo && p <= *hi).map_or(p, |(_, _, d)| (p as isize + d) as usize)
            };
            Selection::new(shift(s.anchor), shift(s.head))
        });
        self.apply(edits, EditKind::Other, |_| moved);
    }

    pub fn join_lines(&mut self) {
        let last = self.line_count() - 1;
        let mut edits = Vec::new();
        for (a, b) in self.line_blocks() {
            let b = if a == b { (b + 1).min(last) } else { b };
            for l in a..b {
                let end = self.line_end(l);
                let next_indent = self.line_indent(l + 1).chars().count();
                let trailing = self.line_text(l).chars().rev().take_while(|c| c.is_whitespace()).count();
                let sep = if self.line_len(l + 1) > next_indent { " " } else { "" };
                edits.push(Edit::new(end - trailing, end + 1 + next_indent, sep));
            }
        }
        self.apply_mapped(edits, EditKind::Other);
    }

    pub fn trim_trailing_whitespace(&mut self) {
        let edits = (0..self.line_count())
            .filter_map(|l| {
                let text = self.line_text(l);
                let trimmed = text.trim_end_matches([' ', '\t']).chars().count();
                let total = text.chars().count();
                (trimmed < total).then(|| {
                    let s = self.line_start(l);
                    Edit::delete(s + trimmed, s + total)
                })
            })
            .collect();
        self.apply_mapped(edits, EditKind::Other);
    }

    pub fn ensure_newline_at_eof(&mut self) {
        if !self.is_empty() && self.char_at(self.len() - 1) != Some('\n') {
            self.apply_mapped(vec![Edit::insert(self.len(), "\n")], EditKind::Other);
        }
    }

    /// Transforms selected text (or the word under each cursor).
    pub fn transform_case(&mut self, f: impl Fn(&str) -> String) {
        self.edit_each(EditKind::Other, |doc, s| {
            let (start, end) = if s.is_empty() { doc.word_range(s.head) } else { (s.start(), s.end()) };
            let text = f(&doc.slice(start, end));
            let n = text.chars().count();
            let (a, h) = if s.is_empty() {
                let off = s.head - start;
                (off, off)
            } else if s.is_reversed() {
                (n, 0)
            } else {
                (0, n)
            };
            (Edit::new(start, end, text), a, h)
        });
    }

    pub fn sort_lines(&mut self, case_sensitive: bool) {
        let key = |s: &String| if case_sensitive { s.clone() } else { s.to_lowercase() };
        if self.sels.len() > 1 {
            let mut texts: Vec<String> = self.sels.iter().map(|s| self.slice(s.start(), s.end())).collect();
            texts.sort_by_key(key);
            let mut texts = texts.into_iter();
            self.edit_each(EditKind::Other, |_, s| {
                let t = texts.next().unwrap_or_default();
                let n = t.chars().count();
                (Edit::new(s.start(), s.end(), t), 0, n)
            });
            return;
        }
        let s = self.sels.primary();
        let (a, b) =
            if s.is_empty() { (0, self.line_count() - 1) } else { *self.line_blocks().first().unwrap_or(&(0, 0)) };
        let mut lines: Vec<String> = (a..=b).map(|l| self.line_text(l)).collect();
        lines.sort_by_key(key);
        let start = self.line_start(a);
        let end = self.line_end(b);
        let text = lines.join("\n");
        let n = text.chars().count();
        self.apply(vec![Edit::new(start, end, text)], EditKind::Other, |m| {
            let base = m.new_start(0);
            Selections::single(Selection::new(base, base + n))
        });
    }

    // ---- clipboard ------------------------------------------------------

    /// Text to copy and whether it is whole lines (copy with no selection).
    pub fn copy_text(&self) -> (String, bool) {
        if self.sels.iter().all(|s| s.is_empty()) {
            let text: String = self.selected_lines().into_iter().map(|l| format!("{}\n", self.line_text(l))).collect();
            (text, true)
        } else {
            let parts: Vec<String> =
                self.sels.iter().filter(|s| !s.is_empty()).map(|s| self.slice(s.start(), s.end())).collect();
            (parts.join("\n"), false)
        }
    }

    pub fn cut(&mut self) -> (String, bool) {
        let copied = self.copy_text();
        if copied.1 {
            self.delete_lines();
        } else {
            self.edit_each(EditKind::Other, |_, s| (Edit::delete(s.start(), s.end()), 0, 0));
        }
        copied
    }

    pub fn paste(&mut self, text: &str, whole_lines: bool) {
        let text = text.replace("\r\n", "\n");
        let n_sels = self.sels.len();
        let trimmed = text.strip_suffix('\n').unwrap_or(&text);
        let parts: Vec<&str> = trimmed.split('\n').collect();
        let distribute = n_sels > 1 && parts.len() == n_sels;
        if whole_lines && !distribute && self.sels.iter().all(|s| s.is_empty()) {
            let edits =
                self.sels.iter().map(|s| Edit::insert(self.line_start(self.line_of(s.head)), text.clone())).collect();
            let sels = self.sels.clone();
            return self.apply(edits, EditKind::Other, |m| sels.map(|s| Selection::cursor(m.map(s.head))));
        }
        let mut i = 0;
        self.edit_each(EditKind::Other, |_, s| {
            let t = if distribute { parts[i].to_string() } else { text.clone() };
            i += 1;
            let n = t.chars().count();
            (Edit::new(s.start(), s.end(), t), n, n)
        });
    }

    // ---- movement -------------------------------------------------------

    pub fn move_chars(&mut self, forward: bool, extend: bool) {
        let len = self.len();
        self.sels = self.sels.map(|s| {
            if !extend && !s.is_empty() {
                return Selection::cursor(if forward { s.end() } else { s.start() });
            }
            let p = if forward { (s.head + 1).min(len) } else { s.head.saturating_sub(1) };
            s.moved_to(p, extend)
        });
    }

    pub fn move_words(&mut self, forward: bool, extend: bool) {
        let new = self.sels.map(|s| {
            let p = if forward { self.next_word_boundary(s.head) } else { self.prev_word_boundary(s.head) };
            s.moved_to(p, extend)
        });
        self.sels = new;
    }

    pub fn move_lines(&mut self, count: usize, forward: bool, extend: bool) {
        let last = self.line_count() - 1;
        let len = self.len();
        let new = self.sels.map(|s| {
            let line = self.line_of(s.head);
            let goal = s.goal.unwrap_or_else(|| self.visual_col(s.head));
            let p = if forward {
                if line == last {
                    len
                } else {
                    self.pos_at_visual((line + count).min(last), goal)
                }
            } else if line == 0 {
                0
            } else {
                self.pos_at_visual(line.saturating_sub(count), goal)
            };
            s.moved_to(p, extend).with_goal(Some(goal))
        });
        self.sels = new;
    }

    /// Moves to the line start; repeats toggle between indentation and column 0.
    pub fn move_to_bol(&mut self, extend: bool, smart: bool) {
        let new = self.sels.map(|s| {
            let line = self.line_of(s.head);
            let start = self.line_start(line);
            let first = start + self.line_indent(line).chars().count();
            let p = if smart && s.head != first { first } else { start };
            s.moved_to(p, extend)
        });
        self.sels = new;
    }

    pub fn move_to_eol(&mut self, extend: bool) {
        let new = self.sels.map(|s| s.moved_to(self.line_end(self.line_of(s.head)), extend));
        self.sels = new;
    }

    pub fn move_to_doc_edge(&mut self, end: bool, extend: bool) {
        let p = if end { self.len() } else { 0 };
        let s = self.sels.primary().moved_to(p, extend);
        self.sels = Selections::single(s);
    }

    pub fn goto_line(&mut self, line: usize) {
        let p = self.line_start(line.min(self.line_count() - 1));
        self.sels = Selections::single(Selection::cursor(p));
    }

    // ---- selection commands ---------------------------------------------

    pub fn select_all(&mut self) {
        self.sels = Selections::single(Selection::new(0, self.len()));
    }

    pub fn expand_to_line(&mut self) {
        let new = self.sels.map(|s| {
            let start = self.line_start(self.line_of(s.start()));
            let end = self.line_start(self.line_of(s.end()) + 1);
            Selection::new(start, end)
        });
        self.sels = new;
    }

    pub fn expand_to_word(&mut self) {
        let new = self.sels.map(|s| {
            if !s.is_empty() {
                return *s;
            }
            let (a, b) = self.word_range(s.head);
            Selection::new(a, b)
        });
        self.sels = new;
    }

    /// Ctrl+D: select the word, then add the next occurrence of the selection.
    pub fn find_under_expand(&mut self) {
        if self.sels.iter().all(|s| s.is_empty()) {
            let whole = self.sels.len() == 1;
            self.expand_to_word();
            self.find_under_whole_word = whole;
            return;
        }
        let primary = self.sels.primary();
        let needle = self.slice(primary.start(), primary.end());
        if needle.is_empty() {
            return;
        }
        let whole = self.find_under_whole_word;
        let occurrences = self.find_plain(&needle, whole);
        let taken = |r: &(usize, usize)| self.sels.iter().any(|s| s.start() == r.0 && s.end() == r.1);
        let next = occurrences
            .iter()
            .find(|r| r.0 >= primary.end() && !taken(r))
            .or_else(|| occurrences.iter().find(|r| !taken(r)));
        if let Some(&(a, b)) = next {
            self.sels.push(Selection::new(a, b));
        }
        self.find_under_whole_word = whole;
    }

    /// Ctrl+K, Ctrl+D: skip the current occurrence and select the next one instead.
    pub fn find_under_expand_skip(&mut self) {
        let primary = self.sels.primary();
        if primary.is_empty() {
            return self.find_under_expand();
        }
        let whole = self.find_under_whole_word;
        let had_others = self.sels.remove_primary().is_some();
        let needle = self.slice(primary.start(), primary.end());
        let occurrences = self.find_plain(&needle, whole);
        let taken = |r: &(usize, usize)| self.sels.iter().any(|s| s.start() == r.0 && s.end() == r.1);
        let next = occurrences
            .iter()
            .find(|r| r.0 >= primary.end() && !taken(r))
            .or_else(|| occurrences.iter().find(|r| !taken(r) && r.0 != primary.start()))
            .copied();
        match (next, had_others) {
            (Some((a, b)), true) => self.sels.push(Selection::new(a, b)),
            (Some((a, b)), false) => self.sels = Selections::single(Selection::new(a, b)),
            (None, true) => self.sels.push(primary),
            (None, false) => {}
        }
        self.find_under_whole_word = whole;
    }

    /// Rewrites leading indentation as spaces or tabs and adopts that style.
    pub fn convert_indentation(&mut self, to_spaces: bool) {
        let tab = self.tab_size.max(1);
        let edits = (0..self.line_count())
            .filter_map(|l| {
                let indent = self.line_indent(l);
                if indent.is_empty() {
                    return None;
                }
                let width = indent.chars().fold(0, |col, c| self.advance_col(col, c));
                let new = if to_spaces {
                    " ".repeat(width)
                } else {
                    format!("{}{}", "\t".repeat(width / tab), " ".repeat(width % tab))
                };
                let start = self.line_start(l);
                (new != indent).then(|| Edit::new(start, start + indent.chars().count(), new))
            })
            .collect();
        self.apply_mapped(edits, EditKind::Other);
        self.translate_tabs = to_spaces;
    }

    /// Guesses tab settings from the leading whitespace of the first lines.
    pub fn detect_indentation(&mut self) {
        let mut tabs = 0;
        let mut spaces = 0;
        let mut widths = [0usize; 9];
        let mut prev = 0usize;
        for line in 0..self.line_count().min(2000) {
            let text = self.line_text(line);
            if text.trim().is_empty() {
                continue;
            }
            if text.starts_with('\t') {
                tabs += 1;
                continue;
            }
            let n = text.chars().take_while(|c| *c == ' ').count();
            if n > 0 {
                spaces += 1;
            }
            let diff = n.abs_diff(prev);
            if (2..=8).contains(&diff) {
                widths[diff] += 1;
            }
            prev = n;
        }
        if tabs > spaces {
            self.translate_tabs = false;
        } else if spaces > 0 {
            self.translate_tabs = true;
            if let Some((w, count)) = widths.iter().enumerate().max_by_key(|(_, c)| **c) {
                if *count > 0 {
                    self.tab_size = w;
                }
            }
        }
    }

    /// Alt+F3: select every occurrence of the current selection or word.
    pub fn find_all_under(&mut self) {
        let mut whole = self.find_under_whole_word;
        if self.sels.iter().all(|s| s.is_empty()) {
            self.expand_to_word();
            whole = true;
        }
        let primary = self.sels.primary();
        let needle = self.slice(primary.start(), primary.end());
        if needle.is_empty() {
            return;
        }
        let all: Vec<Selection> =
            self.find_plain(&needle, whole).into_iter().map(|(a, b)| Selection::new(a, b)).collect();
        if !all.is_empty() {
            let primary_idx = all.iter().position(|s| s.start() == primary.start()).unwrap_or(0);
            self.sels = Selections::from_vec(all, primary_idx);
        }
    }

    /// Plain-text, case-sensitive occurrences as char ranges.
    pub fn find_plain(&self, needle: &str, whole_word: bool) -> Vec<(usize, usize)> {
        let text = self.text();
        let n = needle.chars().count();
        text.match_indices(needle)
            .map(|(b, _)| self.byte_to_char(b))
            .map(|a| (a, a + n))
            .filter(|&(a, b)| {
                !whole_word
                    || (a.checked_sub(1).and_then(|p| self.char_at(p)).is_none_or(|c| !is_word_char(c))
                        && self.char_at(b).is_none_or(|c| !is_word_char(c)))
            })
            .collect()
    }

    /// Adds a cursor on the line above the first (or below the last) selection.
    pub fn add_cursor_vertical(&mut self, down: bool) {
        let edge = if down { *self.sels.as_slice().last().unwrap() } else { self.sels.as_slice()[0] };
        let line = self.line_of(edge.head);
        if (down && line + 1 >= self.line_count()) || (!down && line == 0) {
            return;
        }
        let goal = edge.goal.unwrap_or_else(|| self.visual_col(edge.head));
        let target = if down { line + 1 } else { line - 1 };
        let p = self.pos_at_visual(target, goal);
        self.sels.push(Selection::cursor(p).with_goal(Some(goal)));
    }

    pub fn split_into_lines(&mut self) {
        let mut out = Vec::new();
        for s in self.sels.iter() {
            let (a, b) = (self.line_of(s.start()), self.line_of(s.end()));
            if a == b {
                out.push(*s);
                continue;
            }
            for l in a..=b {
                let start = if l == a { s.start() } else { self.line_start(l) };
                let end = if l == b { s.end() } else { self.line_end(l) };
                if l == b && start == end && a != b {
                    continue;
                }
                out.push(Selection::new(start, end));
            }
        }
        self.sels = Selections::from_vec(out, 0);
    }

    pub fn single_selection(&mut self) {
        if self.sels.len() > 1 {
            self.sels.collapse_to_primary();
        } else {
            let p = self.sels.primary();
            self.sels = Selections::single(Selection::cursor(p.head));
        }
    }
}

pub fn closing_pair(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        _ => None,
    }
}

fn native_line_ending() -> LineEnding {
    if cfg!(windows) {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

/// Sorts edits, clamps them to the document, and merges overlaps.
fn normalize_edits(mut edits: Vec<Edit>, len: usize) -> Vec<Edit> {
    for e in &mut edits {
        e.end = e.end.min(len);
        e.start = e.start.min(e.end);
    }
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out: Vec<Edit> = Vec::with_capacity(edits.len());
    for e in edits {
        if let Some(last) = out.last_mut() {
            if e.start < last.end {
                last.end = last.end.max(e.end);
                last.text.push_str(&e.text);
                continue;
            }
        }
        out.push(e);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with(text: &str, sels: &[(usize, usize)]) -> Document {
        let mut d = Document::from_text(text);
        d.sels = Selections::from_vec(sels.iter().map(|&(a, h)| Selection::new(a, h)).collect(), 0);
        d
    }

    fn heads(d: &Document) -> Vec<usize> {
        d.sels.iter().map(|s| s.head).collect()
    }

    #[test]
    fn multi_cursor_typing_and_undo() {
        let mut d = doc_with("ab\ncd\nef", &[(1, 1), (4, 4), (7, 7)]);
        d.auto_pair = false;
        d.insert_text("X");
        d.insert_text("Y");
        assert_eq!(d.rope().to_string(), "aXYb\ncXYd\neXYf");
        assert_eq!(heads(&d), vec![3, 8, 13]);
        assert!(d.is_dirty());
        d.undo();
        assert_eq!(d.rope().to_string(), "ab\ncd\nef");
        assert_eq!(heads(&d), vec![1, 4, 7]);
        assert!(!d.is_dirty());
        d.redo();
        assert_eq!(d.rope().to_string(), "aXYb\ncXYd\neXYf");
    }

    #[test]
    fn replaces_selection_when_typing() {
        let mut d = doc_with("hello world", &[(6, 11)]);
        d.insert_text("there");
        assert_eq!(d.rope().to_string(), "hello there");
        assert_eq!(heads(&d), vec![11]);
    }

    #[test]
    fn auto_pairs_and_steps_over() {
        let mut d = doc_with("", &[(0, 0)]);
        d.insert_text("(");
        assert_eq!(d.rope().to_string(), "()");
        d.insert_text("x");
        d.insert_text(")");
        assert_eq!(d.rope().to_string(), "(x)");
        assert_eq!(heads(&d), vec![3]);
    }

    #[test]
    fn wraps_selection_in_quotes() {
        let mut d = doc_with("say hi", &[(4, 6)]);
        d.insert_text("\"");
        assert_eq!(d.rope().to_string(), "say \"hi\"");
        assert_eq!(d.sels.primary(), Selection::new(5, 7));
    }

    #[test]
    fn backspace_removes_soft_tab_and_pairs() {
        let mut d = doc_with("        x", &[(8, 8)]);
        d.delete_backward();
        assert_eq!(d.rope().to_string(), "    x");
        let mut d = doc_with("()", &[(1, 1)]);
        d.delete_backward();
        assert_eq!(d.rope().to_string(), "");
    }

    #[test]
    fn newline_auto_indents_between_braces() {
        let mut d = doc_with("    fn a() {}", &[(12, 12)]);
        d.newline();
        assert_eq!(d.rope().to_string(), "    fn a() {\n        \n    }");
        assert_eq!(heads(&d), vec![21]);
    }

    #[test]
    fn indent_and_unindent_lines() {
        let mut d = doc_with("a\nb\n", &[(0, 3)]);
        d.indent();
        assert_eq!(d.rope().to_string(), "    a\n    b\n");
        assert_eq!(d.sels.primary(), Selection::new(0, 11));
        d.unindent();
        assert_eq!(d.rope().to_string(), "a\nb\n");
    }

    #[test]
    fn toggles_line_comments() {
        let mut d = doc_with("  a\n  b", &[(0, 7)]);
        d.syntax = Some("Rust".into());
        d.toggle_comment();
        assert_eq!(d.rope().to_string(), "  // a\n  // b");
        d.toggle_comment();
        assert_eq!(d.rope().to_string(), "  a\n  b");
    }

    #[test]
    fn find_under_expand_adds_occurrences() {
        let mut d = doc_with("foo bar foo foobar foo", &[(1, 1)]);
        d.find_under_expand();
        assert_eq!(d.sels.primary(), Selection::new(0, 3));
        d.find_under_expand();
        d.find_under_expand();
        let ranges: Vec<_> = d.sels.iter().map(|s| (s.start(), s.end())).collect();
        assert_eq!(ranges, vec![(0, 3), (8, 11), (19, 22)]);
    }

    #[test]
    fn find_under_expand_skip_moves_on() {
        let mut d = doc_with("ab ab ab", &[(0, 2)]);
        d.find_under_expand();
        assert_eq!(d.sels.len(), 2);
        d.find_under_expand_skip();
        let ranges: Vec<_> = d.sels.iter().map(|s| (s.start(), s.end())).collect();
        assert_eq!(ranges, vec![(0, 2), (6, 8)]);
    }

    #[test]
    fn converts_indentation() {
        let mut d = Document::from_text("\tA\n\t\t  B\nC");
        d.convert_indentation(true);
        assert_eq!(d.rope().to_string(), "    A\n          B\nC");
        d.convert_indentation(false);
        assert_eq!(d.rope().to_string(), "\tA\n\t\t  B\nC");
    }

    #[test]
    fn detects_indentation() {
        let mut d = Document::from_text("a\n  b\n    c\n  d\n");
        d.detect_indentation();
        assert_eq!((d.tab_size, d.translate_tabs), (2, true));
        let mut d = Document::from_text("a\n\tb\n");
        d.detect_indentation();
        assert!(!d.translate_tabs);
    }

    #[test]
    fn swaps_and_duplicates_lines() {
        let mut d = doc_with("one\ntwo\nthree", &[(5, 5)]);
        d.swap_lines(false);
        assert_eq!(d.rope().to_string(), "two\none\nthree");
        assert_eq!(heads(&d), vec![1]);
        d.swap_lines(true);
        d.swap_lines(true);
        assert_eq!(d.rope().to_string(), "one\nthree\ntwo");
        d.duplicate();
        assert_eq!(d.rope().to_string(), "one\nthree\ntwo\ntwo");
    }

    #[test]
    fn deletes_lines_and_joins() {
        let mut d = doc_with("a\nb\nc", &[(2, 2)]);
        d.delete_lines();
        assert_eq!(d.rope().to_string(), "a\nc");
        let mut d = doc_with("a\n    b", &[(0, 0)]);
        d.join_lines();
        assert_eq!(d.rope().to_string(), "a b");
    }

    #[test]
    fn vertical_movement_keeps_goal_column() {
        let mut d = doc_with("abcdef\nab\nabcdef", &[(5, 5)]);
        d.move_lines(1, true, false);
        assert_eq!(heads(&d), vec![9]);
        d.move_lines(1, true, false);
        assert_eq!(heads(&d), vec![15]);
    }

    #[test]
    fn word_movement() {
        let d = Document::from_text("foo.bar  baz\nqux");
        assert_eq!(d.next_word_boundary(0), 3);
        assert_eq!(d.next_word_boundary(3), 4);
        assert_eq!(d.next_word_boundary(7), 12);
        assert_eq!(d.next_word_boundary(12), 13);
        assert_eq!(d.prev_word_boundary(12), 9);
        assert_eq!(d.prev_word_boundary(13), 12);
    }

    #[test]
    fn paste_distributes_lines_across_cursors() {
        let mut d = doc_with("a\nb", &[(1, 1), (3, 3)]);
        d.paste("1\n2", false);
        assert_eq!(d.rope().to_string(), "a1\nb2");
    }

    #[test]
    fn whole_line_copy_and_paste() {
        let mut d = doc_with("one\ntwo", &[(5, 5)]);
        let (text, whole) = d.copy_text();
        assert_eq!((text.as_str(), whole), ("two\n", true));
        d.paste(&text, whole);
        assert_eq!(d.rope().to_string(), "one\ntwo\ntwo");
    }

    #[test]
    fn mapper_handles_insertions_and_deletions() {
        let edits = vec![Edit::insert(2, "xx"), Edit::delete(5, 8)];
        let m = Mapper::new(&edits);
        assert_eq!(m.map(1), 1);
        assert_eq!(m.map(2), 4);
        assert_eq!(m.map_before(2), 2);
        assert_eq!(m.map(6), 7);
        assert_eq!(m.map(9), 8);
    }
}
