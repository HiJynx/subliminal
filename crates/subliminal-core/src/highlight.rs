//! Syntax highlighting with syntect, using Sublime `.sublime-syntax` and `.tmTheme` files.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Instant;

use syntect::highlighting::{
    Color, FontStyle, HighlightIterator, HighlightState, Highlighter, ScopeSelectors, Theme, ThemeSet,
};
use syntect::parsing::{ParseState, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};

use crate::document::Document;

/// Lines longer than this are shown unhighlighted to keep editing responsive.
const MAX_HIGHLIGHT_LINE: usize = 20_000;

const SYMBOL_SCOPES: &str = "entity.name.function, entity.name.class, entity.name.struct, \
    entity.name.enum, entity.name.trait, entity.name.type, entity.name.interface, \
    entity.name.impl, entity.name.module, entity.name.namespace, entity.name.union, \
    entity.name.macro, entity.name.section, meta.toc-list - meta.toc-list.line-number";

pub struct SyntaxRegistry {
    pub syntaxes: SyntaxSet,
    pub themes: ThemeSet,
}

impl SyntaxRegistry {
    /// Loads the bundled syntaxes and themes plus any found under `package_dirs`.
    /// Returns human-readable errors for files that failed to load.
    pub fn load(package_dirs: &[PathBuf]) -> (Self, Vec<String>) {
        let mut errors = Vec::new();
        let base = two_face::syntax::extra_newlines();
        let syntax_files: Vec<PathBuf> = package_dirs.iter().flat_map(|d| find_files(d, "sublime-syntax")).collect();
        let syntaxes = if syntax_files.is_empty() {
            base
        } else {
            let mut builder = base.into_builder();
            for dir in package_dirs.iter().filter(|d| d.is_dir()) {
                if let Err(e) = builder.add_from_folder(dir, true) {
                    errors.push(format!("syntax in {}: {e}", dir.display()));
                }
            }
            builder.build()
        };

        let mut themes = ThemeSet::from(two_face::theme::extra());
        for (name, theme) in ThemeSet::load_defaults().themes {
            themes.themes.entry(name).or_insert(theme);
        }
        for path in package_dirs.iter().flat_map(|d| find_files(d, "tmTheme")) {
            match ThemeSet::get_theme(&path) {
                Ok(theme) => {
                    let name = theme
                        .name
                        .clone()
                        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                        .unwrap_or_default();
                    themes.themes.insert(name, theme);
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        (Self { syntaxes, themes }, errors)
    }

    pub fn plain_text(&self) -> &SyntaxReference {
        self.syntaxes.find_syntax_plain_text()
    }

    pub fn by_name(&self, name: &str) -> Option<&SyntaxReference> {
        self.syntaxes.find_syntax_by_name(name)
    }

    /// Picks a syntax from the file name, extension, or first line.
    pub fn detect(&self, path: Option<&Path>, first_line: &str) -> &SyntaxReference {
        if let Some(path) = path {
            let by_name =
                path.file_name().and_then(|n| n.to_str()).and_then(|n| self.syntaxes.find_syntax_by_extension(n));
            let by_ext = || {
                path.extension().and_then(|e| e.to_str()).and_then(|e| {
                    self.syntaxes
                        .find_syntax_by_extension(e)
                        .or_else(|| self.syntaxes.find_syntax_by_extension(&e.to_lowercase()))
                })
            };
            if let Some(s) = by_name.or_else(by_ext) {
                return s;
            }
        }
        self.syntaxes.find_syntax_by_first_line(first_line).unwrap_or_else(|| self.plain_text())
    }

    /// Syntax names suitable for a picker, sorted, hidden ones excluded.
    pub fn syntax_names(&self) -> Vec<String> {
        let mut names: Vec<String> =
            self.syntaxes.syntaxes().iter().filter(|s| !s.hidden).map(|s| s.name.clone()).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    pub fn theme_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.themes.themes.keys().cloned().collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    /// The named theme, falling back to any available one.
    pub fn theme(&self, name: &str) -> &Theme {
        self.themes
            .themes
            .get(name)
            .or_else(|| self.themes.themes.get("Monokai Extended"))
            .or_else(|| self.themes.themes.values().next())
            .expect("at least one bundled theme")
    }
}

fn find_files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, ext: &str, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && depth < 4 {
                walk(&path, ext, depth + 1, out);
            } else if path.extension().is_some_and(|e| e == ext) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, ext, 0, &mut out);
    out
}

/// Colors pulled from a theme's global settings for painting the editor chrome.
#[derive(Clone, Copy, Debug)]
pub struct ThemeColors {
    pub background: Color,
    pub foreground: Color,
    pub caret: Color,
    pub selection: Color,
    pub line_highlight: Color,
    pub gutter_foreground: Color,
    pub find_highlight: Color,
    pub guide: Color,
}

impl ThemeColors {
    pub fn from_theme(theme: &Theme) -> Self {
        let s = &theme.settings;
        let background = s.background.unwrap_or(Color { r: 39, g: 40, b: 34, a: 255 });
        let foreground = s.foreground.unwrap_or(Color { r: 248, g: 248, b: 242, a: 255 });
        let mix = |a: Color, b: Color, t: f32| Color {
            r: (a.r as f32 + (b.r as f32 - a.r as f32) * t) as u8,
            g: (a.g as f32 + (b.g as f32 - a.g as f32) * t) as u8,
            b: (a.b as f32 + (b.b as f32 - a.b as f32) * t) as u8,
            a: 255,
        };
        Self {
            background,
            foreground,
            caret: s.caret.unwrap_or(foreground),
            selection: s.selection.unwrap_or_else(|| mix(background, foreground, 0.25)),
            line_highlight: s.line_highlight.unwrap_or_else(|| mix(background, foreground, 0.07)),
            gutter_foreground: s.gutter_foreground.unwrap_or_else(|| mix(background, foreground, 0.4)),
            find_highlight: s.find_highlight.unwrap_or(Color { r: 255, g: 228, b: 0, a: 255 }),
            guide: s.guide.unwrap_or_else(|| mix(background, foreground, 0.15)),
        }
    }

    pub fn is_dark(&self) -> bool {
        let b = self.background;
        (0.299 * b.r as f32 + 0.587 * b.g as f32 + 0.114 * b.b as f32) < 128.0
    }
}

/// A run of identically styled text within one line, in char columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub fg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub line: usize,
    pub col: usize,
    pub name: String,
}

/// Incremental per-line highlighting state for one document.
pub struct HighlightCache {
    syntax: String,
    theme: String,
    /// `states[i]` is the parser state at the start of line `i`.
    states: Vec<(ParseState, HighlightState)>,
    lines: Vec<Vec<Span>>,
    symbols: Vec<Vec<Symbol>>,
    symbol_selector: ScopeSelectors,
}

impl Default for HighlightCache {
    fn default() -> Self {
        Self::new()
    }
}

impl HighlightCache {
    pub fn new() -> Self {
        Self {
            syntax: String::new(),
            theme: String::new(),
            states: Vec::new(),
            lines: Vec::new(),
            symbols: Vec::new(),
            symbol_selector: ScopeSelectors::from_str(SYMBOL_SCOPES).expect("valid selector"),
        }
    }

    pub fn reset(&mut self) {
        self.states.clear();
        self.lines.clear();
        self.symbols.clear();
    }

    /// Drops cached results from `line` onwards.
    pub fn invalidate_from(&mut self, line: usize) {
        self.lines.truncate(line);
        self.symbols.truncate(line);
        self.states.truncate(line + 1);
    }

    pub fn line(&self, i: usize) -> Option<&[Span]> {
        self.lines.get(i).map(Vec::as_slice)
    }

    pub fn highlighted_lines(&self) -> usize {
        self.lines.len()
    }

    pub fn symbols(&self) -> impl Iterator<Item = &Symbol> {
        self.symbols.iter().flatten()
    }

    /// Highlights lines up to and including `target`, stopping at `deadline`.
    /// Returns `true` once `target` is reached.
    pub fn ensure(
        &mut self,
        doc: &Document,
        registry: &SyntaxRegistry,
        syntax: &SyntaxReference,
        theme_name: &str,
        target: usize,
        deadline: Option<Instant>,
    ) -> bool {
        if self.syntax != syntax.name || self.theme != theme_name {
            self.reset();
            self.syntax = syntax.name.clone();
            self.theme = theme_name.to_string();
        }
        let theme = registry.theme(theme_name);
        let highlighter = Highlighter::new(theme);
        if self.states.is_empty() {
            self.states.push((ParseState::new(syntax), HighlightState::new(&highlighter, ScopeStack::new())));
        }
        let target = target.min(doc.line_count().saturating_sub(1));
        let mut processed = 0usize;
        while self.lines.len() <= target {
            processed += 1;
            if processed.is_multiple_of(16) && deadline.is_some_and(|d| Instant::now() > d) {
                return false;
            }
            let i = self.lines.len();
            let (mut parse, mut hl) = self.states[i].clone();
            let text = doc.slice(doc.line_start(i), doc.line_start(i + 1));
            let mut spans = Vec::new();
            let mut symbols = Vec::new();
            if text.len() <= MAX_HIGHLIGHT_LINE {
                if let Ok(ops) = parse.parse_line(&text, &registry.syntaxes) {
                    symbols = collect_symbols(&hl.path, &ops, &text, i, &self.symbol_selector);
                    let mut col = 0;
                    for (style, piece) in HighlightIterator::new(&mut hl, &ops, &text, &highlighter) {
                        let n = piece.chars().count();
                        spans.push(Span {
                            start: col,
                            end: col + n,
                            fg: style.foreground,
                            bold: style.font_style.contains(FontStyle::BOLD),
                            italic: style.font_style.contains(FontStyle::ITALIC),
                            underline: style.font_style.contains(FontStyle::UNDERLINE),
                        });
                        col += n;
                    }
                }
            }
            self.lines.push(spans);
            self.symbols.push(symbols);
            self.states.push((parse, hl));
        }
        true
    }
}

fn collect_symbols(
    stack: &ScopeStack,
    ops: &[(usize, ScopeStackOp)],
    line: &str,
    line_no: usize,
    selector: &ScopeSelectors,
) -> Vec<Symbol> {
    let mut stack = stack.clone();
    let mut out = Vec::new();
    let mut current: Option<(usize, String)> = None;
    let mut pos = 0;
    let segments = ops.iter().map(|(i, op)| (*i, Some(op))).chain(std::iter::once((line.len(), None)));
    for (idx, op) in segments {
        if idx > pos {
            let piece = &line[pos..idx];
            if selector.does_match(stack.as_slice()).is_some() {
                let col = line[..pos].chars().count();
                current.get_or_insert_with(|| (col, String::new())).1.push_str(piece);
            } else if let Some((col, name)) = current.take() {
                push_symbol(&mut out, line_no, col, name);
            }
            pos = idx;
        }
        if let Some(op) = op {
            let _ = stack.apply(op);
        }
    }
    if let Some((col, name)) = current.take() {
        push_symbol(&mut out, line_no, col, name);
    }
    out
}

fn push_symbol(out: &mut Vec<Symbol>, line: usize, col: usize, name: String) {
    let name = name.trim().to_string();
    if !name.is_empty() {
        out.push(Symbol { line, col, name });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_and_finds_symbols() {
        let (reg, errors) = SyntaxRegistry::load(&[]);
        assert!(errors.is_empty());
        let doc = Document::from_text("fn main() {\n    let x = 1;\n}\nstruct Point;\n");
        let syntax = reg.detect(Some(Path::new("main.rs")), "");
        assert_eq!(syntax.name, "Rust");
        let mut cache = HighlightCache::new();
        assert!(cache.ensure(&doc, &reg, syntax, "Monokai Extended", 100, None));
        assert_eq!(cache.highlighted_lines(), doc.line_count());
        assert!(cache.line(0).unwrap().len() > 1);
        let names: Vec<_> = cache.symbols().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["main", "Point"]);
        cache.invalidate_from(1);
        assert_eq!(cache.highlighted_lines(), 1);
    }

    #[test]
    fn detects_by_name_and_first_line() {
        let (reg, _) = SyntaxRegistry::load(&[]);
        assert_eq!(reg.detect(Some(Path::new("Makefile")), "").name, "Makefile");
        assert_eq!(reg.detect(None, "#!/usr/bin/env python3").name, "Python");
        assert_eq!(reg.detect(Some(Path::new("Cargo.toml")), "").name, "TOML");
    }
}
