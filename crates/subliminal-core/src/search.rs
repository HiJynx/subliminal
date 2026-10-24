//! Find and replace within a document.

use regex::{Regex, RegexBuilder};

use crate::document::{Document, Edit};
use crate::history::EditKind;
use crate::selection::{Selection, Selections};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// Limit matches to the current (non-empty) selections.
    pub in_selection: bool,
}

pub fn build_regex(pattern: &str, opts: &SearchOptions) -> Result<Regex, regex::Error> {
    let mut source = if opts.regex { pattern.to_string() } else { regex::escape(pattern) };
    if opts.whole_word {
        source = format!(r"\b(?:{source})\b");
    }
    RegexBuilder::new(&source).case_insensitive(!opts.case_sensitive).multi_line(true).build()
}

/// A compiled search: all matches as char ranges.
pub struct Search {
    regex: Regex,
    pub matches: Vec<(usize, usize)>,
}

impl Search {
    pub fn new(doc: &Document, pattern: &str, opts: &SearchOptions) -> Result<Self, regex::Error> {
        let regex = build_regex(pattern, opts)?;
        let text = doc.text();
        let scopes: Vec<(usize, usize)> = if opts.in_selection {
            doc.sels
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| (doc.char_to_byte(s.start()), doc.char_to_byte(s.end())))
                .collect()
        } else {
            vec![(0, text.len())]
        };
        let mut matches = Vec::new();
        if !pattern.is_empty() {
            for (lo, hi) in scopes {
                for m in regex.find_iter(&text[lo..hi]) {
                    if m.start() == m.end() {
                        continue;
                    }
                    matches.push((doc.byte_to_char(lo + m.start()), doc.byte_to_char(lo + m.end())));
                }
            }
        }
        Ok(Self { regex, matches })
    }

    /// The first match starting at or after `pos` (or before it when searching backwards),
    /// wrapping around the document.
    pub fn next_from(&self, pos: usize, forward: bool) -> Option<(usize, usize)> {
        if forward {
            self.matches.iter().find(|m| m.0 >= pos).or(self.matches.first()).copied()
        } else {
            self.matches.iter().rev().find(|m| m.1 <= pos).or(self.matches.last()).copied()
        }
    }

    /// The replacement text for a match, expanding `$1`-style groups in regex mode.
    pub fn expand(&self, doc: &Document, range: (usize, usize), replacement: &str, opts: &SearchOptions) -> String {
        if !opts.regex {
            return replacement.to_string();
        }
        let text = doc.slice(range.0, range.1);
        match self.regex.captures(&text) {
            Some(caps) => {
                let mut out = String::new();
                caps.expand(&unescape(replacement), &mut out);
                out
            }
            None => replacement.to_string(),
        }
    }
}

/// Lets `\n` and `\t` in a regex replacement mean newline and tab.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Selects the next match after the primary selection. Returns whether one was found.
pub fn find_next(doc: &mut Document, pattern: &str, opts: &SearchOptions, forward: bool) -> Result<bool, regex::Error> {
    let search = Search::new(doc, pattern, opts)?;
    let primary = doc.sels.primary();
    let from = if forward { primary.end() } else { primary.start() };
    // Skip a match that is exactly the current selection when searching forward from it.
    let found = if forward {
        search
            .matches
            .iter()
            .find(|m| m.0 >= from && !(m.0 == primary.start() && m.1 == primary.end()))
            .or(search.matches.first())
            .copied()
    } else {
        search.next_from(from, false)
    };
    if let Some((a, b)) = found {
        doc.set_selections(Selections::single(Selection::new(a, b)));
    }
    Ok(found.is_some())
}

/// Selects every match as a multi-cursor selection.
pub fn find_all(doc: &mut Document, pattern: &str, opts: &SearchOptions) -> Result<usize, regex::Error> {
    let search = Search::new(doc, pattern, opts)?;
    if !search.matches.is_empty() {
        let sels = search.matches.iter().map(|&(a, b)| Selection::new(a, b)).collect();
        doc.set_selections(Selections::from_vec(sels, 0));
    }
    Ok(search.matches.len())
}

/// Replaces the selected match (if the selection is one) and moves to the next.
pub fn replace_next(
    doc: &mut Document,
    pattern: &str,
    replacement: &str,
    opts: &SearchOptions,
) -> Result<bool, regex::Error> {
    let search = Search::new(doc, pattern, opts)?;
    let primary = doc.sels.primary();
    let current = search.matches.iter().find(|m| m.0 == primary.start() && m.1 == primary.end()).copied();
    if let Some(range) = current {
        let text = search.expand(doc, range, replacement, opts);
        let n = text.chars().count();
        doc.apply(vec![Edit::new(range.0, range.1, text)], EditKind::Other, |m| {
            let p = m.new_start(0) + n;
            Selections::single(Selection::cursor(p))
        });
    }
    find_next(doc, pattern, opts, true)
}

/// Replaces every match in one undo step. Returns the number of replacements.
pub fn replace_all(
    doc: &mut Document,
    pattern: &str,
    replacement: &str,
    opts: &SearchOptions,
) -> Result<usize, regex::Error> {
    let search = Search::new(doc, pattern, opts)?;
    let edits: Vec<Edit> =
        search.matches.iter().map(|&r| Edit::new(r.0, r.1, search.expand(doc, r, replacement, opts))).collect();
    let count = edits.len();
    if count > 0 {
        doc.apply_mapped(edits, EditKind::Other);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_with_options() {
        let doc = Document::from_text("Foo foo food\nfoo");
        let plain = SearchOptions::default();
        assert_eq!(Search::new(&doc, "foo", &plain).unwrap().matches.len(), 4);
        let cs = SearchOptions { case_sensitive: true, ..Default::default() };
        assert_eq!(Search::new(&doc, "foo", &cs).unwrap().matches.len(), 3);
        let ww = SearchOptions { whole_word: true, ..Default::default() };
        assert_eq!(Search::new(&doc, "foo", &ww).unwrap().matches, vec![(0, 3), (4, 7), (13, 16)]);
    }

    #[test]
    fn unicode_ranges_are_char_based() {
        let doc = Document::from_text("héllo wörld");
        let s = Search::new(&doc, "wörld", &SearchOptions::default()).unwrap();
        assert_eq!(s.matches, vec![(6, 11)]);
    }

    #[test]
    fn regex_replace_all_with_groups() {
        let mut doc = Document::from_text("a=1, b=2");
        let opts = SearchOptions { regex: true, ..Default::default() };
        let n = replace_all(&mut doc, r"(\w)=(\d)", "$2:$1", &opts).unwrap();
        assert_eq!(n, 2);
        assert_eq!(doc.rope().to_string(), "1:a, 2:b");
        doc.undo();
        assert_eq!(doc.rope().to_string(), "a=1, b=2");
    }

    #[test]
    fn find_next_wraps_and_replace_next_advances() {
        let mut doc = Document::from_text("x y x y");
        let opts = SearchOptions::default();
        assert!(find_next(&mut doc, "y", &opts, true).unwrap());
        assert_eq!(doc.sels.primary(), Selection::new(2, 3));
        assert!(replace_next(&mut doc, "y", "Z", &opts).unwrap());
        assert_eq!(doc.rope().to_string(), "x Z x y");
        assert_eq!(doc.sels.primary(), Selection::new(6, 7));
        assert!(find_next(&mut doc, "x", &opts, true).unwrap());
        assert_eq!(doc.sels.primary(), Selection::new(0, 1));
    }
}
