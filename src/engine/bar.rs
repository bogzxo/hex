//! The row at the top of the workspace: the files that are open, the game in the middle, and what belongs to the whole project.
//!
//! In the first window it lies below the title bar. In a window of its own it takes the place of that bar, with the mark at its left
//! and the buttons of the window at its right, and what lies free in it moves the window.

use glam::vec2;

use super::*;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, control, corner, height, icon, space, text};

/// How long the name of a file gets before it is cut.
const LONGEST: f32 = 200.0;
/// The cross at the end of a tab, or the dot in its place.
const END: f32 = 20.0;

/// What the row is told by its window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WindowBar {
    pub(crate) height: f32,
    /// Room at the left for the mark, and at the right for the buttons of the window.
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) project: String,
}

/// What Hex knows and the row says: the keys that do what it has, and where the debugger holds the game.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Told {
    /// The file and the line.
    pub(crate) stopped: Option<String>,
    pub(crate) play: String,
    pub(crate) pause: String,
    pub(crate) save: String,
    pub(crate) search: String,
    pub(crate) dock: String,
}

/// A scene, a prefab or another file that is open here.
#[derive(Clone, Debug, PartialEq)]
struct OpenFile {
    path: PathBuf,
    name: String,
    is_unsaved: bool,
    is_shown: bool,
}

/// One button of the game.
struct Piece<'a> {
    face: Face<'a>,
    weight: Variant,
    hit: Hit,
    hint: String,
}

fn with_keys(text: &str, keys: &str) -> String {
    if keys.is_empty() { text.to_owned() } else { format!("{text} ({keys})") }
}

/// Minutes and seconds of the game, which has sixty ticks in a second.
fn clock(tick: u64) -> String {
    let seconds = tick / 60;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// How long ago a file was written, in words, as long as that means something.
fn ago(written: SystemTime, now: SystemTime) -> Option<String> {
    let seconds = now.duration_since(written).unwrap_or_default().as_secs();
    match seconds {
        0..60 => Some("Saved just now".into()),
        60..3600 => Some(format!("Saved {} min ago", seconds / 60)),
        3600..86400 => Some(format!("Saved {} h ago", seconds / 3600)),
        _ => None,
    }
}

/// As wide as the text is with the widest digits, so that a clock doesn't push what stands beside it.
fn steady_width(font: &Font, said: &str) -> f32 {
    let widest: String = said.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    font.measure(&widest, text::NAME).x.max(font.measure(said, text::NAME).x).ceil()
}

/// Which of the tabs fit, so that the shown one is among them.
fn fitting(widths: &[f32], shown: Option<usize>, room: f32) -> std::ops::Range<usize> {
    let fits = |from: usize| {
        let mut used = 0.0;
        from + widths[from..].iter().take_while(|wide| { used += **wide; used <= room }).count()
    };
    let shown = shown.unwrap_or(0);
    let first = (0..widths.len()).find(|&from| from >= shown || fits(from) > shown).unwrap_or(0);
    first..fits(first)
}

impl EngineWorkspaceView {
    /// Does what a button of the bar, a tab or a plate is for. Gives back what is none.
    pub(super) fn press_bar(&mut self, hit: Hit, bounds: Rect, ctx: &mut EventCtx) -> Option<Hit> {
        match hit {
            Hit::Toolbar(action) => match action {
                // Shown disabled until a game runs.
                "engine:pause" | "engine:step" | "engine:back" | "eject" if !self.running => {}
                "save" => {
                    self.save_aside();
                }
                "engine:save_state" => self.save_state(ctx),
                "zoom" => self.viewport.reset(self.layout(bounds).view),
                "overlays" => {
                    self.popup = match self.popup {
                        Some(Popup::Overlays) => None,
                        _ => Some(Popup::Overlays),
                    };
                }
                "grid" => self.viewport.grid = !self.viewport.grid,
                "colliders" => self.viewport.colliders = !self.viewport.colliders,
                "hitboxes" => self.viewport.hitboxes = !self.viewport.hitboxes,
                "cameras" => self.viewport.cameras = !self.viewport.cameras,
                "gizmos" => self.viewport.gizmos = !self.viewport.gizmos,
                "drawings" => self.viewport.drawings = !self.viewport.drawings,
                "snap" => {
                    self.viewport.snap = match self.viewport.snap {
                        Some(1.0) => Some(8.0),
                        Some(8.0) => Some(16.0),
                        Some(16.0) => Some(32.0),
                        Some(_) => None,
                        None => Some(1.0),
                    }
                }
                "refused" => {
                    let place = self.refused.as_ref().map(|(_, why)| (why.path.clone(), Some((why.line, why.column))));
                    self.files_to_open.extend(place);
                }
                "eject" => {
                    self.eject = !self.eject;
                    ctx.emit(Action::Custom(
                        if self.eject {
                            "engine:eject"
                        } else {
                            "engine:return"
                        }
                        .into(),
                    ));
                }
                "keep" => {
                    let before = self.play_keep;
                    self.play_keep = true;
                    if !self.save_aside() {
                        self.play_keep = before;
                    }
                }
                _ => ctx.emit(Action::Custom(action.to_owned())),
            },
            Hit::SceneMenu => {
                self.popup = match self.popup {
                    Some(Popup::Scenes) => None,
                    _ => Some(Popup::Scenes),
                };
            }
            Hit::StatesMenu => {
                self.popup = match self.popup {
                    Some(Popup::States) => None,
                    _ => Some(Popup::States),
                };
            }
            Hit::State(at, what) => self.press_state(at, what, ctx),
            Hit::PlayMenu => {
                let is_open = matches!(self.popup, Some(Popup::Play | Popup::States));
                self.popup = (!is_open).then_some(Popup::Play);
            }
            Hit::FileTab(path) => {
                self.popup = None;
                self.show_open_file(path);
            }
            Hit::CloseFile(path) => self.close_file(path),
            Hit::CloseNow(path, save) => {
                self.popup = None;
                self.close_now(&path, save);
            }
            Hit::PipelineMenu => {
                self.popup = match self.popup {
                    Some(Popup::Pipeline) => None,
                    _ => Some(Popup::Pipeline),
                };
            }
            Hit::Preset(word) => {
                self.set_preset(word);
                self.popup = None;
            }
            Hit::OpenSample(slug) => {
                self.popup = None;
                ctx.emit(Action::Custom(format!("engine:open_sample:{slug}")));
            }
            Hit::Scene(i) => {
                if let Some(path) = self.scenes.get(i).cloned() {
                    if let Some(parent) = self.prefab_target.take() {
                        self.spawn_asset(path, parent, Vec2::ZERO);
                    } else {
                        self.load(path);
                    }
                }
                self.popup = None;
            }
            Hit::OpenAsText(path) => self.files_to_open.push((path, None)),
            Hit::NewFile { prefab, solid } => {
                self.create_document(prefab, solid);
                self.popup = None;
            }
            other => return Some(other),
        }
        None
    }

    /// The workspace is in a window of its own from now on, or in the first one again. `true` when that is news.
    pub(crate) fn set_own_window(&mut self, bar: Option<WindowBar>) -> bool {
        let is_news = self.own_window != bar;
        self.own_window = bar;
        is_news
    }

    /// `true` when that is news.
    pub(crate) fn tell(&mut self, told: Told) -> bool {
        let is_news = self.told != told;
        self.told = told;
        is_news
    }

    /// Where a breakpoint has stopped the game, as the window says it.
    #[cfg(test)]
    pub(crate) fn stop_shown(&self) -> Option<&str> {
        self.told.stopped.as_deref()
    }

    /// Where the panes start.
    pub(super) fn head(&self) -> f32 {
        self.own_window.as_ref().map_or(height::BAR, |bar| bar.height)
    }

    /// What lies free in the row moves the window, so it isn't the workspace's.
    pub(super) fn is_of_the_workspace(&self, bounds: Rect, point: Vec2) -> bool {
        let Some(bar) = &self.own_window else { return true };
        let below = point.y >= bounds.y + bar.height;
        let of_the_window = point.x >= bounds.right() - bar.right;
        let has_a_list = self.popup.is_some() || self.edit.is_some() || self.drag.is_some();
        below || !of_the_window && (has_a_list || self.hit(point).is_some())
    }

    /// The files that are open, in the order in which they were opened.
    fn open_files(&self) -> Vec<OpenFile> {
        let shown = if self.is_preview() { &self.play_document } else { &self.document };
        let front = self.editors.front_path();
        // Those of another project stay open behind this one and aren't its files. Changes are seen wherever they are.
        let is_here = |document: &&Document| self.root.as_deref().is_none_or(|root| document.path.starts_with(root)) || document.dirty();
        let documents = shown.iter().chain(self.open_documents.values().filter(is_here));
        let mut open: Vec<(PathBuf, bool)> = documents.map(|document| (document.path.clone(), document.dirty())).collect();
        open.extend(self.editors.open());
        open.sort();
        let mut order = self.order.borrow_mut();
        order.retain(|path| open.iter().any(|(open, _)| open == path));
        for (path, _) in &open {
            if !order.contains(path) {
                order.push(path.clone());
            }
        }
        let shown = front.or_else(|| shown.as_ref().map(|document| document.path.clone()));
        let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let files = order.iter().map(|path| {
            let is_alone = open.iter().filter(|(other, _)| other.file_name() == path.file_name()).count() < 2;
            OpenFile {
                name: if is_alone { name(path) } else { self.short_path(path) },
                is_unsaved: open.iter().any(|(open, unsaved)| open == path && *unsaved),
                is_shown: shown.as_ref() == Some(path),
                path: path.clone(),
            }
        });
        files.collect()
    }

    pub(super) fn paint_bar(&self, ctx: &mut Paint<'_>, bounds: Rect, hits: &mut Vec<Region>) {
        let own = self.own_window.as_ref();
        let high = self.head();
        if own.is_none() {
            ctx.canvas.fill_rect(Rect::new(bounds.x, bounds.y, bounds.width, high), ctx.theme.bar());
        }
        let row = Rect::new(bounds.x, bounds.y + ((high - height::BUTTON) * 0.5).round(), bounds.width, height::BUTTON);
        let left = row.x + own.map_or(space::GAP + space::HAIR, |bar| bar.left);
        let mut right = row.right() - own.map_or(space::GAP + space::HAIR, |bar| bar.right + space::INNER);

        // From the right: back into the first window, and the game for others.
        let mut at_the_right = |ctx: &mut Paint<'_>, face: Face<'_>, action: &'static str, hint: String, hits: &mut Vec<Region>| {
            let wide = parts::button_width(ctx.font, face, Variant::Secondary);
            let area = Rect::new(right - wide, row.y, wide, row.height);
            parts::button(ctx.canvas, ctx.font, ctx.theme, area, face, Variant::Secondary, self.over(area));
            hits.push(Region::new(area, Hit::Toolbar(action), hint));
            right = area.x - space::NEAR;
        };
        if own.is_some() {
            let hint = with_keys("Dock back into the first window", &self.told.dock);
            at_the_right(ctx, Face::text("Dock").with_icon(Icon::DOCK), "engine:dock", hint, hits);
        }
        at_the_right(ctx, Face::text("Publish..."), "engine:publish_game", "Make a game of it that others can play".into(), hits);

        let middle = self.paint_game(ctx, Rect::new(left, row.y, (right - left).max(0.0), row.height), bounds.center().x, hits);
        self.paint_files(ctx, Rect::new(left, row.y, (middle.x - space::GAP - left).max(0.0), row.height), hits);
        let from = middle.right() + space::GAP;
        let mut rest = Rect::new(from, row.y, (right - space::NEAR - from).max(0.0), row.height);
        if let Some(bar) = own {
            rest.width -= self.paint_search(ctx, rest, bar, hits);
        }
        self.paint_saved(ctx, rest, hits);
    }

    fn over(&self, area: Rect) -> State {
        State::over(self.hover.is_some_and(|point| area.contains(point)))
    }

    /// What can be done with the game now, around `middle` as far as `room` allows it. Nothing stands there that can't be used.
    fn paint_game(&self, ctx: &mut Paint<'_>, room: Rect, middle: f32, hits: &mut Vec<Region>) -> Rect {
        let toolbar = |action: &'static str| Hit::Toolbar(action);
        let piece = |face: Face<'static>, weight, hit, hint: String| Piece { face, weight, hit, hint };
        let keys = &self.told;
        let stopped = self.told.stopped.as_deref();
        let time = self.play.history.map(|history| clock(history.tick)).unwrap_or_default();
        let t = ctx.theme;
        let mut pieces = Vec::with_capacity(6);
        let mut says = None;
        if !self.running {
            let play = Face { keys: &keys.play, ..Face::text("Play").with_icon(Icon::PLAY) };
            pieces.push(Piece { face: play, weight: Variant::Go, hit: toolbar("engine:run"), hint: with_keys("Play the scene that is open", &keys.play) });
            pieces.push(piece(Face::text("").that_opens(), Variant::Go, Hit::PlayMenu, "Other ways to play".into()));
        } else {
            let is_held = stopped.is_some() || self.paused;
            says = Some(match (stopped, is_held) {
                (Some(place), _) => (format!("Paused at {place}"), t.held()),
                (None, true) => (format!("Paused {time}"), t.held()),
                (None, false) => (format!("Running {time}"), t.go()),
            });
            if is_held {
                let (action, keys) = if stopped.is_some() { ("engine:continue", &keys.play) } else { ("engine:pause", &keys.pause) };
                let face = Face { keys, ..Face::text("Continue").with_icon(Icon::CONTINUE) };
                pieces.push(Piece { face, weight: Variant::Go, hit: toolbar(action), hint: with_keys("Let the game go on", keys) });
                if stopped.is_none() {
                    pieces.push(piece(Face::icon(Icon::BACK), Variant::Secondary, toolbar("engine:back"), "One tick back (,)".into()));
                    pieces.push(piece(Face::icon(Icon::STEP), Variant::Secondary, toolbar("engine:step"), "One tick on (.)".into()));
                }
            } else {
                pieces.push(piece(Face::icon(Icon::PAUSE), Variant::Secondary, toolbar("engine:pause"), with_keys("Pause", &keys.pause)));
            }
            pieces.push(piece(Face::icon(Icon::STOP), Variant::Secondary, toolbar("engine:stop"), with_keys("Stop the game", &keys.play)));
            // A 3D game doesn't take the editor's camera, so the button would do nothing there.
            if !self.is_3d() {
                let weight = if self.eject { Variant::Chosen } else { Variant::Ghost };
                let hint = if self.eject { "Back to the camera of the game" } else { "Leave the camera of the game and fly through the scene" };
                pieces.push(piece(Face::text("Fly Around"), weight, toolbar("eject"), hint.into()));
            }
            pieces.push(piece(Face::icon(Icon::MORE), Variant::Ghost, Hit::PlayMenu, "Snapshots, and what stays of this run".into()));
        }
        let width = |piece: &Piece<'_>| parts::button_width(ctx.font, piece.face, piece.weight);
        let total = |pieces: &[Piece<'_>]| pieces.iter().map(|piece| width(piece) + space::TIGHT).sum::<f32>() - space::TIGHT;
        let words = says.as_ref().map_or(0.0, |(said, _)| steady_width(ctx.font, said) + space::GAP);
        // The file that is open keeps some room, and what the game does now is worth more than how it is looked at.
        let least = LONGEST * 0.6;
        if words + total(&pieces) + least > room.width {
            pieces.retain(|piece| piece.hit != Hit::Toolbar("eject"));
        }
        let has_words = words + total(&pieces) + least <= room.width;
        let wide = total(&pieces) + if has_words { words } else { 0.0 };
        let x = (middle - wide * 0.5).min(room.right() - wide).max(room.x).round();
        let whole = Rect::new(x, room.y, wide, room.height);
        let mut x = x;
        if let Some((said, ink)) = says.filter(|_| has_words) {
            let area = Rect::new(x, room.y, words - space::GAP, room.height);
            parts::word_at_end(ctx.canvas, ctx.font, area, &said, text::NAME, ink);
            if stopped.is_some() {
                hits.push(Region::new(area, toolbar("engine:show_stop"), "Show the line in the code"));
            }
            x += words;
        }
        for piece in pieces {
            let area = Rect::new(x, room.y, parts::button_width(ctx.font, piece.face, piece.weight), room.height);
            // The two halves of Play belong together.
            let is_open = matches!(self.popup, Some(Popup::Play | Popup::States)) && piece.hit == Hit::PlayMenu;
            let weight = if is_open && piece.weight == Variant::Ghost { Variant::Chosen } else { piece.weight };
            parts::button(ctx.canvas, ctx.font, ctx.theme, area, piece.face, weight, self.over(area));
            hits.push(Region::new(area, piece.hit, piece.hint));
            x = area.right() + space::TIGHT;
        }
        whole
    }

    /// The open files as tabs, and at their end the button for more of them.
    fn paint_files(&self, ctx: &mut Paint<'_>, room: Rect, hits: &mut Vec<Region>) {
        let files = self.open_files();
        let t = ctx.theme;
        let pad = space::GAP + space::HAIR;
        let around = pad + icon::USUAL + space::INNER + END + space::TIGHT;
        let widths: Vec<f32> =
            files.iter().map(|file| ctx.font.measure(&file.name, text::NAME).x.min(LONGEST).ceil() + around + space::HAIR).collect();
        let tabs = (room.width - height::BUTTON - space::HAIR).max(0.0);
        let shown = files.iter().position(|file| file.is_shown);
        let mut seen = fitting(&widths, shown, tabs);
        if seen.is_empty() && !files.is_empty() && tabs >= around {
            seen = seen.start..seen.start + 1;
        }
        let mut x = room.x;
        for (file, wide) in files.into_iter().zip(widths).skip(seen.start).take(seen.len()) {
            let area = Rect::new(x, room.y, (wide - space::HAIR).min(tabs), room.height);
            let state = self.over(area);
            if file.is_shown || state == State::Over {
                ctx.canvas.rounded_rect(area, corner::BUTTON, if file.is_shown { t.filled() } else { t.card() });
            }
            let kind = Rect::new(area.x + pad, area.y, icon::USUAL, area.height);
            parts::sign(ctx.canvas, kind, sign_of(&file.path), icon::USUAL, if file.is_shown { t.ink() } else { t.quiet() });
            let end = Rect::new(area.right() - END - space::TIGHT, area.y, END, area.height);
            let name = Rect::new(kind.right() + space::INNER, area.y, (end.x - kind.right() - space::INNER).max(0.0), area.height);
            let ink = if file.is_shown || state == State::Over { t.ink() } else { t.quiet() };
            parts::word(ctx.canvas, ctx.font, name, &file.name, text::NAME, ink);
            let mut hint = self.short_path(&file.path);
            if file.is_unsaved {
                hint.push_str(", not saved");
            }
            hits.push(Region::new(area, Hit::FileTab(file.path.clone()), hint));
            if state == State::Over {
                let ink = if self.over(end) == State::Over { t.ink() } else { t.quiet() };
                parts::sign(ctx.canvas, end, Icon::CLOSE, icon::USUAL, ink);
                hits.push(Region::new(end, Hit::CloseFile(file.path), "Close"));
            } else if file.is_unsaved {
                ctx.canvas.circle(vec2(end.center().x, end.center().y), control::DOT * 1.75, t.accent);
            }
            x = area.right() + space::HAIR;
        }
        let more = Rect::new(x, room.y, height::BUTTON, room.height);
        if more.right() <= room.right() + space::GAP {
            let weight = if matches!(self.popup, Some(Popup::Scenes)) { Variant::Chosen } else { Variant::Ghost };
            parts::button(ctx.canvas, ctx.font, t, more, Face::icon(Icon::ADD), weight, self.over(more));
            hits.push(Region::new(more, Hit::SceneMenu, "Open or make a scene or a prefab"));
        }
    }

    /// Whether the file that is shown is on the disk as it is here.
    fn paint_saved(&self, ctx: &mut Paint<'_>, room: Rect, hits: &mut Vec<Region>) {
        let file = self.editors.front_path().or_else(|| self.shown_path());
        let Some(path) = file.filter(|_| !self.running) else { return };
        if self.is_unsaved(&path) {
            let face = Face { keys: &self.told.save, ..Face::text("Save") };
            let wide = parts::button_width(ctx.font, face, Variant::Ghost);
            if wide <= room.width {
                let area = Rect::new(room.right() - wide, room.y, wide, room.height);
                parts::button(ctx.canvas, ctx.font, ctx.theme, area, face, Variant::Ghost, self.over(area));
                hits.push(Region::new(area, Hit::Toolbar("save"), with_keys("Write it into its file", &self.told.save)));
            }
            return;
        }
        let written = self.files_seen.1.get(&path).and_then(|seen| seen.0);
        let Some(said) = written.and_then(|written| ago(written, SystemTime::now())) else { return };
        if ctx.font.measure(&said, text::NAME).x <= room.width {
            parts::word_at_end(ctx.canvas, ctx.font, room, &said, text::NAME, ctx.theme.quiet());
        }
    }

    /// The field that opens the search for a file, at the right end of the room there is. Answers with how much of it that took.
    fn paint_search(&self, ctx: &mut Paint<'_>, room: Rect, bar: &WindowBar, hits: &mut Vec<Region>) -> f32 {
        const LEAST: f32 = 130.0;
        const MOST: f32 = 250.0;
        if room.width < LEAST {
            return 0.0;
        }
        let t = ctx.theme;
        let area = Rect::new(room.right() - room.width.min(MOST), room.y, room.width.min(MOST), room.height);
        parts::field(ctx.canvas, t, area, true, self.over(area));
        let find = Rect::new(area.x + space::INNER, area.y, icon::USUAL, area.height);
        parts::sign(ctx.canvas, find, Icon::SEARCH, icon::USUAL, t.quiet());
        let mut said = Rect::new(find.right() + space::INNER, area.y, (area.right() - find.right() - space::INNER * 2.0).max(0.0), area.height);
        let keys = ctx.font.measure(&self.told.search, text::SMALL).x;
        if said.width - keys > LEAST * 0.6 {
            parts::word_at_end(ctx.canvas, ctx.font, said, &self.told.search, text::SMALL, t.quiet());
            said.width -= keys + space::INNER;
        }
        let says = if bar.project.is_empty() { "Search".to_owned() } else { format!("Search {}", bar.project) };
        parts::word(ctx.canvas, ctx.font, said, &says, text::NAME, t.quiet());
        hits.push(Region::new(area, Hit::Toolbar("engine:search"), with_keys("Search for a file or a scene", &self.told.search)));
        area.width + space::GAP
    }

    /// The color of the line around the view while a game runs, so that nobody edits a running game by mistake.
    pub(super) fn paint_edge(&self, ctx: &mut Paint<'_>, view: Rect) {
        if !self.running {
            return;
        }
        let is_held = self.paused || self.told.stopped.is_some();
        let ink = if is_held { ctx.theme.held() } else { ctx.theme.go() };
        ctx.canvas.stroke_rect(view, 0.0, horizon_ui::look::line::MARK, ink);
    }

    /// What the arrow beside Play has, and the three dots beside a running game.
    pub(super) fn play_menu(&self) -> Vec<(String, Hit)> {
        let mut menu = Vec::new();
        if self.running {
            menu.push(("Save Snapshot".into(), Hit::Toolbar("engine:save_state")));
            menu.push(("Load Snapshot...".into(), Hit::StatesMenu));
            menu.push(("Keep the Changes of This Run".into(), Hit::Toolbar("keep")));
        } else if let Some(first) = self.play_first_label() {
            menu.push((first, Hit::Toolbar("engine:run_game")));
        }
        menu.push(("How Scripts Run...".into(), Hit::Toolbar("engine:script_runs")));
        menu
    }

    /// What is asked when a file with changes is to be closed.
    pub(super) fn closing_menu(&self, path: &Path) -> Vec<(String, Hit)> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        vec![
            heading(&format!("{name} has changes that aren't saved")),
            ("Save and Close".into(), Hit::CloseNow(path.to_owned(), true)),
            ("Close without Saving".into(), Hit::CloseNow(path.to_owned(), false)),
        ]
    }

    /// Shows a file that is open.
    pub(super) fn show_open_file(&mut self, path: PathBuf) {
        if self.editors.is_open(&path) {
            self.open_editor(&path, |_| Err("It isn't open any more.".into()));
        } else {
            self.load(path);
        }
    }

    /// Closes a file, or asks what becomes of its changes.
    pub(super) fn close_file(&mut self, path: PathBuf) {
        if self.is_unsaved(&path) {
            self.popup = Some(Popup::Closing(path));
        } else {
            self.close_now(&path, false);
        }
    }

    /// Closes a file. With `save` its changes are written first, and it stays open if that fails.
    pub(super) fn close_now(&mut self, path: &Path, save: bool) {
        let is_shown = self.document.as_ref().is_some_and(|document| document.path == path);
        if self.running && is_shown {
            self.push_console("Stop the game before closing the scene it runs.".into(), true);
            return;
        }
        if save && !self.save_open_file(path) {
            return;
        }
        if self.editors.is_open(path) {
            self.editors.close(path);
            return;
        }
        // The one beside it takes its place.
        let next = is_shown.then(|| {
            let order = self.order.borrow();
            let at = order.iter().position(|open| open == path)?;
            let beside = order[at + 1..].iter().chain(order[..at].iter().rev());
            beside.into_iter().find(|open| self.open_documents.contains_key(*open)).cloned()
        });
        match next {
            None => {
                self.open_documents.remove(path);
            }
            Some(Some(next)) => {
                self.load(next);
                self.open_documents.remove(path);
            }
            Some(None) => {
                self.document = None;
                self.forget_pictures();
                self.result(Ok(()));
            }
        }
        self.files_seen.1.remove(path);
    }
}

/// The icon of a file by what it is.
fn sign_of(path: &Path) -> Icon {
    match Category::path(path) {
        Some(Category::Scenes) => Icon::SCENE,
        Some(Category::Prefabs) => Icon::PREFAB,
        Some(Category::Models) => Icon::MESH,
        _ => Icon::FILE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_tab_is_always_among_those_that_fit() {
        let widths = [100.0; 6];
        assert_eq!(fitting(&widths, Some(0), 350.0), 0..3);
        assert_eq!(fitting(&widths, Some(2), 350.0), 0..3);
        assert_eq!(fitting(&widths, Some(4), 350.0), 2..5);
        assert_eq!(fitting(&widths, Some(5), 1000.0), 0..6);
        assert_eq!(fitting(&widths, Some(3), 50.0), 3..3);
        assert_eq!(fitting(&[], None, 350.0), 0..0);
    }

    #[test]
    fn a_time_is_said_as_long_as_it_means_something() {
        let now = SystemTime::now();
        let said = |seconds| ago(now - Duration::from_secs(seconds), now);
        assert_eq!(said(5).as_deref(), Some("Saved just now"));
        assert_eq!(said(125).as_deref(), Some("Saved 2 min ago"));
        assert_eq!(said(7300).as_deref(), Some("Saved 2 h ago"));
        assert_eq!(said(90_000), None);
        assert_eq!((clock(0), clock(60 * 42 + 5), clock(60 * 125)), ("0:00".into(), "0:42".into(), "2:05".into()));
    }
}
