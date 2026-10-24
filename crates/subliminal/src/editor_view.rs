//! The text editing widget: gutter, text, selections, carets, minimap and scrollbar.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, IMEPurpose, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use subliminal_core::highlight::{HighlightCache, Span, SyntaxRegistry, ThemeColors};
use subliminal_core::syntect::highlighting::Color;
use subliminal_core::{Document, Selection, Selections, Settings};

const MINIMAP_WIDTH: f32 = 96.0;
const MINIMAP_LINE: f32 = 2.5;
const MINIMAP_CHAR: f32 = 0.9;
const MINIMAP_MAX_COLS: usize = 110;
const SCROLLBAR_WIDTH: f32 = 10.0;
const HIGHLIGHT_BUDGET: Duration = Duration::from_millis(6);
/// Brackets further than this from the cursor are not matched.
const BRACKET_SCAN_LIMIT: usize = 20_000;

pub fn c32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

#[derive(Clone)]
enum Drag {
    /// Plain drag selection from a fixed anchor.
    Select {
        anchor: usize,
    },
    /// Ctrl/Cmd drag: adds a selection on top of the existing ones.
    AddSelection {
        anchor: usize,
        base: Selections,
    },
    /// Alt or middle-button drag: a rectangular (column) selection.
    Column {
        line: usize,
        vcol: usize,
    },
    Minimap,
    Scrollbar {
        grab: f32,
    },
}

/// Per-tab presentation state.
pub struct ViewState {
    /// Top visible line; fractional for smooth scrolling.
    pub scroll_line: f32,
    pub scroll_x: f32,
    pub highlight: HighlightCache,
    pub syntax: String,
    pub scroll_to_cursor: bool,
    /// Center the cursor line when scrolling it into view.
    pub center_cursor: bool,
    drag: Option<Drag>,
}

impl ViewState {
    pub fn new(syntax: String) -> Self {
        Self {
            scroll_line: 0.0,
            scroll_x: 0.0,
            highlight: HighlightCache::new(),
            syntax,
            scroll_to_cursor: true,
            center_cursor: false,
            drag: None,
        }
    }
}

pub struct RenderContext<'a> {
    pub registry: &'a SyntaxRegistry,
    pub settings: &'a Settings,
    pub theme_name: &'a str,
    pub colors: ThemeColors,
    pub font: FontId,
    pub focused: bool,
    pub caret_visible: bool,
    /// Search matches to outline (char ranges, sorted).
    pub find_matches: &'a [(usize, usize)],
    pub minimap: bool,
}

pub struct EditorOutput {
    /// The user clicked inside the editor, so it should take keyboard focus.
    pub clicked: bool,
    /// A command picked from the context menu.
    pub command: Option<String>,
}

struct Metrics {
    line_h: f32,
    char_w: f32,
    text: Rect,
    gutter: Rect,
    minimap: Option<Rect>,
    scrollbar: Rect,
}

impl Metrics {
    fn x_of(&self, vcol: usize, scroll_x: f32) -> f32 {
        self.text.left() + vcol as f32 * self.char_w - scroll_x
    }

    fn y_of(&self, line: usize, scroll_line: f32) -> f32 {
        self.text.top() + (line as f32 - scroll_line) * self.line_h
    }
}

pub fn show(ui: &mut Ui, id: egui::Id, doc: &mut Document, view: &mut ViewState, rc: &RenderContext) -> EditorOutput {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let response = ui.interact(rect, id, Sense::click_and_drag());

    let (row_h, char_w) = ui.ctx().fonts_mut(|f| (f.row_height(&rc.font), f.glyph_width(&rc.font, 'M')));
    let line_h = (row_h + rc.settings.line_padding).round();
    let digits = doc.line_count().to_string().len().max(3);
    let gutter_w = if rc.settings.line_numbers { (digits as f32 + 2.5) * char_w } else { char_w };
    let scrollbar = Rect::from_min_max(Pos2::new(rect.right() - SCROLLBAR_WIDTH, rect.top()), rect.max);
    let minimap = rc.minimap.then(|| {
        Rect::from_min_max(
            Pos2::new(scrollbar.left() - MINIMAP_WIDTH, rect.top()),
            Pos2::new(scrollbar.left(), rect.bottom()),
        )
    });
    let text_right = minimap.map_or(scrollbar.left(), |m| m.left());
    let gutter = Rect::from_min_max(rect.min, Pos2::new(rect.left() + gutter_w, rect.bottom()));
    let text =
        Rect::from_min_max(Pos2::new(gutter.right() + char_w * 0.5, rect.top()), Pos2::new(text_right, rect.bottom()));
    let m = Metrics { line_h, char_w, text, gutter, minimap, scrollbar };

    let visible = ((text.height() / line_h).floor() as usize).max(1);
    doc.viewport_lines = visible.saturating_sub(1).max(1);
    let line_count = doc.line_count();

    // ---- scrolling input ----
    if response.hovered() {
        let delta = ui.input(|i| i.smooth_scroll_delta);
        if delta != Vec2::ZERO {
            view.scroll_line -= delta.y / line_h;
            view.scroll_x = (view.scroll_x - delta.x).max(0.0);
        }
    }
    if view.scroll_to_cursor {
        scroll_to_primary(doc, view, &m, visible);
        view.scroll_to_cursor = false;
        view.center_cursor = false;
    }
    let max_scroll = if rc.settings.scroll_past_end {
        line_count.saturating_sub(1) as f32
    } else {
        line_count.saturating_sub(visible) as f32
    };
    view.scroll_line = view.scroll_line.clamp(0.0, max_scroll.max(0.0));

    // ---- mouse ----
    let clicked = handle_mouse(ui, &response, doc, view, &m, visible);
    view.scroll_line = view.scroll_line.clamp(0.0, max_scroll.max(0.0));

    // ---- highlighting ----
    let first = view.scroll_line.floor() as usize;
    let last = (first + visible + 1).min(line_count.saturating_sub(1));
    let syntax = rc.registry.by_name(&view.syntax).unwrap_or_else(|| rc.registry.plain_text());
    if let Some(line) = doc.take_changed_line() {
        view.highlight.invalidate_from(line);
    }
    let deadline = Some(Instant::now() + HIGHLIGHT_BUDGET);
    let mut done = view.highlight.ensure(doc, rc.registry, syntax, rc.theme_name, last, deadline);
    let minimap_range = minimap.map(|mm| minimap_window(view.scroll_line, visible, line_count, mm.height()));
    if let (true, Some((_, mm_last))) = (done, minimap_range) {
        done = view.highlight.ensure(doc, rc.registry, syntax, rc.theme_name, mm_last, deadline);
    }
    if !done {
        ui.ctx().request_repaint();
    }

    // ---- painting ----
    let painter = ui.painter_at(rect);
    let colors = &rc.colors;
    painter.rect_filled(rect, CornerRadius::ZERO, c32(colors.background));
    let text_painter = painter.with_clip_rect(text);
    let sels = doc.sels.as_slice();
    let vis_start = doc.line_start(first);
    let vis_end = doc.line_start(last + 1);
    let sel_from = sels.partition_point(|s| s.end() < vis_start);
    let visible_sels: Vec<Selection> = sels[sel_from..].iter().take_while(|s| s.start() <= vis_end).copied().collect();

    // Current-line highlight.
    if rc.settings.highlight_line {
        for s in visible_sels.iter().filter(|s| s.is_empty()) {
            let y = m.y_of(doc.line_of(s.head), view.scroll_line);
            let r = Rect::from_min_max(Pos2::new(rect.left(), y), Pos2::new(text_right, y + line_h));
            painter.rect_filled(r, CornerRadius::ZERO, c32(colors.line_highlight));
        }
    }

    // Selections.
    let sel_color = c32(colors.selection);
    for s in visible_sels.iter().filter(|s| !s.is_empty()) {
        let (l0, l1) = (doc.line_of(s.start()), doc.line_of(s.end()));
        for l in l0.max(first)..=l1.min(last) {
            let c0 = if l == l0 { doc.visual_col(s.start()) } else { 0 };
            let c1 = if l == l1 { doc.visual_col(s.end()) } else { doc.visual_col(doc.line_end(l)) + 1 };
            let y = m.y_of(l, view.scroll_line);
            let r = Rect::from_min_max(
                Pos2::new(m.x_of(c0, view.scroll_x), y),
                Pos2::new(m.x_of(c1, view.scroll_x), y + line_h),
            );
            text_painter.rect_filled(r, CornerRadius::same(2), sel_color);
        }
    }

    // Find matches.
    let match_from = rc.find_matches.partition_point(|r| r.1 < vis_start);
    for &(a, b) in rc.find_matches[match_from..].iter().take_while(|r| r.0 <= vis_end) {
        let (l0, l1) = (doc.line_of(a), doc.line_of(b));
        for l in l0.max(first)..=l1.min(last) {
            let c0 = if l == l0 { doc.visual_col(a) } else { 0 };
            let c1 = if l == l1 { doc.visual_col(b) } else { doc.visual_col(doc.line_end(l)) };
            let y = m.y_of(l, view.scroll_line);
            let r = Rect::from_min_max(
                Pos2::new(m.x_of(c0, view.scroll_x), y + 1.0),
                Pos2::new(m.x_of(c1, view.scroll_x), y + line_h - 1.0),
            );
            text_painter.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(1.0, c32(colors.find_highlight)),
                StrokeKind::Inside,
            );
        }
    }

    // Rulers.
    for &col in &rc.settings.rulers {
        let x = m.x_of(col, view.scroll_x);
        text_painter
            .line_segment([Pos2::new(x, text.top()), Pos2::new(x, text.bottom())], Stroke::new(1.0, c32(colors.guide)));
    }

    // Text, whitespace and indent guides.
    let fg = c32(colors.foreground);
    let ws_color = c32(colors.guide);
    let pad = (line_h - row_h) / 2.0;
    for l in first..=last {
        let y = m.y_of(l, view.scroll_line);
        let line = doc.line_text(l);
        paint_indent_guides(&text_painter, &m, view, doc, &line, y, ws_color);
        let spans = view.highlight.line(l);
        paint_line(&text_painter, &m, view.scroll_x, doc.tab_size, &line, spans, fg, &rc.font, y + pad);
        if rc.settings.draw_white_space {
            paint_whitespace(&text_painter, &m, view.scroll_x, doc.tab_size, &line, y, ws_color);
        }
    }

    // Matching brackets around the primary cursor.
    let primary = doc.sels.primary();
    if primary.is_empty() {
        if let Some((a, b)) = matching_bracket(doc, primary.head) {
            for p in [a, b] {
                let l = doc.line_of(p);
                if l < first || l > last {
                    continue;
                }
                let x = m.x_of(doc.visual_col(p), view.scroll_x);
                let y = m.y_of(l, view.scroll_line) + line_h - 2.0;
                text_painter
                    .line_segment([Pos2::new(x, y), Pos2::new(x + char_w, y)], Stroke::new(1.5, c32(colors.caret)));
            }
        }
    }

    // Carets.
    let mut ime_cursor = None;
    for s in &visible_sels {
        let l = doc.line_of(s.head);
        if l < first || l > last {
            continue;
        }
        let x = m.x_of(doc.visual_col(s.head), view.scroll_x);
        let y = m.y_of(l, view.scroll_line);
        let r = Rect::from_min_size(Pos2::new(x - 1.0, y + 1.0), Vec2::new(2.0, line_h - 2.0));
        if rc.focused && rc.caret_visible {
            text_painter.rect_filled(r, CornerRadius::ZERO, c32(colors.caret));
        } else if !rc.focused {
            text_painter.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.0, c32(colors.gutter_foreground)),
                StrokeKind::Inside,
            );
        }
        if s.head == primary.head {
            ime_cursor = Some(r);
        }
    }
    if rc.focused {
        if let Some(cursor_rect) = ime_cursor {
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: IMEPurpose::Normal,
                    rect: text,
                    cursor_rect,
                    should_interrupt_composition: false,
                });
            });
        }
    }

    // Gutter.
    if rc.settings.line_numbers {
        painter.rect_filled(gutter, CornerRadius::ZERO, c32(colors.background));
        let cursor_lines: Vec<usize> = visible_sels.iter().map(|s| doc.line_of(s.head)).collect();
        for l in first..=last {
            let y = m.y_of(l, view.scroll_line) + pad;
            let color = if cursor_lines.contains(&l) { fg } else { c32(colors.gutter_foreground) };
            painter.text(
                Pos2::new(gutter.right() - char_w, y),
                Align2::RIGHT_TOP,
                (l + 1).to_string(),
                rc.font.clone(),
                color,
            );
        }
    }

    if let (Some(mm), Some((mm_first, mm_last))) = (minimap, minimap_range) {
        let show_viewport =
            response.hover_pos().is_some_and(|p| mm.contains(p)) || matches!(view.drag, Some(Drag::Minimap));
        paint_minimap(&painter, mm, doc, view, visible, mm_first, mm_last, colors, show_viewport);
    }
    paint_scrollbar(&painter, &m, view, visible, line_count, colors, response.hovered());

    let command = context_menu(&response);
    EditorOutput { clicked, command }
}

fn scroll_to_primary(doc: &Document, view: &mut ViewState, m: &Metrics, visible: usize) {
    let head = doc.sels.primary().head;
    let line = doc.line_of(head) as f32;
    let vis = visible as f32;
    let far = line < view.scroll_line - vis || line > view.scroll_line + 2.0 * vis;
    if view.center_cursor || far {
        if line < view.scroll_line || line >= view.scroll_line + vis - 1.0 || view.center_cursor {
            view.scroll_line = (line - vis / 2.0).max(0.0);
        }
    } else if line < view.scroll_line {
        view.scroll_line = line;
    } else if line > view.scroll_line + vis - 2.0 {
        view.scroll_line = line - vis + 2.0;
    }
    let x = doc.visual_col(head) as f32 * m.char_w;
    let width = m.text.width();
    if x < view.scroll_x {
        view.scroll_x = (x - 4.0 * m.char_w).max(0.0);
    } else if x > view.scroll_x + width - 2.0 * m.char_w {
        view.scroll_x = x - width + 6.0 * m.char_w;
    }
}

fn hit_test(doc: &Document, view: &ViewState, m: &Metrics, pos: Pos2) -> (usize, usize, usize) {
    let line = (view.scroll_line + (pos.y - m.text.top()) / m.line_h).floor().max(0.0) as usize;
    let line = line.min(doc.line_count().saturating_sub(1));
    let vcol = ((pos.x - m.text.left() + view.scroll_x) / m.char_w).round().max(0.0) as usize;
    (doc.pos_at_visual(line, vcol), line, vcol)
}

/// Handles clicks and drags. Returns true when the editor was clicked.
fn handle_mouse(
    ui: &Ui,
    response: &Response,
    doc: &mut Document,
    view: &mut ViewState,
    m: &Metrics,
    visible: usize,
) -> bool {
    let (pressed, middle_pressed, down, middle_down, pointer, mods) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.button_pressed(egui::PointerButton::Middle),
            i.pointer.primary_down(),
            i.pointer.middle_down(),
            i.pointer.interact_pos(),
            i.modifiers,
        )
    });
    let add_mod = if cfg!(target_os = "macos") { mods.mac_cmd } else { mods.ctrl };
    let mut clicked = false;
    let hovered = response.hovered() || response.is_pointer_button_down_on();

    if let (true, true, Some(p)) = (pressed || middle_pressed, hovered, pointer) {
        if m.scrollbar.contains(p) {
            let thumb = scrollbar_thumb(m, view, visible, doc.line_count());
            let grab = if thumb.contains(p) { p.y - thumb.top() } else { thumb.height() / 2.0 };
            view.drag = Some(Drag::Scrollbar { grab });
        } else if m.minimap.is_some_and(|mm| mm.contains(p)) {
            view.drag = Some(Drag::Minimap);
        } else if p.x >= m.gutter.left() {
            clicked = true;
            let (pos, line, vcol) = hit_test(doc, view, m, p);
            if m.gutter.contains(p) {
                // Clicking a line number selects the line.
                let start = doc.line_start(line);
                let end = doc.line_start(line + 1);
                doc.set_selections(Selections::single(Selection::new(start, end)));
                view.drag = Some(Drag::Select { anchor: start });
            } else if middle_pressed || mods.alt {
                doc.set_selections(Selections::single(Selection::cursor(pos)));
                view.drag = Some(Drag::Column { line, vcol });
            } else if add_mod {
                let base = doc.sels.clone();
                let mut sels = base.clone();
                sels.push(Selection::cursor(pos));
                doc.set_selections(sels);
                view.drag = Some(Drag::AddSelection { anchor: pos, base });
            } else if mods.shift {
                let anchor = doc.sels.primary().anchor;
                doc.set_selections(Selections::single(Selection::new(anchor, pos)));
                view.drag = Some(Drag::Select { anchor });
            } else {
                doc.set_selections(Selections::single(Selection::cursor(pos)));
                view.drag = Some(Drag::Select { anchor: pos });
            }
        }
    }

    // Double and triple clicks select words and lines.
    if response.double_clicked() || response.triple_clicked() {
        if let Some(p) = pointer.filter(|p| m.text.contains(*p)) {
            let (pos, line, _) = hit_test(doc, view, m, p);
            let (a, b) = if response.triple_clicked() {
                (doc.line_start(line), doc.line_start(line + 1))
            } else {
                doc.word_range(pos)
            };
            let sel = Selection::new(a, b);
            if add_mod {
                let mut sels = doc.sels.clone();
                sels.push(sel);
                doc.set_selections(sels);
            } else {
                doc.set_selections(Selections::single(sel));
            }
            view.drag = None;
        }
    }

    let still_down = down || middle_down;
    match (view.drag.clone(), pointer) {
        (Some(drag), Some(p)) if still_down => {
            // Auto-scroll when dragging past the top or bottom edge.
            if matches!(drag, Drag::Select { .. } | Drag::AddSelection { .. } | Drag::Column { .. }) {
                if p.y < m.text.top() {
                    view.scroll_line -= ((m.text.top() - p.y) / m.line_h).min(3.0) * 0.5;
                    ui.ctx().request_repaint();
                } else if p.y > m.text.bottom() {
                    view.scroll_line += ((p.y - m.text.bottom()) / m.line_h).min(3.0) * 0.5;
                    ui.ctx().request_repaint();
                }
            }
            match drag {
                Drag::Select { anchor } => {
                    let (pos, ..) = hit_test(doc, view, m, p);
                    doc.set_selections(Selections::single(Selection::new(anchor, pos)));
                }
                Drag::AddSelection { anchor, base } => {
                    let (pos, ..) = hit_test(doc, view, m, p);
                    let mut sels = base.clone();
                    sels.push(Selection::new(anchor, pos));
                    doc.set_selections(sels);
                }
                Drag::Column { line, vcol } => {
                    let (_, line2, vcol2) = hit_test(doc, view, m, p);
                    let (l0, l1) = (line.min(line2), line.max(line2));
                    let sels: Vec<Selection> = (l0..=l1)
                        .filter(|&l| vcol.min(vcol2) == 0 || doc.visual_col(doc.line_end(l)) >= vcol.min(vcol2))
                        .map(|l| Selection::new(doc.pos_at_visual(l, vcol), doc.pos_at_visual(l, vcol2)))
                        .collect();
                    if !sels.is_empty() {
                        let primary = if line2 >= line { sels.len() - 1 } else { 0 };
                        doc.set_selections(Selections::from_vec(sels, primary));
                    }
                }
                Drag::Minimap => {
                    if let Some(mm) = m.minimap {
                        let (mm_first, _) = minimap_window(view.scroll_line, visible, doc.line_count(), mm.height());
                        let line = mm_first as f32 + (p.y - mm.top()) / MINIMAP_LINE;
                        view.scroll_line = line - visible as f32 / 2.0;
                    }
                }
                Drag::Scrollbar { grab } => {
                    let total = doc.line_count() as f32 + visible as f32;
                    let track = m.scrollbar.height();
                    view.scroll_line = (p.y - grab - m.scrollbar.top()) / track * total;
                }
            }
        }
        (Some(_), _) if !still_down => view.drag = None,
        _ => {}
    }
    clicked
}

fn context_menu(response: &Response) -> Option<String> {
    let mut command = None;
    response.context_menu(|ui| {
        for (label, cmd) in [
            ("Cut", "cut"),
            ("Copy", "copy"),
            ("Paste", "paste"),
            ("Select All", "select_all"),
            ("Toggle Comment", "toggle_comment"),
            ("Upper Case", "upper_case"),
            ("Lower Case", "lower_case"),
        ] {
            if ui.button(label).clicked() {
                command = Some(cmd.to_string());
                ui.close();
            }
        }
    });
    command
}

/// Draws one line's text, colored by its highlight spans, expanding tabs.
#[allow(clippy::too_many_arguments)]
fn paint_line(
    painter: &egui::Painter,
    m: &Metrics,
    scroll_x: f32,
    tab_size: usize,
    line: &str,
    spans: Option<&[Span]>,
    fg: Color32,
    font: &FontId,
    y: f32,
) {
    let chars: Vec<char> = line.chars().collect();
    let plain = [Span {
        start: 0,
        end: chars.len(),
        fg: Color { r: 0, g: 0, b: 0, a: 0 },
        bold: false,
        italic: false,
        underline: false,
    }];
    let (spans, use_fg) = match spans {
        Some(s) if !s.is_empty() => (s, false),
        _ => (&plain[..], true),
    };
    let left_col = (scroll_x / m.char_w).floor() as usize;
    let right_col = left_col + (m.text.width() / m.char_w).ceil() as usize + 1;
    let mut vcol = 0usize;
    let mut idx = 0usize;
    for span in spans {
        let end = span.end.min(chars.len());
        if idx >= end {
            continue;
        }
        let start_vcol = vcol;
        let mut piece = String::with_capacity(end - idx);
        while idx < end {
            let c = chars[idx];
            if c == '\t' {
                let w = tab_size - vcol % tab_size.max(1);
                piece.extend(std::iter::repeat_n(' ', w));
                vcol += w;
            } else {
                piece.push(c);
                vcol += 1;
            }
            idx += 1;
        }
        if vcol < left_col || start_vcol > right_col || piece.trim().is_empty() {
            continue;
        }
        let color = if use_fg { fg } else { c32(span.fg) };
        let x = m.x_of(start_vcol, scroll_x);
        painter.text(Pos2::new(x, y), Align2::LEFT_TOP, piece, font.clone(), color);
        if span.underline {
            let x1 = m.x_of(vcol, scroll_x);
            let uy = y + m.line_h * 0.8;
            painter.line_segment([Pos2::new(x, uy), Pos2::new(x1, uy)], Stroke::new(1.0, color));
        }
    }
}

fn paint_whitespace(
    painter: &egui::Painter,
    m: &Metrics,
    scroll_x: f32,
    tab_size: usize,
    line: &str,
    y: f32,
    color: Color32,
) {
    let mut vcol = 0;
    let cy = y + m.line_h / 2.0;
    for c in line.chars() {
        let x = m.x_of(vcol, scroll_x);
        match c {
            ' ' => {
                painter.circle_filled(Pos2::new(x + m.char_w / 2.0, cy), 1.0, color);
                vcol += 1;
            }
            '\t' => {
                let w = tab_size - vcol % tab_size.max(1);
                let x1 = m.x_of(vcol + w, scroll_x) - 2.0;
                painter.line_segment([Pos2::new(x + 2.0, cy), Pos2::new(x1, cy)], Stroke::new(1.0, color));
                vcol += w;
            }
            _ => vcol += 1,
        }
    }
}

fn paint_indent_guides(
    painter: &egui::Painter,
    m: &Metrics,
    view: &ViewState,
    doc: &Document,
    line: &str,
    y: f32,
    color: Color32,
) {
    let tab = doc.tab_size.max(1);
    let mut indent = 0;
    for c in line.chars() {
        match c {
            ' ' => indent += 1,
            '\t' => indent += tab - indent % tab,
            _ => break,
        }
    }
    if indent == line.chars().count() {
        return; // blank or whitespace-only line
    }
    let mut col = tab;
    while col < indent {
        let x = m.x_of(col, view.scroll_x).round() + 0.5;
        painter.line_segment([Pos2::new(x, y), Pos2::new(x, y + m.line_h)], Stroke::new(1.0, color));
        col += tab;
    }
}

/// First and last line shown in the minimap.
fn minimap_window(scroll_line: f32, visible: usize, line_count: usize, height: f32) -> (usize, usize) {
    let capacity = (height / MINIMAP_LINE) as usize;
    if line_count <= capacity {
        return (0, line_count.saturating_sub(1));
    }
    let scrollable = line_count.saturating_sub(visible).max(1) as f32;
    let frac = (scroll_line / scrollable).clamp(0.0, 1.0);
    let first = ((line_count - capacity) as f32 * frac) as usize;
    (first, (first + capacity).min(line_count - 1))
}

#[allow(clippy::too_many_arguments)]
fn paint_minimap(
    painter: &egui::Painter,
    mm: Rect,
    doc: &Document,
    view: &ViewState,
    visible: usize,
    first: usize,
    last: usize,
    colors: &ThemeColors,
    show_viewport: bool,
) {
    let fg = c32(colors.foreground).gamma_multiply(0.6);
    let painter = painter.with_clip_rect(mm);
    for l in first..=last {
        let y = mm.top() + (l - first) as f32 * MINIMAP_LINE;
        let spans = view.highlight.line(l).unwrap_or(&[]);
        let mut vcol = 0usize;
        let mut run: Option<(usize, usize, Color32)> = None;
        let flush = |run: &mut Option<(usize, usize, Color32)>| {
            if let Some((c0, c1, color)) = run.take() {
                let r = Rect::from_min_size(
                    Pos2::new(mm.left() + 4.0 + c0 as f32 * MINIMAP_CHAR, y),
                    Vec2::new((c1 - c0) as f32 * MINIMAP_CHAR, MINIMAP_LINE * 0.8),
                );
                painter.rect_filled(r, CornerRadius::ZERO, color.gamma_multiply(0.75));
            }
        };
        for (i, c) in doc.rope().line(l).chars().enumerate() {
            if vcol >= MINIMAP_MAX_COLS || c == '\n' {
                break;
            }
            let w = if c == '\t' { doc.tab_size - vcol % doc.tab_size.max(1) } else { 1 };
            if c.is_whitespace() {
                flush(&mut run);
            } else {
                let color = spans.iter().find(|s| i >= s.start && i < s.end).map_or(fg, |s| c32(s.fg));
                match &mut run {
                    Some((_, c1, rc)) if *rc == color => *c1 = vcol + w,
                    _ => {
                        flush(&mut run);
                        run = Some((vcol, vcol + w, color));
                    }
                }
            }
            vcol += w;
        }
        flush(&mut run);
    }
    if !show_viewport {
        return;
    }
    // Visible region indicator, shown while the pointer is over the minimap.
    let top = mm.top() + (view.scroll_line - first as f32) * MINIMAP_LINE;
    let r = Rect::from_min_size(Pos2::new(mm.left(), top), Vec2::new(mm.width(), visible as f32 * MINIMAP_LINE));
    painter.rect_filled(r, CornerRadius::ZERO, c32(colors.foreground).gamma_multiply(0.08));
}

fn scrollbar_thumb(m: &Metrics, view: &ViewState, visible: usize, line_count: usize) -> Rect {
    let total = line_count as f32 + visible as f32;
    let track = m.scrollbar.height();
    let h = (visible as f32 / total * track).max(24.0).min(track);
    let top = m.scrollbar.top() + view.scroll_line / total * track;
    Rect::from_min_size(Pos2::new(m.scrollbar.left() + 2.0, top), Vec2::new(SCROLLBAR_WIDTH - 4.0, h))
}

fn paint_scrollbar(
    painter: &egui::Painter,
    m: &Metrics,
    view: &ViewState,
    visible: usize,
    line_count: usize,
    colors: &ThemeColors,
    hovered: bool,
) {
    if line_count <= visible && view.scroll_line == 0.0 {
        return;
    }
    let thumb = scrollbar_thumb(m, view, visible, line_count);
    let alpha = if hovered || view.drag.is_some() { 0.35 } else { 0.18 };
    painter.rect_filled(thumb, CornerRadius::same(3), c32(colors.foreground).gamma_multiply(alpha));
}

/// The bracket pair enclosing or adjacent to `pos`, if any.
pub fn matching_bracket(doc: &Document, pos: usize) -> Option<(usize, usize)> {
    let pairs = [('(', ')'), ('[', ']'), ('{', '}')];
    let candidates = [pos.checked_sub(1), Some(pos)];
    for p in candidates.into_iter().flatten() {
        let Some(c) = doc.char_at(p) else { continue };
        for &(open, close) in &pairs {
            if c == open {
                let mut depth = 0;
                let end = (p + BRACKET_SCAN_LIMIT).min(doc.len());
                for (i, ch) in doc.rope().slice(p..end).chars().enumerate() {
                    if ch == open {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth == 0 {
                            return Some((p, p + i));
                        }
                    }
                }
            } else if c == close {
                let mut depth = 0;
                let start = p.saturating_sub(BRACKET_SCAN_LIMIT);
                let text: Vec<char> = doc.rope().slice(start..=p).chars().collect();
                for (i, ch) in text.iter().enumerate().rev() {
                    if *ch == close {
                        depth += 1;
                    } else if *ch == open {
                        depth -= 1;
                        if depth == 0 {
                            return Some((start + i, p));
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_brackets_both_ways() {
        let doc = Document::from_text("f(a[1], {b})");
        assert_eq!(matching_bracket(&doc, 1), Some((1, 11)));
        assert_eq!(matching_bracket(&doc, 12), Some((1, 11)));
        assert_eq!(matching_bracket(&doc, 4), Some((3, 5)));
        assert_eq!(matching_bracket(&Document::from_text("abc"), 1), None);
    }

    #[test]
    fn minimap_window_tracks_scroll() {
        assert_eq!(minimap_window(0.0, 40, 100, 1000.0), (0, 99));
        assert_eq!(minimap_window(960.0, 40, 1000, 250.0), (900, 999));
        assert_eq!(minimap_window(480.0, 40, 1000, 250.0), (450, 550));
    }
}
