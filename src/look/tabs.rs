//! The tabs of a row: flat, as high as the row, with a line below the one in front.

use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::Theme;
use horizon_ui::lists::{TabFace, TabShown};

use super::files::kind_of;
use super::parts::{self, bold};
use super::{Icon, Look, State, corner, height, icon, line, space, text};

/// Tabs of files. The icon of a tab is the name of its file, for its kind.
pub const FILES: TabFace = TabFace { height: height::HEAD, gap: 0.0, width: file_width, close: file_close, paint: paint_file };

/// Tabs that are only a word.
pub const WORDS: TabFace = TabFace { height: height::HEAD, gap: space::GAP, width: word_width, close: |_| Rect::ZERO, paint: paint_word };

/// Where a tab is closed, and what a file that isn't saved has a dot in.
const CLOSE: f32 = icon::USUAL + space::TIGHT;

fn file_width(font: &Font, tab: &TabShown<'_>) -> f32 {
    let name = font.measure(tab.label, text::NAME).x.ceil();
    space::EDGE + icon::USUAL + space::INNER + name + space::NEAR + CLOSE + space::NEAR
}

fn file_close(tab: Rect) -> Rect {
    Rect::new(tab.right() - space::NEAR - CLOSE, tab.center().y - CLOSE * 0.5, CLOSE, CLOSE)
}

fn paint_file(canvas: &mut Canvas, font: &Font, t: &Theme, tab: &TabShown<'_>) {
    let area = tab.area;
    let ink = if tab.is_active || tab.is_hovered { t.ink() } else { t.quiet() };
    let (kind, _) = kind_of(tab.icon.as_ref());
    let sign = Rect::new(area.x + space::EDGE, area.y, icon::USUAL, area.height);
    let color = kind.color(t);
    kind.paint(canvas, sign, icon::USUAL, if tab.is_active || tab.is_hovered { color } else { color.with_alpha(color.a * 0.8) });
    let (x, close) = (sign.right() + space::INNER, file_close(area));
    let name = Rect::new(x, area.y, (close.x - space::NEAR - x).max(0.0), area.height);
    // The next file takes this tab over.
    let slanted = tab.is_slanted.then(|| font.slanted());
    parts::word(canvas, slanted.as_ref().unwrap_or(font), name, tab.label, text::NAME, ink);
    let shows_cross = tab.is_closable && (tab.is_close_hovered || !tab.is_unsaved && (tab.is_active || tab.is_hovered));
    if shows_cross {
        if tab.is_close_hovered {
            canvas.rounded_rect(close, corner::FIELD, t.filled());
        }
        parts::sign(canvas, close, Icon::Close, icon::USUAL, if tab.is_close_hovered { t.ink() } else { t.quiet() });
    } else if tab.is_unsaved {
        parts::dot(canvas, t, close.center());
    }
    if tab.is_active {
        canvas.fill_rect(Rect::new(area.x, area.bottom() - line::MARK, area.width, line::MARK), t.accent.with_alpha(1.0));
    }
}

fn word_width(_: &Font, tab: &TabShown<'_>) -> f32 {
    parts::tab_width(tab.label)
}

fn paint_word(canvas: &mut Canvas, font: &Font, t: &Theme, tab: &TabShown<'_>) {
    parts::tab(canvas, font, t, tab.area, tab.label, tab.is_active, true, State::over(tab.is_hovered));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_tab_is_as_wide_as_one_that_is_not() {
        let font = Font::ui();
        let shown = |is_active| TabShown {
            area: Rect::ZERO,
            label: "Gate.hor",
            icon: "Gate.hor",
            is_active,
            is_closable: true,
            is_disabled: false,
            is_slanted: false,
            is_unsaved: false,
            is_hovered: false,
            is_close_hovered: false,
        };
        for face in [FILES, WORDS] {
            assert_eq!((face.width)(&font, &shown(true)), (face.width)(&font, &shown(false)));
            let room = (face.width)(&font, &shown(true));
            let area = Rect::new(0.0, 0.0, room, face.height);
            let close = (face.close)(area);
            assert!(close.is_empty() || area.contains(close.min()) && area.contains(close.max()), "{close:?}");
        }
        assert!(bold().measure("Gate.hor", text::NAME).x <= (WORDS.width)(&font, &shown(true)));
    }
}
