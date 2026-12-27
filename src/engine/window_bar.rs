//! The row at the top of the workspace when it has a window of its own. It takes the place of the title bar and the toolbar.

use glam::vec2;

use super::*;

const TALL: f32 = 30.0;
const ICON_BUTTON: f32 = 32.0;
const GAP: f32 = 6.0;

/// What the row is told by its window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WindowBar {
    pub(crate) height: f32,
    /// Room at the left for the mark, and at the right for the buttons of the window.
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) project: String,
    /// The keys that search for a file and those that dock the window, as they are now.
    pub(crate) search_keys: String,
    pub(crate) dock_keys: String,
    /// The file and the line at which the debugger holds the game.
    pub(crate) stopped: Option<String>,
}

fn with_keys(text: &str, keys: &str) -> String {
    if keys.is_empty() { text.to_owned() } else { format!("{text} ({keys})") }
}

impl EngineWorkspaceView {
    /// The workspace is in a window of its own from now on, or in the first one again. `true` when that is news.
    pub(crate) fn set_own_window(&mut self, bar: Option<WindowBar>) -> bool {
        let is_news = self.own_window != bar;
        self.own_window = bar;
        is_news
    }

    /// Where a breakpoint has stopped the game, as the window says it.
    #[cfg(test)]
    pub(crate) fn stop_shown(&self) -> Option<&str> {
        self.own_window.as_ref()?.stopped.as_deref()
    }

    /// Where the panes start.
    pub(super) fn head(&self) -> f32 {
        self.own_window.as_ref().map_or(TOOLBAR, |bar| bar.height)
    }

    /// What lies free in the row moves the window, so it isn't the workspace's.
    pub(super) fn is_of_the_workspace(&self, bounds: Rect, point: Vec2) -> bool {
        let Some(bar) = &self.own_window else { return true };
        let below = point.y >= bounds.y + bar.height;
        let of_the_window = point.x >= bounds.right() - bar.right;
        let has_a_list = self.popup.is_some() || self.edit.is_some() || self.kind_dialog.is_some() || self.drag.is_some();
        below || !of_the_window && (has_a_list || self.hit(point).is_some())
    }

    pub(super) fn paint_window_bar(&self, ctx: &mut Paint<'_>, bounds: Rect, bar: &WindowBar, hits: &mut Vec<Region>) {
        let y = bounds.y + ((bar.height - TALL) * 0.5).round();
        let over = |rect: Rect| self.hover.is_some_and(|point| rect.contains(point));
        let toggle = |on: bool| if on { Button::On } else { Button::Quiet };
        let wide = |ctx: &Paint<'_>, text: &str| (ctx.font.measure(text, 13.0).x + 24.0).ceil();

        // From the right: back into the first window, and the game for others.
        let mut right = bounds.right() - bar.right - 8.0;
        let dock = Rect::new(right - wide(ctx, "Dock") - 19.0, y, wide(ctx, "Dock") + 19.0, TALL);
        icon_button(ctx, dock, Some(("sign-in", "\u{21a9}")), "Dock", Button::Secondary, over(dock));
        hits.push(Region::new(dock, Hit::Toolbar("engine:dock"), with_keys("Dock back into Hex", &bar.dock_keys)));
        right = dock.x - GAP;
        let publish = Rect::new(right - wide(ctx, "Publish..."), y, wide(ctx, "Publish..."), TALL);
        tool_button(ctx, publish, "Publish...", Button::Secondary, over(publish));
        hits.push(Region::new(publish, Hit::Toolbar("engine:publish_game"), "Publish Game"));
        right = publish.x - GAP;

        // The game is in the middle of the window, as far as there is room for that.
        let keys: [(&str, &str, &str, &str, Button); 5] = [
            ("debug-start", "\u{25b6}", "engine:run", "Play the scene that is open (F5)", Button::Go),
            if self.running && self.paused {
                ("debug-continue", "\u{25b6}", "engine:pause", "Resume (F8)", Button::On)
            } else {
                ("debug-pause", "\u{23f8}", "engine:pause", "Pause (F8)", Button::Quiet)
            },
            ("debug-step-back", "\u{21b6}", "engine:back", "Step back (,)", Button::Quiet),
            ("debug-step-over", "\u{21b7}", "engine:step", "Step one tick (.)", Button::Quiet),
            ("debug-stop", "\u{25a0}", "engine:stop", "Stop the game (F5)", Button::Stop),
        ];
        let group = keys.len() as f32 * (ICON_BUTTON + 2.0) - 2.0;
        let middle = (bounds.x + (bounds.width - group) * 0.5).round();
        let mut x = middle.min(right - group - ICON_BUTTON - 12.0);
        let game = x;
        for (name, fallback, action, hint, look) in keys {
            let rect = Rect::new(x, y, ICON_BUTTON, TALL);
            let off = self.running == (action == "engine:run");
            icon_button(ctx, rect, Some((name, fallback)), "", if off { Button::Faint } else { look }, over(rect) && !off);
            let hint = match (off, self.running) {
                (false, _) => hint.to_owned(),
                (true, true) => "The game runs already".to_owned(),
                (true, false) => format!("{hint}: start the game first"),
            };
            hits.push(Region::new(rect, Hit::Toolbar(action), hint));
            x += ICON_BUTTON + 2.0;
        }
        let gear = Rect::new(x, y, ICON_BUTTON, TALL);
        icon_button(ctx, gear, Some(("settings-gear", "\u{2699}")), "", Button::Quiet, over(gear));
        hits.push(Region::new(gear, Hit::Toolbar("engine:script_runs"), "How scripts run, and how far back in time the game can go"));
        x = gear.right() + GAP;

        // Beside it what belongs to the game that runs, or the scene that the whole game starts with.
        let first = self.play_first_label();
        let of_the_game = [
            (first.as_deref().unwrap_or_default(), Hit::Toolbar("engine:run_game"), "Play the game from the scene it starts with", Button::Quiet),
            ("Save Snapshot", Hit::Toolbar("engine:save_state"), "Keep the game as it is now, to load it again later", Button::Quiet),
            ("Load Snapshot", Hit::StatesMenu, "The snapshots of the game that were saved", toggle(matches!(self.popup, Some(Popup::States)))),
            ("Eject", Hit::Toolbar("eject"), "Eject or return to the editor camera", toggle(self.eject)),
            ("Keep Changes", Hit::Toolbar("keep"), "Keep authored changes made during preview", toggle(self.play_keep)),
        ];
        for (text, hit, hint, look) in of_the_game {
            let starts = hit == Hit::Toolbar("engine:run_game");
            if text.is_empty() || starts == self.running {
                continue;
            }
            let rect = Rect::new(x, y, wide(ctx, text), TALL);
            if rect.right() > right {
                break;
            }
            tool_button(ctx, rect, text, look, over(rect));
            hits.push(Region::new(rect, hit, hint));
            x = rect.right() + 2.0;
        }
        self.paint_search(ctx, Rect::new(x + GAP, y, (right - x - GAP).max(0.0), TALL), bar, hits);

        // From the left: the project, the scene that is open and how it is shown.
        let room = game - GAP;
        let mut x = bounds.x + bar.left;
        let name = ctx.font.measure(&bar.project, 13.0).x.ceil();
        if !bar.project.is_empty() && x + name + 160.0 <= room {
            label(ctx.canvas, ctx.font, &bar.project, x, y + TALL * 0.5 - 8.0, ctx.theme.text);
            x += name + 12.0;
        }
        let title = self.scene_title();
        let scene = Rect::new(x, y, wide(ctx, &title).min(260.0).min((room - x).max(0.0)), TALL);
        let own_menu = matches!(self.popup, Some(Popup::Samples | Popup::Pipeline | Popup::States));
        let look = if self.popup.is_some() && !own_menu { Button::On } else { Button::Secondary };
        tool_button(ctx, scene, &title, look, over(scene));
        hits.push(Region::new(scene, Hit::SceneMenu, "Switch scene or prefab"));
        x = scene.right() + GAP;
        let shows_scene = self.document.is_some() && !self.editors.is_in_front();
        let render = if self.is_3d() {
            ("3D detail ⌄".to_owned(), Hit::View3D(viewport3d::Chip::Detail), self.shows_detail_3d(), DETAIL_HINT)
        } else {
            let preset = self.document.as_ref().and_then(pipeline::label);
            let is_open = matches!(self.popup, Some(Popup::Pipeline));
            (format!("{} ⌄", preset.unwrap_or("Rendering")), Hit::PipelineMenu, is_open, PIPELINE_HINT)
        };
        let samples = matches!(self.popup, Some(Popup::Samples));
        let rest = [
            (shows_scene, render.0.as_str(), render.1, render.2, render.3),
            (true, "Save", Hit::Toolbar("save"), false, "Save scene or prefab"),
            (true, "Samples ⌄", Hit::SamplesMenu, samples, "Open a bundled sample game"),
        ];
        for (is_there, text, hit, on, hint) in rest {
            let rect = Rect::new(x, y, wide(ctx, text), TALL);
            if !is_there || rect.right() > room {
                continue;
            }
            tool_button(ctx, rect, text, toggle(on), over(rect));
            hits.push(Region::new(rect, hit, hint));
            x = rect.right() + 2.0;
        }
    }

    /// Over the scene while the debugger holds the game: where that is, and how it goes on.
    pub(super) fn paint_stopped(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) {
        const PAD: f32 = 12.0;
        let Some(place) = self.own_window.as_ref().and_then(|bar| bar.stopped.as_deref()) else { return };
        let (warning, floating, line) = (ctx.theme.warning(), ctx.theme.floating(), ctx.theme.hairline_strong());
        ctx.canvas.stroke_rect(view, 0.0, 2.0, warning);
        let says = format!("Stopped in {place}");
        let wide = |text: &str| (ctx.font.measure(text, 13.0).x + 24.0).ceil();
        let buttons = [("Show the Line", "engine:show_stop", "Open the line in the window with the code", Button::Quiet), ("Continue", "engine:continue", "Let the game go on (F5)", Button::Go)];
        let text = ctx.font.measure(&says, 13.0).x.ceil() + 18.0;
        let width = PAD + text + PAD + buttons.iter().map(|(name, ..)| wide(name) + 6.0).sum::<f32>();
        let rect = Rect::new((view.center().x - width * 0.5).round().max(view.x + 8.0), view.bottom() - 58.0, width.min(view.width - 16.0), 42.0);
        ctx.canvas.rounded_rect(rect, 8.0, floating);
        ctx.canvas.stroke_rect(rect, 8.0, 1.0, line);
        ctx.canvas.rounded_rect(Rect::new(rect.x + PAD, rect.center().y - 4.0, 8.0, 8.0), 4.0, warning);
        let ink = ctx.theme.text;
        ctx.canvas.clipped(rect, |canvas| label(canvas, ctx.font, &says, rect.x + PAD + 16.0, rect.center().y - 8.0, ink));
        // Whatever of the scene is under it isn't pressed.
        hits.push(Region::new(rect, Hit::Note, ""));
        let mut x = rect.x + PAD + text + PAD;
        for (name, action, hint, look) in buttons {
            let button = Rect::new(x, rect.y + 6.0, (ctx.font.measure(name, 13.0).x + 24.0).ceil(), 30.0);
            tool_button(ctx, button, name, look, self.hover.is_some_and(|point| button.contains(point)));
            hits.push(Region::new(button, Hit::Toolbar(action), hint));
            x = button.right() + 6.0;
        }
    }

    /// The field that opens the search for a file, at the right end of the room there is.
    fn paint_search(&self, ctx: &mut Paint<'_>, room: Rect, bar: &WindowBar, hits: &mut Vec<Region>) {
        const LEAST: f32 = 130.0;
        const MOST: f32 = 250.0;
        if room.width < LEAST {
            return;
        }
        let width = room.width.min(MOST);
        let rect = Rect::new(room.right() - width, room.y, width, room.height);
        let is_over = self.hover.is_some_and(|point| rect.contains(point));
        let theme = ctx.theme;
        ctx.canvas.rounded_rect(rect, 5.0, if is_over { theme.hover } else { theme.sunken() });
        ctx.canvas.stroke_rect(rect, 5.0, 1.0, theme.hairline());
        let ink = theme.readable_muted();
        icon(ctx.canvas, ctx.font, Rect::new(rect.x + 8.0, rect.y, 16.0, rect.height), "search", "\u{1f50d}", ink);
        let keys = ctx.font.measure(&bar.search_keys, 12.0).x;
        let text = Rect::new(rect.x + 30.0, rect.y, (rect.width - 30.0 - keys - 18.0).max(0.0), rect.height);
        let says = if bar.project.is_empty() { "Search".to_owned() } else { format!("Search {}", bar.project) };
        let line = rect.center().y - 8.0;
        ctx.canvas.clipped(text, |canvas| label(canvas, ctx.font, &says, text.x, line, ink));
        if rect.width >= 180.0 {
            ctx.canvas.text(ctx.font, &bar.search_keys, vec2(rect.right() - 10.0 - keys, line + 1.0), 12.0, ink);
        }
        hits.push(Region::new(rect, Hit::Toolbar("engine:search"), with_keys("Search for a file or a scene", &bar.search_keys)));
    }
}
