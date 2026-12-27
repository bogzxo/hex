//! The Problems panel: what is wrong in the code, by its file, with filters and with what repairs it.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glam::Vec2;
use horizon::ui::controls::ListRow;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use crate::bridge::{AppAction, DiagnosticItem, Severity};
use crate::tools::Tools;
use crate::tools::explain::Explanation;
use crate::tools::output::count_diagnostics;

const ROW_H: f32 = ListRow::HEIGHT;
const HEADER_H: f32 = 28.0;
const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const PAD_X: f32 = 8.0;
const WARN_COLOR: Color = Color {
    r: 0.95,
    g: 0.72,
    b: 0.25,
    a: 1.0,
};
const INFO_COLOR: Color = Color {
    r: 90.0 / 255.0,
    g: 170.0 / 255.0,
    b: 1.0,
    a: 1.0,
};

// ===========================================================================
// Problems Panel Widget (diagnostics grouped by file, severity, line, copy)
// ===========================================================================

#[derive(Debug, Clone)]
enum ProblemRow {
    FileHeader {
        path: PathBuf,
        name: String,
        errors: usize,
        warnings: usize,
        perf: usize,
        expanded: bool,
    },
    /// The problem at `index` of the panel's items.
    Item {
        index: usize,
        show_file: bool,
    },
    Empty(&'static str),
}

/// Which filter pill a problem is under.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Error,
    Warning,
    /// Performance diagnostics of any non-error severity, information and hints.
    Perf,
}

impl Category {
    fn of(item: &DiagnosticItem) -> Self {
        match item.severity {
            Severity::Error => Self::Error,
            Severity::Warning if !item.is_perf() => Self::Warning,
            _ => Self::Perf,
        }
    }
}

/// Interactive Problems panel widget showing merged LSP + build/task diagnostics.
pub struct ProblemsPanel {
    items: Arc<[DiagnosticItem]>,
    /// `(errors, warnings, performance and information)` of `items`.
    totals: (usize, usize, usize),
    /// The three filter pills' labels, written when the items change and never while painting.
    filter_labels: [String; 3],
    /// The rows as last built; none when the items, a filter or a fold changed since.
    rows: RefCell<Option<Rc<Vec<ProblemRow>>>>,
    show_errors: bool,
    show_warnings: bool,
    /// Performance diagnostics, information and hints.
    show_perf: bool,
    group_by_file: bool,
    collapsed_files: HashSet<PathBuf>,
    selected_index: Option<usize>,
    scroll_y: f32,
    hover_row: Option<usize>,
    hover_btn: Option<usize>,
    clear_requested: bool,
    app_actions: Vec<AppAction>,
    /// What is known about the problem at the same index of `items` (`N2`).
    explanations: Vec<Option<Explanation>>,
    /// The compiler's own words show first.
    raw_first: bool,
    /// The problems switched to the other of the two texts.
    flipped: HashSet<usize>,
    fix_requested: Option<DiagnosticItem>,
}

impl Default for ProblemsPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ProblemsPanel {
    pub fn new() -> Self {
        Self {
            items: Vec::new().into(),
            totals: (0, 0, 0),
            filter_labels: filter_labels((0, 0, 0)),
            rows: RefCell::new(None),
            show_errors: true,
            show_warnings: true,
            show_perf: true,
            group_by_file: true,
            collapsed_files: HashSet::new(),
            selected_index: None,
            scroll_y: 0.0,
            hover_row: None,
            hover_btn: None,
            clear_requested: false,
            app_actions: Vec::new(),
            explanations: Vec::new(),
            raw_first: false,
            flipped: HashSet::new(),
            fix_requested: None,
        }
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        self.set_diagnostics(tools.all_diagnostics());
    }

    pub fn set_diagnostics(&mut self, items: impl Into<Arc<[DiagnosticItem]>>) {
        self.items = items.into();
        self.totals = (0, 0, 0);
        for item in self.items.iter() {
            match Category::of(item) {
                Category::Error => self.totals.0 += 1,
                Category::Warning => self.totals.1 += 1,
                Category::Perf => self.totals.2 += 1,
            }
        }
        self.filter_labels = filter_labels(self.totals);
        self.rows.take();
        self.explanations.clear();
        self.flipped.clear();
    }

    /// Plain-English explanations for the problems just given to [`Self::set_diagnostics`], in
    /// their order. A row with one shows it, and offers its fix and the raw message.
    pub fn set_explanations(&mut self, explanations: Vec<Option<Explanation>>, raw_first: bool) {
        self.explanations = explanations;
        self.raw_first = raw_first;
    }

    /// The problem whose "Fix it" was pressed since the last call.
    pub fn take_fix_request(&mut self) -> Option<DiagnosticItem> {
        self.fix_requested.take()
    }

    fn explanation(&self, index: usize) -> Option<&Explanation> {
        self.explanations.get(index).and_then(Option::as_ref)
    }

    /// Whether the row of `index` shows the plain explanation rather than the raw message.
    fn shows_plain(&self, index: usize) -> bool {
        self.explanation(index).is_some() && self.raw_first == self.flipped.contains(&index)
    }

    /// The "Fix it" button and the button that switches the text, of an explained row.
    fn row_buttons(row: Rect) -> (Rect, Rect) {
        let switch = Rect::new(
            row.x + row.width - 172.0,
            row.y + 2.0,
            104.0,
            row.height - 4.0,
        );
        let fix = Rect::new(switch.x - 56.0, switch.y, 52.0, switch.height);
        (fix, switch)
    }

    pub fn take_clear_requested(&mut self) -> bool {
        std::mem::take(&mut self.clear_requested)
    }

    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.app_actions)
    }

    pub fn counts(&self) -> (usize, usize) {
        count_diagnostics(&self.items)
    }

    pub fn formatted_copy_text(&self) -> String {
        let mut out = String::new();
        for (i, d) in self.filtered_items().iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let sev = d.severity.label();
            out.push_str(&format!(
                "{}:{}:{}: {}: {}",
                d.path.display(),
                d.line + 1,
                d.column + 1,
                sev,
                d.message
            ));
        }
        out
    }

    fn shows(&self, item: &DiagnosticItem) -> bool {
        match Category::of(item) {
            Category::Error => self.show_errors,
            Category::Warning => self.show_warnings,
            Category::Perf => self.show_perf,
        }
    }

    fn filtered_items(&self) -> Vec<&DiagnosticItem> {
        self.items.iter().filter(|d| self.shows(d)).collect()
    }

    fn rows(&self) -> Rc<Vec<ProblemRow>> {
        let mut rows = self.rows.borrow_mut();
        Rc::clone(rows.get_or_insert_with(|| Rc::new(self.build_rows())))
    }

    fn build_rows(&self) -> Vec<ProblemRow> {
        let filtered: Vec<usize> = (0..self.items.len())
            .filter(|&index| self.shows(&self.items[index]))
            .collect();
        if filtered.is_empty() {
            return vec![ProblemRow::Empty(if self.items.is_empty() {
                "No problems have been detected."
            } else {
                "No problems match the active severity filter."
            })];
        }
        let mut rows = Vec::with_capacity(filtered.len());
        if self.group_by_file {
            let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
            for index in filtered {
                by_file
                    .entry(self.items[index].path.as_path())
                    .or_default()
                    .push(index);
            }
            for (path, group) in by_file {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let of = |category| {
                    let group = group.iter();
                    group
                        .filter(|index| Category::of(&self.items[**index]) == category)
                        .count()
                };
                let expanded = !self.collapsed_files.contains(path);
                rows.push(ProblemRow::FileHeader {
                    path: path.to_path_buf(),
                    name,
                    errors: of(Category::Error),
                    warnings: of(Category::Warning),
                    perf: of(Category::Perf),
                    expanded,
                });
                if expanded {
                    rows.extend(group.into_iter().map(|index| ProblemRow::Item {
                        index,
                        show_file: false,
                    }));
                }
            }
        } else {
            rows.extend(filtered.into_iter().map(|index| ProblemRow::Item {
                index,
                show_file: true,
            }));
        }
        rows
    }

    /// `(errors, warnings, performance and information)`, as the filter pills count them.
    fn category_counts(&self) -> (usize, usize, usize) {
        self.totals
    }

    /// The toolbar's buttons: where each is, its label and whether it is on.
    fn toolbar_rects(&self, bounds: Rect) -> [(Rect, &str, bool); 6] {
        let [errors, warnings, perf] = &self.filter_labels;
        let grouping = if self.group_by_file {
            "Grouped"
        } else {
            "Flat"
        };
        let specs = [
            (errors.as_str(), self.show_errors),
            (warnings.as_str(), self.show_warnings),
            (perf.as_str(), self.show_perf),
            (grouping, self.group_by_file),
            ("Copy", false),
            ("Clear", false),
        ];
        let mut x = bounds.x + PAD_X;
        let y = bounds.y + 4.0;
        let h = HEADER_H - 8.0;
        specs.map(|(label, active)| {
            let w = label.chars().count() as f32 * 6.8 + 14.0;
            let rect = Rect::new(x, y, w, h);
            x += w + 4.0;
            (rect, label, active)
        })
    }

    fn list_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + HEADER_H,
            bounds.width,
            (bounds.height - HEADER_H).max(0.0),
        )
    }
}

/// The severity filters' labels for `(errors, warnings, performance and information)` counts.
fn filter_labels((errors, warnings, perf): (usize, usize, usize)) -> [String; 3] {
    [
        format!("Errors ({errors})"),
        format!("Warnings ({warnings})"),
        format!("\u{26a1} Perf / Info ({perf})"),
    ]
}

/// Which of `count` rows of [`ROW_H`] are in a list of `height` scrolled down by `scroll`.
fn visible_rows(scroll: f32, height: f32, count: usize) -> std::ops::Range<usize> {
    let first = (scroll / ROW_H).max(0.0) as usize;
    let last = ((scroll + height) / ROW_H).max(0.0) as usize;
    first.min(count)..last.saturating_add(1).min(count)
}

impl Widget for ProblemsPanel {
    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(240.0), available.y.max(120.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);

        let bar = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        ctx.canvas.fill_rect(bar, ctx.theme.surface);
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + HEADER_H - 1.0, bounds.width, 1.0),
            ctx.theme.border,
        );

        let (errors, warnings, perf) = self.category_counts();
        let counts = [errors, warnings, perf];
        for (i, (rect, label, active)) in self.toolbar_rects(bounds).iter().enumerate() {
            let hovered = self.hover_btn == Some(i);
            let nothing = counts.get(i) == Some(&0);
            // A filter that is on is neutral with a border, never an accent fill.
            if hovered || (*active && !nothing) {
                ctx.canvas.rounded_rect(*rect, 3.0, ctx.theme.hover);
            }
            if *active && !nothing {
                ctx.canvas.stroke_rect(*rect, 3.0, 1.0, ctx.theme.border);
            }
            let fg = if nothing || (i < counts.len() && !*active) {
                ctx.theme.muted
            } else {
                match i {
                    0 => ctx.theme.danger,
                    1 => WARN_COLOR,
                    2 => INFO_COLOR,
                    3 => ctx.theme.text,
                    _ => ctx.theme.muted,
                }
            };
            let sz = ctx.font.measure(label, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(
                    rect.x + (rect.width - sz.x) * 0.5,
                    rect.y + (rect.height - sz.y) * 0.5,
                ),
                SMALL_PX,
                fg,
            );
        }

        let rows = self.rows();
        let list = Self::list_rect(bounds);
        ctx.canvas.clipped(list, |c| {
            for idx in visible_rows(self.scroll_y, list.height, rows.len()) {
                let row = &rows[idx];
                let y = list.y - self.scroll_y + idx as f32 * ROW_H;
                let rect = Rect::new(list.x, y, list.width, ROW_H);
                // The "no problems" line is a message, not a row to pick.
                let selectable = !matches!(row, ProblemRow::Empty(_));
                let selected = selectable && self.selected_index == Some(idx);
                let hovered = selectable && self.hover_row == Some(idx);
                ListRow::paint_state(c, ctx.theme, rect, selected, hovered);

                match row {
                    ProblemRow::Empty(msg) => {
                        c.text(
                            ctx.font,
                            msg,
                            Vec2::new(rect.x + PAD_X, rect.y + 4.0),
                            FONT_PX,
                            ctx.theme.muted,
                        );
                    }
                    ProblemRow::FileHeader {
                        name,
                        errors,
                        warnings,
                        perf,
                        expanded,
                        ..
                    } => {
                        let chev = if *expanded { "v" } else { ">" };
                        c.text(
                            ctx.font,
                            chev,
                            Vec2::new(rect.x + 6.0, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                        c.text(
                            ctx.font,
                            name,
                            Vec2::new(rect.x + 18.0, rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                        let mut badge = format!("{errors}E {warnings}W");
                        if *perf > 0 {
                            badge.push_str(&format!(" {perf}\u{26a1}"));
                        }
                        let bsz = ctx.font.measure(&badge, SMALL_PX);
                        c.text(
                            ctx.font,
                            &badge,
                            Vec2::new(rect.x + rect.width - bsz.x - PAD_X, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    ProblemRow::Item { index, show_file } => {
                        let item = &self.items[*index];
                        let indent = if *show_file { 10.0 } else { 22.0 };
                        let (glyph, sev_color) = match item.severity {
                            Severity::Error => ("E", ctx.theme.danger),
                            Severity::Warning if item.is_perf() => ("\u{26a1}", WARN_COLOR),
                            Severity::Warning => ("W", WARN_COLOR),
                            Severity::Info | Severity::Hint if item.is_perf() => {
                                ("\u{26a1}", INFO_COLOR)
                            }
                            Severity::Info => ("I", INFO_COLOR),
                            Severity::Hint => ("H", ctx.theme.muted),
                        };
                        c.text(
                            ctx.font,
                            glyph,
                            Vec2::new(rect.x + indent, rect.y + 3.0),
                            SMALL_PX,
                            sev_color,
                        );
                        let message = match self.explanation(*index) {
                            Some(found) if self.shows_plain(*index) => found.plain.as_str(),
                            _ => item.message.as_str(),
                        };
                        let text = if *show_file {
                            let fname = item
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("file");
                            Cow::Owned(format!("{message}  [{fname}]"))
                        } else {
                            Cow::Borrowed(message)
                        };
                        c.text(
                            ctx.font,
                            &text,
                            Vec2::new(rect.x + indent + 14.0, rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                        let loc = format!("{}:{}", item.line + 1, item.column + 1);
                        let lsz = ctx.font.measure(&loc, SMALL_PX);
                        c.text(
                            ctx.font,
                            &loc,
                            Vec2::new(rect.x + rect.width - lsz.x - PAD_X, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                        if let Some(found) = self.explanation(*index)
                            && (self.selected_index == Some(idx) || self.hover_row == Some(idx))
                        {
                            let (fix, switch) = Self::row_buttons(rect);
                            let label = if self.shows_plain(*index) {
                                "Raw message"
                            } else {
                                "Explain"
                            };
                            let buttons = [
                                found.fix.is_some().then_some((fix, "Fix it")),
                                Some((switch, label)),
                            ];
                            for (button, label) in buttons.into_iter().flatten() {
                                c.rounded_rect(button, 3.0, ctx.theme.surface);
                                c.stroke_rect(button, 3.0, 1.0, ctx.theme.border);
                                let size = ctx.font.measure(label, SMALL_PX);
                                c.text(
                                    ctx.font,
                                    label,
                                    Vec2::new(
                                        button.x + (button.width - size.x) * 0.5,
                                        button.y + (button.height - size.y) * 0.5,
                                    ),
                                    SMALL_PX,
                                    ctx.theme.text,
                                );
                            }
                        }
                    }
                }
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let list = Self::list_rect(ctx.bounds);
        let btns = self.toolbar_rects(ctx.bounds).map(|(rect, ..)| rect);
        let rows = self.rows();

        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let before = (self.hover_btn, self.hover_row);
                self.hover_btn = btns.iter().position(|r| r.contains(*pos));
                if list.contains(*pos) {
                    let idx = ((pos.y - list.y + self.scroll_y) / ROW_H).floor() as isize;
                    self.hover_row = usize::try_from(idx).ok().filter(|&i| {
                        rows.get(i)
                            .is_some_and(|row| !matches!(row, ProblemRow::Empty(_)))
                    });
                } else {
                    self.hover_row = None;
                }
                if (self.hover_btn, self.hover_row) != before {
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if list.contains(event.mouse) => {
                let max_scroll = (rows.len() as f32 * ROW_H - list.height).max(0.0);
                let delta = scroll.pixels(Vec2::new(list.width, list.height)).y;
                self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                let pos = ptr.position;
                if !ctx.bounds.contains(pos) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                if let Some(bi) = btns.iter().position(|r| r.contains(pos)) {
                    match bi {
                        0 => self.show_errors = !self.show_errors,
                        1 => self.show_warnings = !self.show_warnings,
                        2 => self.show_perf = !self.show_perf,
                        3 => self.group_by_file = !self.group_by_file,
                        4 => {
                            let text = self.formatted_copy_text();
                            if !text.is_empty() {
                                ctx.copy_text(text);
                            }
                        }
                        5 => self.clear_requested = true,
                        _ => {}
                    }
                    self.rows.take();
                    ctx.redraw();
                    return;
                }
                if !list.contains(pos) {
                    return;
                }
                let idx = ((pos.y - list.y + self.scroll_y) / ROW_H).floor() as isize;
                if idx < 0
                    || rows
                        .get(idx as usize)
                        .is_none_or(|row| matches!(row, ProblemRow::Empty(_)))
                {
                    return;
                }
                self.selected_index = Some(idx as usize);
                if let ProblemRow::Item { index, .. } = rows[idx as usize]
                    && let Some(found) = self.explanation(index)
                {
                    let row = Rect::new(
                        list.x,
                        list.y - self.scroll_y + idx as f32 * ROW_H,
                        list.width,
                        ROW_H,
                    );
                    let (fix, switch) = Self::row_buttons(row);
                    if found.fix.is_some() && fix.contains(pos) {
                        self.fix_requested = Some(self.items[index].clone());
                        ctx.redraw();
                        return;
                    }
                    if switch.contains(pos) {
                        if !self.flipped.remove(&index) {
                            self.flipped.insert(index);
                        }
                        ctx.redraw();
                        return;
                    }
                }
                match &rows[idx as usize] {
                    ProblemRow::FileHeader { path, .. } => {
                        if !self.collapsed_files.remove(path) {
                            self.collapsed_files.insert(path.clone());
                        }
                        self.rows.take();
                    }
                    ProblemRow::Item { index, .. } => {
                        let item = &self.items[*index];
                        self.app_actions.push(AppAction::OpenFileAt {
                            path: item.path.clone(),
                            line: item.line,
                            column: item.column,
                        });
                    }
                    ProblemRow::Empty(_) => {}
                }
                ctx.redraw();
            }
            _ => {}
        }
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        if self.hover_btn.is_some() || self.hover_row.is_some() {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_panel_lists_information_under_its_own_filter() {
        let item = |message: &str, severity| DiagnosticItem {
            length: 0,
            path: PathBuf::from("scripts/go.hor"),
            line: 0,
            column: 0,
            message: message.to_owned(),
            severity,
            source: String::new(),
        };
        let mut panel = ProblemsPanel::new();
        panel.set_diagnostics(vec![
            item("unknown name (R001)", Severity::Error),
            item("unused (T021)", Severity::Warning),
            item("serial par map (P005)", Severity::Warning),
            item("boxed access (P001)", Severity::Info),
        ]);
        assert_eq!(panel.category_counts(), (1, 1, 2));
        assert_eq!(panel.counts(), (1, 2));
        assert_eq!(panel.filtered_items().len(), 4);
        panel.show_perf = false;
        assert_eq!(panel.filtered_items().len(), 2);
    }
}
