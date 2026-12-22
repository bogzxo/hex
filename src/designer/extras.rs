//! Smaller designer helpers that need no widget: the hierarchy filter, the distance redlines drawn while Alt is
//! held, the `expects` bindings and `$locale` key scanner, and the per-document view state that is kept between
//! sessions.
//!
//! Everything here is plain data in and out, so the view only draws and routes what these give.

use std::collections::BTreeSet;

use glam::Vec2;
use horizon_core::Rect;

use super::session::TreeRow;

/* The hierarchy filter */

/// Whether a row matches the filter text: every word of the filter is in the component's name or kind, case ignored.
/// An empty filter matches everything.
#[must_use]
pub fn row_matches(row: &TreeRow, filter: &str) -> bool {
    let name = row.name.to_lowercase();
    let kind = row.kind.to_lowercase();
    filter
        .split_whitespace()
        .map(str::to_lowercase)
        .all(|word| name.contains(&word) || kind.contains(&word))
}

/// The rows that match the filter, with the rows they are inside of so a match keeps its place in the hierarchy.
/// Rows keep their order. An empty filter keeps every row.
#[must_use]
pub fn filter_rows(rows: &[TreeRow], filter: &str) -> Vec<TreeRow> {
    if filter.trim().is_empty() {
        return rows.to_vec();
    }
    let mut keep = vec![false; rows.len()];
    for (at, row) in rows.iter().enumerate() {
        if !row_matches(row, filter) {
            continue;
        }
        keep[at] = true;
        // Rows come parents first, so the nearest earlier row one level up is the parent, and so on up
        let mut depth = row.depth;
        for earlier in (0..at).rev() {
            if depth == 0 {
                break;
            }
            if rows[earlier].depth < depth {
                keep[earlier] = true;
                depth = rows[earlier].depth;
            }
        }
    }
    rows.iter().zip(keep).filter(|(_, keep)| *keep).map(|(row, _)| row.clone()).collect()
}

/* Redlines */

/// A measured distance between the selection and what is next to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Redline {
    pub from: Vec2,
    pub to: Vec2,
    /// The length in design pixels.
    pub distance: f32,
}

/// The distances from the sides of `selected` to the nearest sibling edge in each direction, or to the edge of
/// `parent` when no sibling is in the way (the Alt key of the C# designer). All rects are in the same space.
/// A side with nothing past it, or already touching, has no line.
#[must_use]
pub fn redlines(selected: Rect, siblings: &[Rect], parent: Rect) -> Vec<Redline> {
    let mut lines = Vec::with_capacity(4);
    let mid_x = selected.x + selected.width * 0.5;
    let mid_y = selected.y + selected.height * 0.5;
    let overlaps_y = |r: &Rect| r.y < selected.bottom() && r.bottom() > selected.y;
    let overlaps_x = |r: &Rect| r.x < selected.right() && r.right() > selected.x;

    // Left: the sibling edge furthest to the right that is still left of the selection
    let left = siblings
        .iter()
        .filter(|r| overlaps_y(r) && r.right() <= selected.x + 0.01)
        .map(|r| r.right())
        .fold(parent.x, f32::max);
    // Right
    let right = siblings
        .iter()
        .filter(|r| overlaps_y(r) && r.x >= selected.right() - 0.01)
        .map(|r| r.x)
        .fold(parent.right(), f32::min);
    // Above
    let above = siblings
        .iter()
        .filter(|r| overlaps_x(r) && r.bottom() <= selected.y + 0.01)
        .map(|r| r.bottom())
        .fold(parent.y, f32::max);
    // Below
    let below = siblings
        .iter()
        .filter(|r| overlaps_x(r) && r.y >= selected.bottom() - 0.01)
        .map(|r| r.y)
        .fold(parent.bottom(), f32::min);

    let mut push = |from: Vec2, to: Vec2| {
        let distance = from.distance(to);
        if distance >= 0.5 {
            lines.push(Redline { from, to, distance });
        }
    };
    push(Vec2::new(left, mid_y), Vec2::new(selected.x, mid_y));
    push(Vec2::new(selected.right(), mid_y), Vec2::new(right, mid_y));
    push(Vec2::new(mid_x, above), Vec2::new(mid_x, selected.y));
    push(Vec2::new(mid_x, selected.bottom()), Vec2::new(mid_x, below));
    lines
}

/* Bindings and locale keys */

/// One name in an `expects { name: kind }` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expect {
    pub name: String,
    pub kind: String,
    /// 0-based line of the name.
    pub line: usize,
    /// Whether anything other than the `expects` block says the name.
    pub used: bool,
}

/// The names the layout expects from its code-behind (`expects { title: label, count: number }`) and whether the
/// rest of the text uses each. Only the first `expects` block is read.
#[must_use]
pub fn scan_expects(text: &str) -> Vec<Expect> {
    let Some(start) = find_word(text, "expects") else {
        return Vec::new();
    };
    let after = &text[start + "expects".len()..];
    let Some(open) = after.find('{') else {
        return Vec::new();
    };
    let Some(close) = after[open..].find('}') else {
        return Vec::new();
    };
    let body_start = start + "expects".len() + open + 1;
    let body_end = start + "expects".len() + open + close;
    let body = &text[body_start..body_end];

    let mut found = Vec::new();
    let mut offset = body_start;
    for piece in body.split([',', '\n']) {
        let at = offset;
        offset += piece.len() + 1;
        let Some((name, kind)) = piece.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let line = text[..at + piece.find(name).unwrap_or(0)].matches('\n').count();
        found.push(Expect {
            name: name.to_owned(),
            kind: kind.trim().to_owned(),
            line,
            used: false,
        });
    }
    // A name is used when the text says it anywhere but in the block
    for expect in &mut found {
        expect.used = word_count(&text[..start], &expect.name) + word_count(&text[body_end..], &expect.name) > 0;
    }
    found
}

/// Names that a layout binds two ways (`<=> name`) that no `expects` block lists. The names are given once each, in
/// the order they come.
#[must_use]
pub fn unexpected_bindings(text: &str) -> Vec<String> {
    let known: BTreeSet<String> = scan_expects(text).into_iter().map(|e| e.name).collect();
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("<=>") {
        let tail = rest[at + 3..].trim_start();
        let name: String = tail.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if !name.is_empty() && !known.contains(&name) && !out.contains(&name) {
            out.push(name);
        }
        rest = &rest[at + 3..];
    }
    out
}

/// One `$locale.key` in the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleUse {
    /// The key without the `$`.
    pub key: String,
    /// 0-based line.
    pub line: usize,
    /// Byte offset of the `$`.
    pub offset: usize,
}

/// Every `$key` the text says outside comments and strings of other kinds, `$.` relative keys included as written.
#[must_use]
pub fn scan_locale(text: &str) -> Vec<LocaleUse> {
    let bytes = text.as_bytes();
    let mut uses = Vec::new();
    let mut at = 0;
    let mut line = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' => line += 1,
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                continue;
            }
            b'$' => {
                let mut end = at + 1;
                while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'.')) {
                    end += 1;
                }
                // A trailing dot ends a sentence, not the key
                while end > at + 1 && bytes[end - 1] == b'.' && end - 1 > at + 1 {
                    end -= 1;
                }
                if end > at + 1 {
                    uses.push(LocaleUse { key: text[at + 1..end].to_owned(), line, offset: at });
                }
                at = end;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    uses
}

/// The keys of [`scan_locale`] that `known` does not have, once each. Relative keys (`.start`) are not checked.
#[must_use]
pub fn missing_locale_keys(text: &str, known: &BTreeSet<String>) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for used in scan_locale(text) {
        if used.key.starts_with('.') || known.contains(&used.key) || missing.contains(&used.key) {
            continue;
        }
        missing.push(used.key);
    }
    missing
}

/// The text with every use of the `$from` key written as `$to`, and how many were changed. A longer key that only
/// begins the same (`$menu.start_game` for `$menu.start`) is left alone.
#[must_use]
pub fn rename_locale_key(text: &str, from: &str, to: &str) -> (String, usize) {
    let uses = scan_locale(text);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut count = 0;
    for used in uses.iter().filter(|u| u.key == from) {
        out.push_str(&text[last..used.offset + 1]);
        out.push_str(to);
        last = used.offset + 1 + from.len();
        count += 1;
    }
    out.push_str(&text[last..]);
    (out, count)
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn find_word(text: &str, word: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find(word) {
        let start = from + at;
        let end = start + word.len();
        let before = start == 0 || !is_word_byte(bytes[start - 1]);
        let after = end >= bytes.len() || !is_word_byte(bytes[end]);
        if before && after {
            return Some(start);
        }
        from = end;
    }
    None
}

fn word_count(text: &str, word: &str) -> usize {
    let mut count = 0;
    let mut rest = text;
    let mut base = 0;
    while let Some(at) = find_word(rest, word) {
        count += 1;
        base += at + word.len();
        rest = &text[base..];
    }
    count
}

/* View state */

/// How a layout was looked at, kept per document so reopening it finds the canvas as it was left.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewState {
    pub zoom: f32,
    pub pan: Vec2,
    pub grid: u32,
    pub smart_guides: bool,
    /// The backdrop behind the screen: `dark`, `light` or `checker`.
    pub backdrop: String,
    /// Components that cannot be picked on the canvas.
    pub locked: Vec<String>,
    /// Components the canvas does not draw or pick.
    pub hidden: Vec<String>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            zoom: 0.0,
            pan: Vec2::ZERO,
            grid: 0,
            smart_guides: true,
            backdrop: "dark".to_owned(),
            locked: Vec::new(),
            hidden: Vec::new(),
        }
    }
}

impl ViewState {
    /// The state as one `key=value` per line.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!(
            "zoom={}\npan={},{}\ngrid={}\nguides={}\nbackdrop={}\nlocked={}\nhidden={}\n",
            self.zoom,
            self.pan.x,
            self.pan.y,
            self.grid,
            u8::from(self.smart_guides),
            self.backdrop,
            self.locked.join(","),
            self.hidden.join(",")
        )
    }

    /// Reads [`to_text`](Self::to_text) back. A line that is not understood keeps the default for it, so a file written
    /// by another version never fails to load. Values are kept in range.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let mut state = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "zoom" => {
                    if let Ok(zoom) = value.parse::<f32>()
                        && zoom.is_finite()
                    {
                        // 0 is the fitted view
                        state.zoom = if zoom <= 0.0 { 0.0 } else { zoom.clamp(0.05, 32.0) };
                    }
                }
                "pan" => {
                    if let Some((x, y)) = value.split_once(',')
                        && let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>())
                        && x.is_finite()
                        && y.is_finite()
                    {
                        state.pan = Vec2::new(x.clamp(-1e6, 1e6), y.clamp(-1e6, 1e6));
                    }
                }
                "grid" => {
                    if let Ok(grid) = value.parse::<u32>() {
                        state.grid = grid.min(512);
                    }
                }
                "guides" => state.smart_guides = value != "0",
                "backdrop" if matches!(value, "dark" | "light" | "checker") => value.clone_into(&mut state.backdrop),
                "hidden" => {
                    state.hidden = value.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned).collect();
                }
                "locked" => {
                    state.locked = value.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned).collect();
                }
                _ => {}
            }
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, kind: &str, depth: usize) -> TreeRow {
        TreeRow { name: name.into(), kind: kind.into(), depth, has_children: false }
    }

    #[test]
    fn filter_keeps_the_parents_of_a_match() {
        let rows = vec![row("root", "panel", 0), row("a", "stack", 1), row("title", "label", 2), row("b", "button", 1)];
        let kept: Vec<String> = filter_rows(&rows, "label").into_iter().map(|r| r.name).collect();
        assert_eq!(kept, ["root", "a", "title"]);
        assert_eq!(filter_rows(&rows, "").len(), 4);
        assert_eq!(filter_rows(&rows, "TITLE lab").len(), 3);
        assert!(filter_rows(&rows, "nothing").is_empty());
    }

    #[test]
    fn redlines_reach_siblings_and_the_parent() {
        let parent = Rect::new(0.0, 0.0, 200.0, 100.0);
        let selected = Rect::new(50.0, 40.0, 40.0, 20.0);
        let sibling = Rect::new(0.0, 40.0, 30.0, 20.0);
        let lines = redlines(selected, &[sibling], parent);
        let distances: Vec<f32> = lines.iter().map(|l| l.distance).collect();
        // Left to the sibling's right edge, right to the parent, up and down to the parent
        assert_eq!(distances, [20.0, 110.0, 40.0, 40.0]);
    }

    #[test]
    fn redlines_skip_touching_sides() {
        let parent = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert!(redlines(parent, &[], parent).is_empty());
    }

    #[test]
    fn expects_are_read_with_their_use() {
        let text = "layout;\nexpects {\n  title: label,\n  count: number\n}\npanel { text: title }\n";
        let found = scan_expects(text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].name.as_str(), found[0].kind.as_str(), found[0].line), ("title", "label", 2));
        assert!(found[0].used);
        assert!(!found[1].used);
        assert!(scan_expects("panel {}").is_empty());
    }

    #[test]
    fn two_way_bindings_not_expected_are_found() {
        let text = "expects { a: text }\ninput { value <=> a }\ninput { value <=> b }\n";
        assert_eq!(unexpected_bindings(text), ["b"]);
    }

    #[test]
    fn locale_keys_are_found_and_renamed() {
        let text = "label { text: $menu.start }\n// $menu.old\nlabel { text: $menu.start_game }\n";
        let uses = scan_locale(text);
        assert_eq!(uses.iter().map(|u| u.key.as_str()).collect::<Vec<_>>(), ["menu.start", "menu.start_game"]);
        assert_eq!(uses[1].line, 2);
        let (renamed, count) = rename_locale_key(text, "menu.start", "menu.play");
        assert_eq!(count, 1);
        assert!(renamed.contains("$menu.play }"));
        assert!(renamed.contains("$menu.start_game"));
        let known: BTreeSet<String> = ["menu.start".to_owned()].into();
        assert_eq!(missing_locale_keys(text, &known), ["menu.start_game"]);
    }

    #[test]
    fn view_state_round_trips_and_survives_noise() {
        let state = ViewState {
            zoom: 2.5,
            pan: Vec2::new(-10.0, 4.5),
            grid: 8,
            smart_guides: false,
            backdrop: "checker".into(),
            locked: vec!["a".into(), "b".into()],
            hidden: vec!["c".into()],
        };
        assert_eq!(ViewState::from_text(&state.to_text()), state);
        let rough = ViewState::from_text("zoom=nan\ngrid=-3\nbackdrop=plaid\nnonsense\npan=1\n");
        assert_eq!(rough, ViewState::default());
        assert_eq!(ViewState::from_text("zoom=9999").zoom, 32.0);
    }
}
