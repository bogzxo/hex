//! Host integration for the Engine workspace and the external game preview runner.

mod may_play;
mod morph;
mod publishing;
pub(super) mod window;

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use glam::{Vec2, vec2};
use horizon::scene3d::streaming::edits::SaveConflict;
use horizon::ui::dialogs::DialogChoice;
use horizon::ui::editor::CodeEditor;
use horizon::ui::editor_services::apply_lsp_edits;
use horizon_core::{Origin, Rect};
use horizon_text::TextPosition;
use horizon_tooling::{FileChange, LspPosition, LspRange, PositionEncodingKind, TextEdit};
use horizon_layout::{Fill, Style};
use horizon_ui::{Action, FloatingCard, WidgetId};
use serde_json::json;

use super::agent_tools::fallen::{Fallen, inputs_of};
use super::agentic::repair::{Stopped, in_short};
use super::ask::{self, Question};
use super::documents::{Changed, ChangedAnswer};
use super::shell::WorkspaceMode;
use super::windows::Mounted;
use self::may_play::Reach;
use self::window::{engine_ui, workspace, workspace_mut};
use crate::bridge::{AppAction, CommandDescriptor, DiagnosticItem};
use crate::editor::TabId;
use crate::engine::asked::Lent;
use crate::engine::moved::{Moved, Names};
use crate::engine::publish::{self, run::Publishing};
use crate::engine::runtime::Picked;
use crate::engine::side_preview::{self, SidePreview};
use crate::engine::states::BEFORE_LOADING;
use crate::engine::{EngineWorkspaceView, GrowthConflict, MapAsked, SaveNews, Shelf, StillScene, movement_override, runtime::{Runtime, Script, Trouble}};

/// The most often a dragged number is replayed.
const OVERRIDE_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// How long a stopped game has to end by itself. Its scripts have a second of it.
const LAST_WORDS: std::time::Duration = std::time::Duration::from_millis(2000);

/// How often the files of scripts that the game refused are looked at.
const LOOK_AT_REFUSED: std::time::Duration = std::time::Duration::from_millis(500);

/// How soon a running game is asked again while the Engine view shows it.
const POLL_SHOWN: std::time::Duration = std::time::Duration::from_millis(33);
/// The same while it is paused or out of sight, for its output and for noticing that it left.
const POLL_QUIET: std::time::Duration = std::time::Duration::from_millis(250);

/// A game sends on its own time and nothing it sends wakes an idle window, so the window has to
/// wake itself while one runs.
fn poll_delay(running: bool, shown: bool, paused: bool) -> Option<std::time::Duration> {
    running.then_some(if shown && !paused {
        POLL_SHOWN
    } else {
        POLL_QUIET
    })
}
use crate::engine::runtime::Ribbon;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::hidl_project::values::Place;
use crate::tools::problems::refused_scripts;
use crate::tools::ribbon::MarkKind;
use horizon::bridge::{BridgeControlAction, BridgeMessage, debug};
use horizon::ui::dialogs::FileFilter;
use horizon::ui::file_browser::FileDialogRequest;

/// How long after files were let go the pointer is asked for its place.
const DROP_SETTLES: std::time::Duration = std::time::Duration::from_millis(120);
/// The smallest size of the preview beside the text of a scene.
const SIDE_LEAST: Vec2 = vec2(200.0, 150.0);
/// What the preview shows is as wide to its height as a display.
const SIDE_SHAPE: f32 = 16.0 / 9.0;
/// The largest share of the editor that it takes by itself, and the largest that somebody can give it.
const SIDE_SHARE: Vec2 = vec2(0.42, 0.6);
const SIDE_MOST: Vec2 = vec2(0.7, 0.85);

/// How large the preview is over an editor of this size, `None` where it would hide the text. `wanted` is what somebody made it.
fn side_size(editor: Vec2, wanted: Option<Vec2>) -> Option<Vec2> {
    let around = FloatingCard::AROUND;
    let size = wanted.map_or_else(
        || {
            let most = editor * SIDE_SHARE;
            let wide = (most.x.min(horizon_ui::look::width::PREVIEW) - around.x).min((most.y - around.y) * SIDE_SHAPE);
            vec2(wide, wide / SIDE_SHAPE) + around
        },
        |wanted| wanted.min(editor * SIDE_MOST),
    );
    (size.x >= SIDE_LEAST.x && size.y >= SIDE_LEAST.y).then(|| size.round())
}
const MOST_ASSETS: usize = 20_000;

/// A piece of a line that the game wrote.
struct GameLine {
    text: String,
    /// The whole line, with the piece that ends it.
    whole: Option<String>,
    stderr: bool,
}

/// What an agent asks of the game that the person plays.
pub(super) enum AskedOfGame {
    Drive(horizon::bridge::drive::Drive),
    /// A time-travel message with its arguments.
    Travel(&'static str, serde_json::Value),
}

/// A line longer than this many bytes goes on in the next one.
const LONGEST_LINE: usize = 4_000;

#[derive(Default)]
pub(super) struct EngineState {
    /// Whether the workspace covers the first window.
    active: bool,
    /// The window of its own that has the workspace.
    pub(super) out: Option<Box<window::Out>>,
    pub(super) windows: window::Windows,
    project_files: crate::engine::listing::ProjectFiles,
    pub(super) widget: Option<WidgetId>,
    child: Option<Child>,
    /// Held by the thread that waits for the last stopped game. Its files are free when the
    /// thread has let go.
    closing: Option<Arc<()>>,
    /// Since when a game that is debugged has been ending by itself. While a script of it is stopped the time stands still.
    ends_since: Option<Instant>,
    /// Play was asked for while the last game was still closing.
    play_waiting: bool,
    /// Whether the game was started from its own first scene last, and not in the one that was open.
    from_first: bool,
    /// The marker the player begins at, by its names from the top.
    from_place: Option<String>,
    /// The game was started to run without the debugger.
    pub(super) undebugged: bool,
    lines: Option<Receiver<GameLine>>,
    /// The same of a game that was stopped, until it is gone.
    last_lines: Option<Receiver<GameLine>>,
    paused: bool,
    /// What the game wrote last about a fault. If it ends, that is why.
    last_fault: Option<String>,
    /// The last lines it wrote beside its output.
    last_words: VecDeque<String>,
    /// The project of the game that runs, and the file it keeps what is pressed in.
    keeps_inputs: Option<(PathBuf, PathBuf)>,
    /// The game whose program ended by itself, until another one starts.
    fallen: Option<Fallen>,
    /// How many games were started.
    runs: u64,
    /// A game that has just stopped by a fault, for whoever may repair it.
    stopped: Option<Stopped>,
    scanned_root: Option<PathBuf>,
    /// Each script as the running game was last given it.
    pub(super) sent_scripts: HashMap<String, String>,
    /// Those of them that it has taken, as it runs them.
    taken_scripts: HashMap<String, String>,
    last_frame_at: Option<Instant>,
    frame_ms: f32,
    runtime: Option<Runtime>,
    pending_shortcut: Option<&'static str>,
    /// The window that publishes the game, once it has been opened, and what it is about.
    publish: Option<Mounted>,
    publishing: Option<Publishing>,
    /// The card with the colors beside a field of the Inspector.
    pub(super) color: Option<super::color_card::ColorCard>,
    /// The card with a kind of marker.
    pub(super) kind: Option<super::kind_card::OpenKind>,
    /// When a replay with a dragged number was last asked for.
    override_asked: Option<Instant>,
    /// The scene or prefab Dawn has on show and the 0-based line its caret is on: the Engine
    /// workspace opens that document and selects the entity there.
    dawn_focus: Option<(PathBuf, usize)>,
    /// The document the Engine showed once it had taken over Dawn's. If the author opens
    /// another one there, Dawn shows that one on the way back.
    carried: Option<PathBuf>,
    /// The models that everything in this window shows.
    shelf: Shelf,
    /// The preview beside the text of a scene or prefab, once there was one, and the card that it is in.
    side: Option<WidgetId>,
    side_card: Option<WidgetId>,
    side_on: bool,
    /// The project that `side_on` is for.
    side_root: Option<PathBuf>,
    /// The tab and text version the picture was made from, and the caret line it shows.
    side_seen: Option<(TabId, u64)>,
    side_line: usize,
    /// The tab and revision of the pictures in the editor's margin.
    side_pictures: Option<(TabId, u64)>,
    /// Where the picture is, while it is on show.
    side_area: Option<Rect>,
    /// The editor camera the game was last given, while the view is ejected.
    eject_camera: Option<([f32; 2], f32)>,
    /// The picture on its way between an editor tab and the viewport.
    morph: Option<morph::Morph>,
    /// What of the document on show can't be read, as it was last put into the list of problems.
    pub(super) unreadable: Vec<DiagnosticItem>,
    /// What the game has against its newest scripts, and the places of that in the list of problems.
    trouble: Trouble,
    pub(super) refused: Vec<DiagnosticItem>,
    /// When the files of the refused scripts were looked at last.
    refused_seen: Option<Instant>,
    /// Files that were let go over the window, and when the last one was.
    dropped: Vec<PathBuf>,
    dropped_at: Option<Instant>,
}

#[cfg(test)]
impl EngineState {
    pub(super) fn publish_window(&self) -> Option<Mounted> {
        self.publish
    }
}

/// Keeps a line of the game that may be the reason why it ends. The player's own verdict counts more than what the
/// system or a library has to say around it. What ends with a colon says it on the next line.
fn note_fault(kept: &mut Option<String>, line: &str) {
    const PLAYER: &str = "horizon-player: ";
    let line = line.trim();
    if let Some(verdict) = line.strip_prefix(PLAYER) {
        *kept = Some(verdict.to_owned());
    } else if let Some(kept) = kept {
        if kept.ends_with(':') && !line.is_empty() {
            kept.push(' ');
            kept.push_str(line);
        }
    } else if !line.is_empty() {
        *kept = Some(line.to_owned());
    }
}

/// The fault of a script in the words of a line that the player wrote, if it is one.
fn script_fault(line: &str) -> Option<String> {
    line.trim().strip_prefix("horizon-player: script fault: ").map(in_short)
}

/// Keeps the last lines of a game.
fn note_words(words: &mut VecDeque<String>, line: &str) {
    const MOST: usize = 30;
    let line = line.trim().trim_start_matches("horizon-player: ");
    if !line.is_empty() {
        words.push_back(line.to_owned());
        words.drain(..words.len().saturating_sub(MOST));
    }
}

fn command(id: &'static str, label: &'static str, shortcut: &'static str) -> CommandDescriptor {
    CommandDescriptor {
        id,
        label,
        category: "Engine",
        shortcut,
        action: AppAction::RunCommand(id.to_owned()),
    }
}

/// What runs the game of `root`.
struct Runner {
    program: String,
    args: Vec<String>,
    /// The preview bridge goes in as `--bridge ENDPOINT` rather than the environment.
    bridge_flag: bool,
}

/// `scene` is the one to play, as a path below `root`. Without one it is the scene the game starts with.
fn runner_for(root: &Path, scene: Option<String>) -> Option<Runner> {
    let tool = |program: &str, args: &[&str]| Runner {
        program: program.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        bridge_flag: false,
    };
    if root.join("Cargo.toml").is_file() {
        return Some(tool("cargo", &["run"]));
    }
    // A HIDL game: the lean player runs the scene from the project folder.
    if let Some(scene) = scene.or_else(|| publish::entry_scene(root))
        && let Some(player) = publish::locate_player(publish::Target::host())
            .ok()
            .or_else(|| {
                crate::modules::resolve_module_binary(
                    crate::modules::ModuleId::Engine,
                    "horizon-player",
                )
            })
    {
        return Some(Runner {
            program: player.display().to_string(),
            args: vec![
                "--project".to_owned(),
                root.display().to_string(),
                "--scene".to_owned(),
                scene,
            ],
            bridge_flag: true,
        });
    }
    let has_project = std::fs::read_dir(root).ok()?.flatten().any(|entry| {
        entry
            .path()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("csproj") || e.eq_ignore_ascii_case("fsproj"))
    });
    has_project.then(|| tool("dotnet", &["run"]))
}

/// Whether `path` is a scene or a prefab document. Asked every frame, so it does not allocate.
/// The name a game gives the script at `path` below `root`, with forward slashes. Documents such
/// as scenes and prefabs are `.hor` files too but are not scripts.
pub(super) fn script_name(root: &Path, path: &Path) -> Option<String> {
    let name = path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
    let file = name.rsplit('/').next()?;
    let document = matches!(file, "project.hor" | "project.lock.hor") || hidl_syntax::files::is_document(&name);
    (file.ends_with(".hor") && !document).then_some(name)
}

pub(super) fn is_entity_document(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|name| name.as_encoded_bytes()) else {
        return false;
    };
    [".scene.hor", ".prefab.hor"].iter().any(|end| {
        name.len() >= end.len()
            && name[name.len() - end.len()..].eq_ignore_ascii_case(end.as_bytes())
    })
}

/// The one replacement that turns `old` into `new`: the bytes of `old` it takes the place of and
/// the text that goes there.
pub(super) fn replacement<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    let most = old.len().min(new.len()) - start;
    let mut end = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - end) {
        end -= 1;
    }
    (start, old.len() - end, &new[start..new.len() - end])
}

/// The line and byte column of `byte` in `text`.
pub(super) fn position(text: &str, byte: usize) -> TextPosition {
    let before = &text[..byte];
    let line = before.matches('\n').count();
    let column = byte - before.rfind('\n').map_or(0, |at| at + 1);
    TextPosition::new(line, column)
}

/// Reads `source` into `tx` until it ends. What a script writes with `print` is seen at once, before its line has ended.
fn pump(source: impl Read + Send + 'static, stderr: bool, tx: std::sync::mpsc::Sender<GameLine>) {
    std::thread::spawn(move || {
        let mut source = BufReader::new(source);
        let (mut held, mut line) = (Vec::new(), String::new());
        loop {
            let got = match source.fill_buf() {
                Ok(bytes) => {
                    held.extend_from_slice(bytes);
                    bytes.len()
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => 0,
            };
            source.consume(got);
            for (text, whole) in pieces(&mut held, &mut line, got == 0) {
                if tx.send(GameLine { text, whole, stderr }).is_err() {
                    return;
                }
            }
            if got == 0 {
                return;
            }
        }
    });
}

/// Takes from `held` what can be shown, cut at the ends of lines, and the whole line with the piece that ends one. `line` is
/// what has been shown of the line that goes on. The rest of a letter that isn't there yet stays, unless it's the end.
fn pieces(held: &mut Vec<u8>, line: &mut String, end: bool) -> Vec<(String, Option<String>)> {
    let mut pieces = Vec::new();
    let mut take = |bytes: &[u8], ends: bool| {
        let text = String::from_utf8_lossy(bytes).into_owned();
        line.push_str(&text);
        let whole = (ends || line.len() > LONGEST_LINE).then(|| std::mem::take(line));
        pieces.push((text, whole));
    };
    let mut from = 0;
    while let Some(length) = held[from..].iter().position(|byte| *byte == b'\n') {
        let text = &held[from..from + length];
        take(text.strip_suffix(b"\r").unwrap_or(text), true);
        from += length + 1;
    }
    let rest = &held[from..];
    let ready = match std::str::from_utf8(rest) {
        _ if end => rest.len(),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        // It may be the first half of the end of a line.
        _ => rest.strip_suffix(b"\r").unwrap_or(rest).len(),
    };
    if ready > 0 {
        take(&rest[..ready], end);
    } else if end && !line.is_empty() {
        pieces.push((String::new(), Some(std::mem::take(line))));
    }
    held.drain(..from + ready);
    pieces
}

/// Sets the write time of every file under `dir` to now. Returns how many were touched.
fn touch_all(dir: &Path, left: &mut usize) -> usize {
    let mut touched = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        if *left == 0 {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            touched += touch_all(&path, left);
        } else if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&path) {
            *left -= 1;
            if file.set_modified(std::time::SystemTime::now()).is_ok() {
                touched += 1;
            }
        }
    }
    touched
}

impl super::HexApp {
    /// Games need it and so do HIDL programs, of which each may be there without the other.
    pub(super) fn publish_command() -> CommandDescriptor {
        CommandDescriptor { category: "Run", ..command("engine.publish_game", "Run: Publish...", "") }
    }

    /// The Engine commands for the palette and the menus.
    pub(super) fn engine_commands() -> Vec<CommandDescriptor> {
        vec![
            command("engine.enter", "Engine: Show Engine Workspace", ""),
            command("engine.leave", "Engine: Show Code Workspace", ""),
            command("engine.run", "Engine: Play Current Scene", "F5"),
            command("engine.run_game", "Engine: Play from Entry Scene", ""),
            command("engine.stop", "Engine: Stop Game Preview", ""),
            command("engine.step", "Engine: Step Frame", "."),
            command(
                "engine.open_in_engine",
                "Engine: Open Scene or Prefab in Engine",
                "",
            ),
            command("engine.save_document", "Engine: Save Scene or Prefab", ""),
            command("engine.undo_document", "Engine: Undo Scene Edit", ""),
            command("engine.redo_document", "Engine: Redo Scene Edit", ""),
            command(
                "engine.hot_reload",
                "Engine: Hot Reload Assets",
                "Ctrl+Alt+R",
            ),
            command(
                "engine.pause_resume",
                "Engine: Pause or Resume Game Preview",
                "F8",
            ),
            command("engine.pop_out", "Engine: Open in Separate Window", "Ctrl+F11"),
            command(
                "engine.side_preview",
                "Engine: Toggle Scene Preview",
                "",
            ),
            command("engine.edit_curve", "Engine: Edit Curve (F9)", ""),
            command(
                "engine.duplicate_character",
                "Engine: Add 3D Player with Script",
                "",
            ),
            command(
                "sample.open_super_solstice",
                "Sample: Open Super Solstice (2D Side-Scroller)",
                "",
            ),
            command(
                "sample.open_rad_horizon_racer",
                "Sample: Open Rad Horizon Racer (Retro Pseudo-3D)",
                "",
            ),
            command(
                "sample.open_solstice_dungeon",
                "Sample: Open Solstice Dungeon (Top-Down 2D)",
                "",
            ),
            command("sample.open_forest", "Sample: Open Forest (Streamed 3D Landscape)", ""),
            command("sample.open_bistro", "Sample: Open Bistro (Breakable 3D Street)", ""),
        ]
    }

    /// Whether the Engine workspace is the one on show in the first window.
    pub(super) fn engine_active(&self) -> bool {
        self.engine_state.active
    }

    /// Whether the Engine workspace is on show, there or in a window of its own.
    pub(super) fn engine_on_show(&self) -> bool {
        self.engine_state.active || self.engine_state.out.is_some()
    }

    /// Whether what is pressed now is pressed in the Engine workspace.
    pub(super) fn engine_has_keys(&self) -> bool {
        self.engine_state.active || self.engine_state.windows.at_work
    }

    /// Whether the Engine workspace covers the entire workbench body rect.
    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn engine_covers_workbench(&self) -> bool {
        self.engine_state.active
    }

    /// Whether the workspace is on show in the window of the code.
    pub(super) fn engine_is_in_code_window(&self) -> bool {
        self.engine_state.active && self.engine_state.out.is_none()
    }

    /// The scene in the workspace while nobody works at it, to take an image of it.
    pub(super) fn engine_stands_still(&self) -> Option<StillScene> {
        workspace!(self).filter(|_| self.engine_on_show()).and_then(EngineWorkspaceView::stands_still)
    }

    /// Whether something lies over a part of the workspace, such as a list, a question or a notice.
    pub(super) fn engine_is_covered(&self, area: Rect) -> bool {
        const LOOKS: u8 = 7;
        let view = self.engine_state.out.as_ref().map(|out| out.view).or(self.engine_state.widget);
        let ui = engine_ui!(ref self);
        let is_free = |across: u8, down: u8| {
            let [x, y] = [across, down].map(|at| (f32::from(at) + 0.5) / f32::from(LOOKS));
            ui.hit_test(vec2(area.x + area.width * x, area.y + area.height * y)) == view
        };
        !(0..LOOKS).all(|across| (0..LOOKS).all(|down| is_free(across, down)))
    }

    /// The scene in the workspace while that is on show.
    pub(super) fn engine_scene_in_front(&self) -> Option<PathBuf> {
        let view = workspace!(self).filter(|_| self.engine_on_show())?;
        view.document_path().map(Path::to_path_buf)
    }

    /// What the status bar says of the scene in the workspace.
    pub(super) fn engine_says(&self) -> [String; 2] {
        let view = self.engine_state.widget.and_then(|id| self.ui.get::<EngineWorkspaceView>(id));
        view.map(EngineWorkspaceView::says).unwrap_or_default()
    }

    /// Gives the frame the world of the 3D document that is on show, after the interface was painted.
    /// Returns whether the rendering statistics of the viewport are open.
    pub(super) fn engine_draw_3d(
        &self,
        card: Option<&horizon::graphics::Card>,
        support: Option<&horizon::graphics_menu::quality::GraphicsSupport3D>,
        frame: &mut horizon::Frame,
    ) -> bool {
        if self.engine_state.active
            && let Some(id) = self.engine_state.widget
            && self.ui.is_visible(id)
            && let Some(view) = self.ui.get::<EngineWorkspaceView>(id)
        {
            view.graphics_support(support);
            view.draw_3d(card, frame);
            return view.shows_counts_3d();
        }
        if self.engine_state.side_area.is_some()
            && let Some(view) = self.engine_state.side.and_then(|id| self.ui.get::<SidePreview>(id))
        {
            view.draw_3d(card, frame);
        }
        false
    }

    /// Mounts the Engine workspace widget on first use and returns its `WidgetId`.
    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn engine_state_widget(&self) -> Option<WidgetId> {
        self.engine_state.widget
    }

    pub(super) fn engine_mount(&mut self) -> WidgetId {
        if let Some(id) = self.engine_state.widget {
            self.engine_refresh_workspace_data();
            return id;
        }
        let mut view = EngineWorkspaceView::new().with_models(self.engine_state.shelf.clone());
        view.write_with(self.editor.disk());
        let id = self.ui.add(view);
        self.ui.set_visible(id, false);
        self.engine_state.widget = Some(id);
        self.engine_refresh_workspace_data();
        id
    }

    /// Positions and shows the Engine workspace widget across `body_rect`.
    #[allow(dead_code)] // for `fit_layout` in `app.rs`
    pub(super) fn engine_layout(&mut self, body_rect: Rect) {
        let id = self.engine_mount();
        self.ui.set_visible(id, true);
        // The widget is a root of the Ui, and a root is placed from its anchor (the middle unless
        // said): anchored to the top left, `position` is the corner.
        if let Some(style) = self.ui.style_mut(id) {
            style.anchor = Origin::TopLeft;
            style.pivot = Some(Origin::TopLeft);
            style.position = vec2(body_rect.x, body_rect.y);
            style.size = vec2(body_rect.width.max(320.0), body_rect.height.max(200.0));
        }
    }

    /// Routes what the parts of the Engine in the first window have to say.
    pub(super) fn engine_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        self.engine_side_action(widget, action)
            || self.engine_state.out.is_none()
                && (self.engine_publish_action(widget, action)
                    || self.engine_color_action(widget, action)
                    || self.engine_kind_action(widget, action)
                    || self.engine_state.widget == Some(widget) && self.engine_workspace_action(action))
    }

    /// The same for the live picture beside the text of a scene.
    fn engine_side_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.engine_state.side_card == Some(widget) {
            match action {
                Action::Custom(name) if name == FloatingCard::CLOSED => self.engine_side_toggle(),
                Action::Custom(name) if name == FloatingCard::SIZED => self.engine_side_keep(),
                _ => return false,
            }
            return true;
        }
        if self.engine_state.side == Some(widget) {
            let Action::Custom(name) = action else {
                return false;
            };
            match name.as_str() {
                side_preview::SELECT => self.engine_side_select(widget),
                side_preview::EDIT => self.engine_side_edit(widget),
                _ => return false,
            }
            return true;
        }
        false
    }

    /// The text of the clipboard for the open scene, whose menu asked for it.
    pub(super) fn engine_paste(&mut self, text: &str) {
        if let Some(view) = workspace_mut!(self) {
            view.paste_asked(text);
        }
    }

    /// What was pressed in the Engine workspace.
    pub(super) fn engine_workspace_action(&mut self, action: &Action) -> bool {
        let Action::Custom(name) = action else {
            return false;
        };
        match name.as_str() {
            "engine:publish_game" => self.engine_publish_open(),
            "engine:new_game" => {
                self.new_project_open(Some(("hidl", "game_3d")));
                self.engine_code_to_front();
            }
            "engine:open_folder" => self.queue.push(AppAction::OpenFolderDialog),
            "engine:continue" => self.tools.debug.continue_execution(),
            "engine:show_stop" => {
                if let Some(place) = self.tools.debug.active_location() {
                    self.queue.push(AppAction::OpenFileAt { path: place.path, line: place.line, column: place.column });
                }
            }
            "engine:back" => {
                if !self
                    .engine_state
                    .runtime
                    .as_mut()
                    .is_some_and(Runtime::back)
                {
                    self.set_status("No recorded step to go back to", false);
                } else {
                    // The game holds there and doesn't say so by itself.
                    self.engine_state.paused = true;
                    self.engine_sync_view();
                }
            }
            // The next tick gives the game the editor's camera, or takes it back, and a jump to
            // code opens what the view queued.
            "engine:eject" | "engine:return" | "engine:jump" => {}
            "engine:script_runs" => self.project_page_open(Place::Run),
            other if self.engine_state_action(other) => {}
            other if other.starts_with("engine:rewind:") => {
                if let Some(tick) = other
                    .strip_prefix("engine:rewind:")
                    .and_then(|tick| tick.parse().ok())
                {
                    self.engine_rewind(tick);
                }
            }
            other if other.starts_with("engine:pick:") => {
                let mut parts = other["engine:pick:".len()..]
                    .split(':')
                    .filter_map(|part| part.parse::<f32>().ok());
                if let (Some(x), Some(y)) = (parts.next(), parts.next()) {
                    self.engine_pick(glam::vec2(x, y));
                }
            }
            crate::engine::PASTE => self.shell_ask_clipboard(super::shell::ClipboardFor::Scene),
            "engine:shortcut-save" => {
                self.engine_state.pending_shortcut = Some("engine.save_document")
            }
            "engine:shortcut-undo" => {
                self.engine_state.pending_shortcut = Some("engine.undo_document")
            }
            "engine:shortcut-redo" => {
                self.engine_state.pending_shortcut = Some("engine.redo_document")
            }
            "engine:run" => self.engine_run(),
            "engine:run_game" => self.engine_run_game(),
            other if other.starts_with("engine:run_from:") => {
                let place = other["engine:run_from:".len()..].to_owned();
                self.engine_run_from(place);
            }
            "engine:stop" => self.engine_stop_or_let_end(),
            "engine:pause" => self.engine_pause_resume(),
            "engine:step" => self.engine_step(),
            "engine:hot_reload" => self.engine_hot_reload(),
            other if other.starts_with("engine:open_sample:") => {
                let slug = &other["engine:open_sample:".len()..];
                self.engine_open_sample(slug);
            }
            _ => return false,
        }
        true
    }

    /// The process of the running game.
    pub(super) fn engine_child_id(&self) -> Option<u32> {
        self.engine_state
            .child
            .as_ref()
            .map(std::process::Child::id)
    }

    /// What the running game says of its history.
    pub(super) fn engine_measured(&self) -> Option<crate::hidl_project::values::Measured> {
        self.engine_state.runtime.as_ref()?.measured()
    }

    pub(super) fn engine_is_paused(&self) -> bool {
        self.engine_state.paused
    }

    /// Asks the game that the person plays for an agent. The number is that of its process, another game has another one.
    pub(super) fn engine_ask_game(&mut self, asked: AskedOfGame) -> Option<(u32, std::sync::mpsc::Receiver<Result<serde_json::Value, String>>)> {
        let number = self.engine_state.child.as_ref()?.id();
        let runtime = self.engine_state.runtime.as_mut()?;
        let answer = match asked {
            AskedOfGame::Drive(what) => runtime.drive(what),
            AskedOfGame::Travel(op, args) => runtime.travel_for_agent(op, args),
        };
        Some((number, answer?))
    }

    /// Shows a scene or prefab in the Engine workspace, on the entity at `line`. False when it can't be shown there.
    pub(super) fn engine_open_at(&mut self, path: &Path, line: usize) -> bool {
        if !is_entity_document(path) {
            return false;
        }
        self.engine_enter();
        let Some(view) = workspace_mut!(self) else { return false };
        view.focus_document(path.to_owned(), line);
        let is_shown = view.document_path() == Some(path);
        if is_shown {
            self.engine_take_keyboard();
        }
        is_shown
    }

    /// Shows a scene in the Engine workspace from the place that a screenshot of it was made from.
    pub(super) fn engine_look_as(&mut self, scene: &Path, look: &horizon::bridge::drive::Look) {
        self.engine_enter();
        let Some(view) = workspace_mut!(self) else { return };
        if view.document_path() != Some(scene) {
            view.focus_document(scene.to_owned(), 0);
        }
        let name = scene.file_name().unwrap_or_default().to_string_lossy();
        let (says, is_wrong) = if view.document_path() != Some(scene) {
            (format!("Can't show {name}. See the Console of the Engine workspace for details."), true)
        } else if view.look_as(look) {
            (format!("Showing {name} from the camera of the screenshot"), false)
        } else {
            (format!("{name} no longer contains the camera of the screenshot"), true)
        };
        self.set_status(says, is_wrong);
        self.engine_take_keyboard();
    }

    /// Where the person looks from in the Engine workspace.
    pub(super) fn engine_person_looks(&self) -> Option<horizon::bridge::drive::Look> {
        workspace!(self)?.person_looks()
    }

    /// What the person has selected and changed there, and the scene before some requests of agents.
    pub(super) fn engine_person_at(&mut self, requests: &[u64]) -> Option<crate::engine::PersonAt> {
        workspace_mut!(self)?.person_at(requests)
    }

    /// Streams for the debugger that looks into the scripts of the running game.
    pub(super) fn engine_debugger(&mut self) -> Option<(debug::Input, debug::Output)> {
        self.engine_state.runtime.as_mut()?.debugger()
    }

    /// Puts the game's key presses and pinned values on the history ribbon. A debug session has
    /// its own, so the game's are left out while one runs.
    fn engine_take_ribbon(&mut self, ribbon: Ribbon) {
        if self.tools.debug.is_debugging() && !self.tools.debug.is_game() {
            return;
        }
        for tick in ribbon.pressed {
            self.tools.debug.ribbon_mut().push(MarkKind::Key, tick);
        }
        self.tools.debug.pins_mut().record(ribbon.tick, |name| {
            ribbon
                .values
                .iter()
                .find(|(pinned, _)| pinned == name)
                .map(|(_, value)| value.as_str())
        });
    }

    /// Scenes and prefabs changed in the Engine workspace are asked about as files are. Returns
    /// whether the window may close.
    pub(super) fn confirm_engine_documents_for_exit(&mut self) -> bool {
        let Some(view) = workspace_mut!(self)
        else {
            return true;
        };
        // What was saved a moment ago isn't asked about.
        if let Err(error) = view.finish_saves() {
            self.set_status(format!("Can't save before closing: {error}"), true);
            return false;
        }
        let names = view.unsaved_documents();
        if names.is_empty() {
            return true;
        }
        let question = match names.as_slice() {
            [name] => Question::save("scenes", format!("Save {name} before Hex closes?"), "", "Save"),
            names => Question::save("scenes", format!("Save {} files of the Engine workspace before Hex closes?", names.len()), names.join("\n"), "Save All"),
        };
        match self.answer_to(question) {
            Some(ask::SAVE) => {}
            Some(ask::DONT_SAVE) => {
                if let Some(view) = workspace_mut!(self) {
                    view.discard_all_landscapes();
                }
                return true;
            }
            _ => return false,
        }
        let Some(view) = workspace_mut!(self) else { return true };
        let saved = view.save_unsaved_documents();
        if let Err(error) = &saved {
            self.set_status(format!("Can't save before closing: {error}"), true);
        }
        saved.is_ok()
    }

    /// Another number once a scene was changed or saved.
    pub(super) fn engine_texts_state(&self) -> u64 {
        let view = workspace!(self);
        view.map_or(0, EngineWorkspaceView::texts_state)
    }

    /// Whether a scene file has its text from the Engine workspace of this window.
    pub(super) fn engine_has_written(&self, path: &Path, text: &str) -> bool {
        let view = workspace!(self);
        view.is_some_and(|view| view.has_written(path, text))
    }

    /// Gives a scene the unsaved text of a Hex before this one back.
    pub(super) fn engine_take_back(&mut self, path: &Path, text: &str) -> Result<bool, String> {
        self.engine_mount();
        workspace_mut!(self).ok_or("The Engine workspace isn't open")?.take_back(path, text)
    }

    /// Every frame: what there is to say about scenes that a busy disk writes, and whether it still does.
    pub(super) fn engine_saves_tick(&mut self) -> bool {
        let cut_files = self.engine_cut_files_tick();
        let Some(view) = workspace_mut!(self) else {
            return false;
        };
        let has_keyboard = self.window_focused || self.engine_state.windows.has_keyboard;
        view.window_in_front(has_keyboard);
        let (news, busy) = view.saves_tick();
        let changed = !news.is_empty() || cut_files == Some(0.0);
        for news in news {
            match news {
                SaveNews::Waits(path) => self.set_status(super::saving_words(&path), false),
                SaveNews::Saved(path) => {
                    self.agentic_file_saved(&path, None);
                    self.set_status(format!("Saved {}", path.display()), false);
                }
                SaveNews::Failed(why) | SaveNews::Unread(why) => self.set_status(why, true),
                SaveNews::Settled(said) => self.shell_take_back(&said),
                SaveNews::Changed(path) => self.documents_ask_changed(Changed::Scene(path)),
                SaveNews::LandscapeChanged(path, conflict, finish_save) => self.engine_ask_landscape_changed(path, conflict, finish_save),
                SaveNews::GrowthChanged(path, conflict, models, finish_save) => self.engine_ask_growth_changed(path, conflict, models, finish_save),
                SaveNews::LandscapeRecovered(said) | SaveNews::GrowthReloaded(said) => self.set_status(said, false),
                SaveNews::Gone(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.set_status(format!("{name} was deleted on disk. It stays open, Ctrl+S restores it."), true);
                }
            }
        }
        if changed {
            engine_ui!(self).request_redraw();
        }
        busy || cut_files.is_some()
    }

    fn engine_cut_files_tick(&mut self) -> Option<f32> {
        let (trashing, moved) = workspace_mut!(self).map_or((false, Vec::new()), EngineWorkspaceView::take_cut_trash);
        if !moved.is_empty() {
            let panel = self.explorer_panel;
            let events = self.with_sidebar_ui(|ui| {
                let panel = ui.get_mut::<crate::workspace::ExplorerPanel>(panel?)?;
                panel.workspace_mut().record_trashed_files(moved);
                Some(panel.take_events())
            }).flatten();
            if let Some(events) = events {
                self.workspace_handle_events(events);
            }
        }
        if trashing {
            return Some(0.1);
        }
        let snapshot = workspace!(self).and_then(EngineWorkspaceView::cut_files_check)?;
        let Some(code) = self.documents_cut_refs(snapshot) else { return Some(0.1) };
        workspace_mut!(self).and_then(|view| view.follow_unused_cut_files(code))
    }

    pub(super) fn engine_landscape_folders(&self) -> Vec<PathBuf> {
        workspace!(self).map_or_else(Vec::new, EngineWorkspaceView::landscape_folders)
    }

    pub(super) fn engine_look_at_landscape_files(&mut self) {
        if let Some(view) = workspace_mut!(self) {
            view.look_at_landscape_files();
        }
    }

    fn engine_ask_landscape_changed(&mut self, path: PathBuf, conflict: SaveConflict, finish_save: bool) {
        let directory = &conflict.directory;
        self.engine_ask_paint_conflict(
            format!("changed landscape {} {directory}", path.display()),
            "Landscape tiles changed on disk".into(),
            format!("{directory} has unsaved edits and a newer version on disk. Reload takes the disk's version of the conflicting tiles. Overwrite saves your edits to those tiles."),
            move |view, overwrite| view.answer_landscape_changed(&path, conflict, overwrite, finish_save),
        );
    }

    fn engine_ask_growth_changed(&mut self, path: PathBuf, conflict: GrowthConflict, models: String, finish_save: bool) {
        let file = &conflict.name;
        self.engine_ask_paint_conflict(
            format!("changed growth {} {file}", path.display()),
            format!("{file} has changed on disk"),
            format!("Reload reads the growth file from disk. Your unsaved growth strokes on {models} will be discarded. Overwrite saves your growth strokes to {file}."),
            move |view, overwrite| view.answer_growth_changed(&path, conflict, overwrite, finish_save),
        );
    }

    fn engine_ask_paint_conflict(
        &mut self, key: String, title: String, message: String,
        answer: impl FnOnce(&mut EngineWorkspaceView, bool) + 'static,
    ) {
        let question = Question::of(
            key, title, message,
            vec![DialogChoice::new("Reload").risky(true), DialogChoice::new("Overwrite").risky(true)],
        ).that_can_be_left();
        self.ask(question, move |app, picked| {
            if let Some(picked) = picked && let Some(view) = workspace_mut!(app) {
                answer(view, picked == 1);
            }
        });
    }

    /// Whether a scene or prefab has changes that aren't in its file.
    pub(super) fn engine_is_unsaved(&self, path: &Path) -> bool {
        let view = workspace!(self);
        view.is_some_and(|view| view.is_unsaved(path))
    }

    /// Hands all unsaved documents to the disk and reports the count saved and still writing.
    pub(super) fn engine_save_all(&mut self) -> Option<(usize, usize)> {
        workspace_mut!(self).map_or(Some((0, 0)), EngineWorkspaceView::save_all_aside)
    }

    pub(super) fn engine_finish_saves(&mut self) {
        if let Some(view) = workspace_mut!(self)
            && let Err(error) = view.finish_saves()
        {
            self.set_status(error, true);
        }
    }

    /// Whether an editor of the engine, such as the Rig Editor, has unsaved changes for this file.
    pub(super) fn engine_edits(&self, path: &Path) -> bool {
        let view = workspace!(self);
        view.is_some_and(|view| view.editor_has_changes_for(path))
    }

    /// Does with a scene that another program changed as well what was answered.
    pub(super) fn engine_answer_changed(&mut self, path: &Path, answer: ChangedAnswer) {
        if answer == ChangedAnswer::SaveAs {
            return self.engine_save_as(path);
        }
        let Some(view) = workspace_mut!(self) else {
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if answer == ChangedAnswer::KeepMine {
            if view.keep_mine(path) && !view.is_unsaved(path) {
                self.set_status(format!("Saved {}", path.display()), false);
            }
        } else if view.take_other(path) {
            self.set_status(format!("Reloaded {name}. Ctrl+Z restores your changes."), false);
        }
    }

    /// Asks for a height map to read, or where to write one.
    fn engine_ask_for_map(&mut self, asked: MapAsked) {
        let folder = self.engine_root().map(|root| root.to_string_lossy().into_owned()).unwrap_or_default();
        let request = match asked {
            MapAsked::Take | MapAsked::Layer => FileDialogRequest::open("Import Height Map", folder),
            MapAsked::Give => FileDialogRequest::save("Export Height Map", folder, "Height Map.exr"),
        };
        let endings = if asked == MapAsked::Take { "*.png;*.raw;*.r16" } else { "*.exr;*.png;*.raw;*.r16" };
        let kinds = vec![FileFilter::new("Height maps", endings), FileFilter::all()];
        self.pick(&request.with_filters(kinds), move |app, file| {
            if let Some(view) = workspace_mut!(app) {
                view.with_map(asked, Path::new(&file));
            }
        });
    }

    /// Asks for a name and goes on with a scene or prefab in that file.
    fn engine_save_as(&mut self, path: &Path) {
        let folder = path.parent().unwrap_or(Path::new("")).to_string_lossy().into_owned();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (stem, ending) = name.split_once('.').unwrap_or((&name, "hor"));
        let free = (2..).map(|number| format!("{stem} {number}.{ending}"));
        let free = free.into_iter().find(|name| !path.with_file_name(name).exists()).unwrap_or_default();
        let request = FileDialogRequest::save("Save File As", folder, free);
        let path = path.to_path_buf();
        self.pick(&request, move |app, target| {
            if let Some(view) = workspace_mut!(app) {
                view.save_as(&path, Path::new(&target));
            }
            engine_ui!(app).request_redraw();
        });
    }

    /// The running game's `(oldest, newest, current)` tick, when it records its history.
    pub(super) fn engine_history(&self) -> Option<(u64, u64, u64)> {
        let history = self.engine_state.runtime.as_ref()?.history()?;
        Some((history.oldest, history.newest, history.tick))
    }

    /// Whether the running game is held on an earlier moment of its recording.
    pub(super) fn engine_viewing_past(&self) -> bool {
        self.engine_state
            .runtime
            .as_ref()
            .is_some_and(Runtime::viewing_past)
    }

    /// Does what was pressed for a state of the running game, such as `engine:load_state:State 1`.
    fn engine_state_action(&mut self, action: &str) -> bool {
        let Some((op, name)) = action.strip_prefix("engine:").and_then(|action| action.split_once(':')) else {
            return false;
        };
        match op {
            "save_state" | "delete_state" => self.engine_ask_state(op, json!({ "name": name })),
            // What was going on is never lost by a click on the wrong one.
            "load_state" => self.engine_load_state(name, Some(BEFORE_LOADING)),
            _ => return false,
        }
        true
    }

    fn engine_load_state(&mut self, name: &str, keep_as: Option<&str>) {
        let runtime = self.engine_state.runtime.as_mut();
        if !runtime.is_some_and(|runtime| runtime.load_state(name, keep_as)) {
            self.set_status("The game isn't running", true);
        }
    }

    /// The game loaded nothing, which may be because it can't keep what is going on. Then the user decides.
    fn engine_state_not_loaded(&mut self, name: &str, why: String) {
        let view = workspace_mut!(self);
        if !view.is_some_and(|view| view.state_fits(name)) {
            self.set_status(why, true);
            return;
        }
        let question = Question::careful(
            format!("load {name}"),
            format!("Snapshot \u{201c}{name}\u{201d} not loaded"),
            format!("{why}\n\nYou can load it without preserving the current state of the game. The current state is lost."),
            ["Load Anyway", "Cancel"],
        );
        let name = name.to_owned();
        self.ask_if(question, move |app| app.engine_load_state(&name, None));
    }

    fn engine_ask_state(&mut self, op: &str, args: serde_json::Value) {
        let runtime = self.engine_state.runtime.as_mut();
        if !runtime.is_some_and(|runtime| runtime.with_state(op, args)) {
            self.set_status("The game isn't running", true);
        }
    }

    /// Takes the running game back to `tick` of what it recorded.
    fn engine_rewind(&mut self, tick: u64) {
        if !self
            .engine_state
            .runtime
            .as_mut()
            .is_some_and(|runtime| runtime.rewind_to_tick(tick))
        {
            return;
        }
        self.engine_state.paused = true;
        if let Some(view) = workspace_mut!(self)
        {
            view.rewound_to(tick);
        }
        self.engine_sync_view();
    }

    /// Keeps the game's editor camera the same as the ejected view's.
    fn engine_send_camera(&mut self) {
        let Some(runtime) = &mut self.engine_state.runtime else {
            self.engine_state.eject_camera = None;
            return;
        };
        if !runtime.connected() {
            return;
        }
        let wanted = workspace!(self)
            .and_then(EngineWorkspaceView::editor_camera);
        if wanted == self.engine_state.eject_camera {
            return;
        }
        let (position, zoom) = wanted.unwrap_or(([0.0, 0.0], 1.0));
        if runtime.send(&BridgeMessage::SetEditorCamera {
            enabled: wanted.is_some(),
            position,
            zoom,
        }) {
            self.engine_state.eject_camera = wanted;
        }
    }

    /// Opens the Inspector's curve editor. `false` when it shows no curve.
    fn engine_edit_curve(&mut self) -> bool {
        workspace_mut!(self).is_some_and(EngineWorkspaceView::edit_curve)
    }

    fn engine_side_toggle(&mut self) {
        self.engine_state.side_on = !self.engine_state.side_on;
        if !self.engine_state.side_on {
            self.engine_side_hide_view();
        } else if self.engine_side_tab().is_none() {
            self.set_status("Open a scene or prefab as text to show its preview", false);
        }
        self.engine_side_keep();
        self.ui.request_redraw();
    }

    /// Whether scenes have their preview beside them.
    pub(super) const fn engine_side_is_on(&self) -> bool {
        self.engine_state.side_on
    }

    /// The preview comes back like this the next time the project is open.
    fn engine_side_keep(&mut self) {
        let card = self.engine_state.side_card.and_then(|id| self.ui.get::<FloatingCard>(id));
        let size = card.and_then(FloatingCard::wanted).map(|size| size.to_array());
        self.session_keep_scene_preview(self.engine_state.side_on, size);
    }

    /// Another project has the preview as it was left there.
    fn engine_side_follow_project(&mut self) {
        let known = self.engine_state.side_root.as_deref();
        let is_known = self.read_workspace_folders(|folders| folders.first().map(PathBuf::as_path) == known);
        if is_known.unwrap_or(known.is_none()) && self.engine_state.side_card.is_some() {
            return;
        }
        self.engine_state.side_root = self.primary_root();
        let kept = self.session_scene_preview();
        let (is_open, size) = kept.map_or((false, None), |kept| (kept.is_open, kept.size.map(Vec2::from)));
        self.engine_state.side_on = is_open;
        if let Some(card) = self.engine_state.side_card.and_then(|id| self.ui.get_mut::<FloatingCard>(id)) {
            card.set_wanted(size);
        }
    }

    /// The tab of the scene or prefab text on show, which has margin pictures and can have the
    /// live view beside it.
    fn engine_side_tab(&self) -> Option<TabId> {
        if self.dusk_active() || self.mode_covers_workbench() {
            return None;
        }
        let tab = self.editor.active_tab()?;
        (self.mounted_tab == Some(tab.id())
            && !tab.is_diff()
            && tab.path().is_some_and(is_entity_document))
        .then(|| tab.id())
    }

    /// No scene or prefab is on show: the margin pictures and the live view both go.
    fn engine_side_hide(&mut self) {
        self.engine_state.side_seen = None;
        if self.engine_state.side_pictures.take().is_some() {
            self.with_mounted_editor(|code| code.set_line_pictures(&[]));
        }
        self.engine_side_hide_view();
    }

    fn engine_side_hide_view(&mut self) {
        if self.engine_state.side_area.take().is_some()
            && let Some(id) = self.engine_state.side_card
        {
            self.ui.set_visible(id, false);
        }
    }

    /// Keeps the margin pictures of a scene or prefab's text up to date and, while it is turned
    /// on, puts the live view in the editor's top right corner and keeps it on the text and
    /// caret. Allocates nothing while nothing changes.
    fn engine_side_sync(&mut self) {
        let seen = self.engine_side_tab().and_then(|tab| {
            let slot = self.editor_slot?;
            self.read_center_ui(|ui| {
                let code = ui.get::<CodeEditor>(slot)?;
                let bounds = ui.bounds(slot)?;
                let version = code.document().version();
                Some((tab, version, code.caret_position().line, bounds))
            })
            .flatten()
        });
        let Some((tab, version, line, editor)) = seen else {
            self.engine_side_hide();
            return;
        };
        let id = match self.engine_state.side {
            Some(id) => id,
            None => {
                let card = self.ui.add(FloatingCard::new(""));
                self.ui.set_visible(card, false);
                let id = self.ui.add_child(card, SidePreview::new(self.engine_state.shelf.clone()));
                let all = Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), fill: Fill::Both, ..Style::default() };
                self.ui.set_style(id, all);
                (self.engine_state.side, self.engine_state.side_card) = (Some(id), Some(card));
                self.engine_state.side_root = None;
                id
            }
        };
        self.engine_side_follow_project();
        let card = self.engine_state.side_card.and_then(|id| self.ui.get::<FloatingCard>(id));
        let size = side_size(editor.size(), card.and_then(FloatingCard::wanted));
        match size.filter(|_| self.engine_state.side_on) {
            Some(size) => self.engine_side_place(editor, size),
            None => self.engine_side_hide_view(),
        }
        if self.engine_state.side_seen != Some((tab, version)) {
            let Some(slot) = self.editor_slot else {
                return;
            };
            let source = self
                .read_center_ui(|ui| {
                    ui.get::<CodeEditor>(slot)
                        .map(|code| code.document().text())
                })
                .flatten();
            let path = self.editor.active_path().map(Path::to_owned);
            let root = self.engine_root();
            let (Some(source), Some(path)) = (source, path) else {
                return;
            };
            if let Some(view) = self.ui.get_mut::<SidePreview>(id) {
                view.show(&path, root.as_deref(), source);
                view.caret(line);
            }
            self.engine_state.side_seen = Some((tab, version));
            self.engine_state.side_line = line;
        } else if self.engine_state.side_line != line {
            self.engine_state.side_line = line;
            if let Some(view) = self.ui.get_mut::<SidePreview>(id) {
                view.caret(line);
            }
        }
        if let Some(view) = self.ui.get_mut::<SidePreview>(id)
            && view.reading()
        {
            if view.poll() {
                view.caret(line);
            }
            self.ui.request_redraw();
        }
        self.engine_side_says(id);
        self.engine_side_pictures(id, tab);
    }

    /// The title of the card, and what is to be known about what it shows.
    fn engine_side_says(&mut self, id: WidgetId) {
        let Some(card) = self.engine_state.side_card.filter(|_| self.engine_state.side_area.is_some()) else {
            return;
        };
        let is_behind = self.ui.get::<SidePreview>(id).is_some_and(SidePreview::is_behind);
        let note = if is_behind {
            "The file has syntax errors. Showing the last valid version."
        } else if !self.tools.is_workspace_trusted() {
            "Static preview, scripts aren't executed"
        } else {
            ""
        };
        let name = self.editor.active_path().and_then(Path::file_name).and_then(|name| name.to_str()).unwrap_or_default();
        let title = name.split('.').next().unwrap_or_default();
        let is_said = |card: &FloatingCard| card.title == title && card.note == note;
        if self.ui.get::<FloatingCard>(card).is_none_or(is_said) {
            return;
        }
        let title = title.to_owned();
        if let Some(card) = self.ui.get_mut::<FloatingCard>(card) {
            card.title = title;
            note.clone_into(&mut card.note);
        }
        self.ui.request_redraw();
    }

    /// An entity was picked in the live picture: the caret goes to it.
    fn engine_side_select(&mut self, id: WidgetId) {
        let Some(line) = self
            .ui
            .get::<SidePreview>(id)
            .and_then(SidePreview::selected_line)
        else {
            return;
        };
        self.with_editor(|ed| ed.go_to_position(line, 0));
        self.mount_active_editor();
        self.engine_state.side_line = line;
        self.ui.request_redraw();
    }

    /// An entity was dragged in the live picture: its new place goes into the text as one edit.
    fn engine_side_edit(&mut self, id: WidgetId) {
        let Some(next) = self
            .ui
            .get_mut::<SidePreview>(id)
            .and_then(SidePreview::take_edit)
        else {
            return;
        };
        let tab = self.editor.active_tab().map(|tab| tab.id());
        let Some((version, current)) =
            self.with_mounted_editor(|code| (code.document().version(), code.document().text()))
        else {
            return;
        };
        // Text typed during the drag wins over it.
        if self.engine_state.side_seen != tab.map(|tab| (tab, version)) {
            self.engine_state.side_seen = None;
            return;
        }
        let (start, end, text) = replacement(&current, &next);
        let changed = self
            .with_mounted_editor(|code| {
                code.replace_range(position(&current, start), position(&current, end), text)
            })
            .unwrap_or(false);
        if changed {
            self.tabs_dirty = true;
            if let Some((path, lines)) = self.documents_edit_snapshot() {
                self.tools_on_document_edited(&path, lines);
            }
        }
        self.mount_active_editor();
        self.ui.request_redraw();
    }

    fn engine_side_place(&mut self, editor: Rect, size: Vec2) {
        let Some(id) = self.engine_state.side_card else {
            return;
        };
        // Clear of the editor's scrollbar.
        let area = Rect::new(
            editor.right() - size.x - 16.0,
            editor.y + 8.0,
            size.x,
            size.y,
        );
        if self.engine_state.side_area != Some(area) {
            let appearing = self.engine_state.side_area.is_none();
            self.engine_state.side_area = Some(area);
            if let Some(card) = self.ui.get_mut::<FloatingCard>(id) {
                card.between = [SIDE_LEAST, editor.size() * SIDE_MOST];
            }
            if let Some(style) = self.ui.style_mut(id) {
                style.anchor = Origin::TopLeft;
                style.pivot = Some(Origin::TopLeft);
                style.position = vec2(area.x, area.y);
                style.size = size;
            }
            if appearing {
                let z = self.popup_next_z();
                self.ui.set_z(id, z);
                self.ui.set_visible(id, true);
            }
        }
    }

    /// Puts each entity's small picture in the margin of its line, when there is a new one.
    fn engine_side_pictures(&mut self, id: WidgetId, tab: TabId) {
        let Some(preview) = self.ui.get::<SidePreview>(id) else {
            return;
        };
        let icons = preview.line_icons();
        let revision = preview.icons_revision();
        let pending = preview.icons_pending();
        // The first ones make the margin wider, which waits until no button is held on the code.
        let fresh = (self.engine_state.side_pictures != Some((tab, revision)) && !self.documents_text_stays())
            .then(|| icons.to_vec());
        drop(icons);
        let shown = fresh.is_some_and(|pictures| self.with_mounted_editor(|code| code.set_line_pictures(&pictures)).is_some());
        if shown {
            self.engine_state.side_pictures = Some((tab, revision));
        }
        if shown || pending {
            self.ui.request_redraw();
        }
    }

    fn engine_refresh_workspace_data(&mut self) {
        let root = self.engine_root();
        if self.engine_state.scanned_root == root {
            return;
        }
        self.engine_state.scanned_root = root.clone();
        let preferred = self.editor.active_path().map(Path::to_owned);
        if let Some(view) = workspace_mut!(self) {
            view.set_workspace_data(root, preferred);
        }
    }

    /// The Engine commands. `true` when `id` was one of them. `F8` (Next Problem) is Pause /
    /// Resume while the Engine workspace is up.
    pub(super) fn engine_run_command(&mut self, id: &str) -> bool {
        match id {
            "engine.enter" if self.engine_state.out.is_some() => self.engine_window_to_front(),
            "engine.enter" => self.engine_enter(),
            "engine.leave" if self.engine_state.out.is_some() => self.engine_code_window_to_front(),
            "engine.leave" => self.engine_leave(),
            id if self.shell_run_engine_window_command(id) => {}
            // F5 goes on from a breakpoint in this workspace as well.
            "engine.run" if self.tools.debug.is_game() && self.tools.debug.is_stopped() => {
                self.tools.debug.continue_execution();
            }
            // Who plays again has no use for the last words of the game before.
            "engine.run" if self.engine_is_ending() => {
                self.tools_stop_debugging();
                self.engine_run();
            }
            "engine.run" if self.engine_has_keys() && self.engine_state.child.is_some() => {
                self.engine_stop_or_let_end()
            }
            "engine.run" => self.engine_run(),
            "engine.run_game" => {
                self.engine_enter();
                self.engine_run_game();
            }
            "engine.stop" => self.engine_stop_or_let_end(),
            "engine.step" => self.engine_step(),
            "engine.save_document" | "engine.undo_document" | "engine.redo_document" => {
                if let Some(view) = workspace_mut!(self)
                {
                    if id == "engine.save_document" {
                        view.save_aside();
                    } else {
                        view.history(id == "engine.redo_document");
                    }
                }
            }
            "engine.save_document_as" => {
                let view = workspace!(self);
                if let Some(path) = view.and_then(EngineWorkspaceView::shown_path) {
                    self.engine_save_as(&path);
                }
            }
            "engine.duplicate_character" => {
                self.engine_enter();
                if let Some(view) = workspace_mut!(self)
                {
                    view.choose_character();
                }
            }
            // Somebody may have keys of their own for the names from before both were one window.
            "engine.publish_game" | "hidl.build_center" => self.engine_publish_open(),
            "hidl.build_exe" => self.engine_publish_program(),
            "engine.open_in_engine" => self.engine_open_in_engine(),
            "engine.hot_reload" => self.engine_hot_reload(),
            "engine.pause_resume" => self.engine_pause_resume(),
            "engine.pop_out" if self.engine_state.out.is_some() => self.engine_dock(),
            "engine.pop_out" => self.engine_pop_out(),
            "engine.side_preview" => self.engine_side_toggle(),
            "engine.edit_curve" => {
                if !self.engine_edit_curve() {
                    self.set_status(
                        "Select an entity with a curve field in the Inspector",
                        false,
                    );
                }
            }
            // F9 is the curve editor while the Inspector has a curve to edit.
            "debug.toggle_breakpoint" if self.engine_has_keys() && self.engine_edit_curve() => {}
            "dawn.next_problem" if self.engine_has_keys() => self.engine_pause_resume(),
            other if crate::hidl_project::samples::find_sample_by_command(other).is_some() => {
                if let Some(sample) = crate::hidl_project::samples::find_sample_by_command(other) {
                    self.engine_open_sample(sample.slug);
                }
            }
            _ => return false,
        }
        true
    }

    /// Open one of the sample games in Hex by cloning it into a writable user
    /// workspace (`%LOCALAPPDATA%\HexRS\sample_workspaces\<slug>`) so saving scenes,
    /// `.hex/settings.hor`, and publishing never dirty the module they come from.
    pub(super) fn engine_open_sample(&mut self, slug: &str) {
        let Some(sample) = crate::hidl_project::samples::find_sample(slug) else {
            self.set_status(format!("Unknown sample game '{slug}'."), true);
            return;
        };
        if sample.is_large {
            if crate::hidl_project::samples::is_installed(slug) || self.updates.offers(sample.module_id).is_some() {
                self.new_project_open(Some(("hidl", slug)));
            } else {
                self.set_status(sample.missing(), true);
            }
            return;
        }
        // Beside the rest of what this Hex keeps, so a run with its own data folder stays in it.
        let base = super::session::rust_hex_data_dir().unwrap_or_else(|| std::env::temp_dir().join("HexRS"));
        let dir = base.join("sample_workspaces").join(slug);
        let kept = match crate::hidl_project::samples::put_copy(slug, &dir) {
            Ok(kept) => kept,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.set_status(err.to_string(), true);
                return;
            }
            Err(err) => {
                self.set_status(format!("Can't create a writable copy of the sample '{}': {err}", sample.title), true);
                return;
            }
        };
        let scene = dir.join(sample.entry_scene);
        let asked_for = slug.to_owned();
        if !self.from_the_beginning(move |app| app.engine_open_sample(&asked_for), |app| app.workspace_open_path(dir.clone())) {
            return;
        }
        self.engine_state.scanned_root = None;
        self.engine_enter();
        if scene.is_file()
            && let Some(view) = workspace_mut!(self)
        {
            view.focus_document(scene, 0);
        }
        let mut said = format!("Opened sample: {} ({})", sample.title, dir.display());
        if let Some(kept) = kept {
            said = format!("{said}. Your modified copy was made for an older version of Hex and was moved to {}.", kept.display());
        }
        self.set_status(said, false);
    }

    /// The Engine pill: the workspace is the game's.
    pub(super) fn engine_enter(&mut self) {
        if !self.module_enabled(crate::modules::ModuleId::Engine) {
            self.set_status("The module Engine is disabled", true);
            return;
        }
        if self.engine_state.out.is_some() {
            self.engine_window_up();
            return;
        }
        self.shell_leave_others(WorkspaceMode::Engine);
        let from_dawn = !self.engine_state.active && !self.mode_covers_workbench();
        if !self.engine_state.active {
            // What Dawn has on show is read before the workspace takes over.
            self.engine_track_dawn_focus();
            self.engine_state.active = true;
            let id = self.engine_mount();
            self.ui.set_visible(id, true);
            self.ui.set_focus(Some(id));
            self.shell_set_workspace_mode(WorkspaceMode::Engine);
            self.layout_dirty = true;
        }
        self.engine_apply_dawn_focus();
        if from_dawn {
            self.engine_morph_start(true);
        }
        let hint = if self.engine_state.child.is_some() {
            let text = self.with_keys("Engine workspace: game running. {keys} reloads assets", "engine.hot_reload");
            self.with_keys(&format!("{text}, {{keys}} pauses it"), "engine.pause_resume")
        } else {
            self.with_keys("Engine workspace: {keys} starts the game", "engine.run")
        };
        self.set_status(hint, false);
    }

    /// The files whose unsaved changes the workspace has.
    pub(super) fn engine_unsaved(&self) -> Vec<PathBuf> {
        workspace!(self).map(|view| view.unsaved_texts().map(|(path, ..)| path.to_path_buf()).collect()).unwrap_or_default()
    }

    /// The text of a scene or prefab with unsaved changes in the workspace.
    pub(super) fn engine_unsaved_text(&self, path: &Path) -> Option<String> {
        workspace!(self)?.unsaved_text(path)
    }

    /// Gives such a one another text, as one step of undo there.
    pub(super) fn engine_change_unsaved(&mut self, path: &Path, from: &str, to: &str) -> Result<(), String> {
        let view = workspace_mut!(self).ok_or("it was closed.")?;
        view.change_unsaved(path, from, to.to_owned())
    }

    /// A copy of a scene that the workspace has open, with its steps of undo and what was sculpted in it.
    pub(super) fn engine_lend(&mut self, path: &Path, paints: bool) -> Result<Option<Lent>, String> {
        let Some(view) = workspace_mut!(self) else { return Ok(None) };
        if paints && view.is_brush_painting() {
            return Err(crate::engine::LANDSCAPE_PAINTING.into());
        }
        Ok(view.lend(path))
    }

    /// An agent is about to give a scene this text for a request.
    pub(super) fn engine_asked_for(&mut self, path: &Path, text: &str, request: u64) {
        if let Some(view) = workspace_mut!(self) {
            view.asked_for(path, text, request);
        }
    }

    /// Puts such a copy, or a scene that wasn't open, in its place with what was changed in it. The workspace needn't be on show.
    pub(super) fn engine_take_lent(&mut self, lent: Lent) -> Result<Option<crate::engine::SaveAnswer>, String> {
        if !self.module_enabled(crate::modules::ModuleId::Engine) {
            return Err("the Engine workspace is disabled in the settings.".into());
        }
        let is_new = self.engine_state.widget.is_none();
        let id = self.engine_mount();
        if is_new {
            self.ui.set_visible(id, false);
        }
        workspace_mut!(self).ok_or("it was closed.")?.take_lent(lent)
    }

    /// The scene or prefab in front of the person: the one of the Engine workspace, or of the tab.
    pub(super) fn engine_open_document(&self) -> Option<PathBuf> {
        let shown = || workspace!(self).and_then(EngineWorkspaceView::document_path);
        let tab = || self.editor.active_tab().and_then(|tab| tab.path()).filter(|path| is_entity_document(path));
        let path = if self.engine_has_keys() { shown().or_else(tab) } else { tab().or_else(shown) };
        path.map(Path::to_path_buf)
    }

    /// The scene or prefab that the workspace shows.
    #[cfg(test)]
    pub(super) fn engine_shown(&self) -> Option<&Path> {
        workspace!(self).and_then(EngineWorkspaceView::document_path)
    }

    /// Whether a game preview child process is still running.
    pub(super) fn engine_has_child(&self) -> bool {
        self.engine_state.child.is_some() || self.engine_state.play_waiting
    }

    /// Back to the code workspace. A game that is running keeps running.
    pub(super) fn engine_leave(&mut self) {
        if self.engine_state.active {
            self.engine_kind_put_back();
            self.engine_state.active = false;
            self.engine_carry_back();
            if let Some(id) = self.engine_state.widget {
                self.ui.set_visible(id, false);
            }
            self.shell_set_workspace_mode(WorkspaceMode::Dawn);
            // What the status bar said of the workspace goes with it.
            if self.status.message.starts_with("Engine workspace:") {
                self.set_status("", false);
            }
            self.layout_dirty = true;
            self.ui.request_redraw();
        }
    }

    /// Remembers the scene or prefab Dawn is showing and the line of its caret, so the Engine
    /// opens on the entity the author was reading (or jumped to with Go to Definition).
    fn engine_track_dawn_focus(&mut self) {
        let line = self
            .editor
            .active_tab()
            .map_or(0, |tab| tab.line_col_1based().0.saturating_sub(1));
        let path = self
            .editor
            .active_path()
            .filter(|path| is_entity_document(path));
        let unchanged = match (&self.engine_state.dawn_focus, path) {
            (Some((known, at)), Some(path)) => known == path && *at == line,
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.engine_state.dawn_focus = path.map(|path| (path.to_owned(), line));
        }
    }

    /// Opens the remembered document in the Engine view and selects the entity at its line.
    fn engine_apply_dawn_focus(&mut self) {
        let Some((path, line)) = self.engine_state.dawn_focus.take() else {
            return;
        };
        if let Some(view) = workspace_mut!(self)
        {
            view.focus_document(path, line);
            self.engine_state.carried = view.document_path().map(Path::to_path_buf);
        }
    }

    /// Shows in Dawn the document the Engine ended on, when it is not the one it was handed.
    /// The same document keeps its tab, so the caret and scroll are where they were.
    fn engine_carry_back(&mut self) {
        let Some(carried) = self.engine_state.carried.take() else {
            return;
        };
        let shown = workspace!(self)
            .and_then(EngineWorkspaceView::document_path);
        if let Some(path) = shown.filter(|path| *path != carried) {
            let path = path.to_path_buf();
            self.queue.push(AppAction::OpenFile(path));
        }
    }

    /// A file was chosen while the Engine is in front. A scene or prefab is shown there, on the entity at `line` when
    /// one is given. True when it was; anything else is text, and the code workspace comes to the front for it.
    pub(super) fn engine_show_chosen(&mut self, path: &Path, line: Option<usize>) -> bool {
        if !self.engine_has_keys() {
            return false;
        }
        if !is_entity_document(path) {
            self.engine_leave();
            return false;
        }
        let Some(view) = workspace_mut!(self) else {
            return false;
        };
        view.focus_document(path.to_owned(), line.unwrap_or(0));
        let shown = view.document_path() == Some(path);
        let running = view.running;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.set_status(
            if shown {
                format!("Opened {name}")
            } else if running {
                format!("Stop the game before opening {name}")
            } else {
                format!("Can't open {name}. See the Console of the Engine workspace.")
            },
            !shown,
        );
        self.engine_take_keyboard();
        true
    }

    /// "Open in Engine": the scene or prefab in the editor is shown in the Engine workspace.
    fn engine_open_in_engine(&mut self) {
        self.engine_track_dawn_focus();
        if !self.engine_state.active {
            if self.engine_state.dawn_focus.is_none() {
                self.set_status("Open a .scene.hor or .prefab.hor file", false);
                return;
            }
            self.engine_enter();
            if self.engine_state.out.is_none() {
                return;
            }
            self.engine_window_to_front();
        }
        self.engine_apply_dawn_focus();
    }

    /// What the running game calls the script at `path`: its path below the game's folder.
    /// `None` when no game runs or starts, or the file is not one of its scripts.
    pub(super) fn engine_script_name(&self, path: &Path) -> Option<String> {
        self.engine_state.runtime.as_ref()?;
        script_name(&self.engine_root()?, path)
    }

    /// A script was written, perhaps by another program.
    pub(super) fn engine_follow_script(&mut self, path: &Path, text: &str) {
        self.engine_follow_scripts(vec![(path.to_path_buf(), Some(text.to_owned()))]);
    }

    /// Scripts were written, perhaps by another program, or are gone, which are those without a text. The running game goes on with
    /// them, unless the editor has one that isn't saved yet, since the game has that already. One with a new name is gone and written
    /// at the same time, and the game hears of both at once, or it would have everything in it twice.
    pub(super) fn engine_follow_scripts(&mut self, mut files: Vec<(PathBuf, Option<String>)>) {
        // The Code workspace and the Engine view look at the folder each for itself. One of them doesn't know that a script is gone
        // if only the other one has ever seen it.
        if !files.is_empty() && let Some(root) = self.engine_root() {
            let sent = self.engine_state.sent_scripts.iter().filter(|(_, text)| !text.is_empty()).map(|(name, _)| root.join(name));
            let gone: Vec<_> = sent.filter(|path| !path.exists() && !files.iter().any(|(file, _)| file == path)).collect();
            files.extend(gone.into_iter().map(|path| (path, None)));
        }
        let has_gone = files.iter().any(|(_, text)| text.is_none());
        let mut scripts = Vec::new();
        for (path, text) in files {
            let Some(name) = self.engine_script_name(&path) else { continue };
            // Some programs write a file by putting another one in its place.
            if text.is_none() && path.exists() {
                continue;
            }
            // Under a new name the game doesn't have it yet, not even as it was saved.
            let may_be_new = has_gone && text.is_some() && !self.engine_state.sent_scripts.contains_key(&name);
            let is_held = !may_be_new
                && (0..self.editor.tabs().len()).filter_map(|at| self.editor.tab(at)).any(|tab| {
                    tab.path().and_then(|open| self.engine_script_name(open)).as_ref() == Some(&name) && self.documents_is_unsaved(tab)
                });
            let text = text.unwrap_or_default();
            if !is_held && self.engine_state.sent_scripts.get(&name) != Some(&text) {
                scripts.push((name, text));
            }
        }
        self.engine_reload_scripts(scripts);
    }

    /// The text the running game has of the script it calls `name`, which is at `path`. `None` while it has not taken
    /// what it was sent: it runs an older one then, which nobody has kept.
    pub(super) fn engine_script_as_run(&self, name: &str, path: &Path) -> Option<String> {
        let state = &self.engine_state;
        match state.taken_scripts.get(name) {
            Some(text) => Some(text.clone()),
            None if state.sent_scripts.contains_key(name) => None,
            None => std::fs::read_to_string(path).ok(),
        }
    }

    /// Whether a game was started that hasn't said anything yet.
    pub(super) fn engine_waits_for_game(&self) -> bool {
        self.engine_state.child.is_some() && self.engine_state.runtime.as_ref().is_some_and(|runtime| !runtime.connected())
    }

    #[cfg(test)]
    pub(super) fn engine_is_connected(&self) -> bool {
        self.engine_state.runtime.as_ref().is_some_and(Runtime::connected)
    }

    /// Tells the Engine view that `path` was written, for it to read a script's defaults again.
    pub(super) fn engine_script_saved(&mut self, path: &Path, text: Option<&str>) {
        let Some(view) = workspace_mut!(self) else {
            return;
        };
        match text {
            Some(text) => view.script_saved(path, text),
            None => {
                if let Ok(text) = std::fs::read_to_string(path) {
                    view.script_saved(path, &text);
                }
            }
        }
    }

    /// Hot reloads one script of the running game from `text`. With `replay`, the path the
    /// followed entity would have taken with the new code is asked for first.
    pub(super) fn engine_reload_script(&mut self, name: &str, text: &str, replay: bool) {
        let place = replay
            .then(|| {
                workspace!(self)
                    .and_then(EngineWorkspaceView::followed_place)
            })
            .flatten();
        if let Some((runtime, place)) = self.engine_state.runtime.as_mut().zip(place) {
            runtime.preview_replay(&place, Some((name, text)), &[]);
        }
        self.engine_reload_scripts(vec![(name.to_owned(), text.to_owned())]);
    }

    /// The running game takes all of these at the same time.
    fn engine_reload_scripts(&mut self, scripts: Vec<Script>) {
        if let Some(runtime) = self.engine_state.runtime.as_mut().filter(|_| !scripts.is_empty()) {
            self.engine_state.sent_scripts.extend(scripts.iter().cloned());
            runtime.reload_scripts(scripts);
        }
    }

    /// Asks the running game what is at `world`; without a game to answer, the view goes by the
    /// scene's text.
    fn engine_pick(&mut self, world: glam::Vec2) {
        let asked = self
            .engine_state
            .runtime
            .as_mut()
            .is_some_and(|runtime| runtime.pick_at(world));
        if !asked
            && let Some(view) = workspace_mut!(self)
        {
            view.picked(Picked::default());
        }
    }

    pub(super) fn engine_root(&self) -> Option<PathBuf> {
        self.primary_root()
    }

    fn engine_step(&mut self) {
        if self.engine_state.child.is_none() {
            self.set_status(self.with_keys("Start the game first ({keys}) to step ticks.", "engine.run"), false);
            return;
        }
        if self
            .engine_state
            .runtime
            .as_mut()
            .is_some_and(Runtime::step)
        {
            self.engine_state.paused = true;
            self.engine_sync_view();
            return;
        }
        if let Some(file) = self.engine_pause_file() {
            let _ = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, b"step"));
        }
        self.engine_state.paused = true;
        self.set_status("Advanced one frame (paused)", false);
        self.engine_sync_view();
    }

    fn engine_sync_view(&mut self) {
        let running = self.engine_state.child.is_some();
        let paused = self.engine_state.paused;
        let frame_ms = self.engine_state.frame_ms;
        if let Some(view) = workspace_mut!(self)
        {
            view.set_runtime(running, paused);
            view.frame_ms = frame_ms;
        }
    }

    /// Plays the scene that is open in the Engine workspace, or the game from its first one if a prefab is.
    pub(super) fn engine_run(&mut self) {
        self.engine_state.from_first = false;
        self.engine_state.from_place = None;
        self.engine_state.undebugged = false;
        self.engine_run_again();
    }

    /// Plays the open scene, and whoever plays begins at one of its places.
    fn engine_run_from(&mut self, place: String) {
        self.engine_state.from_first = false;
        self.engine_state.from_place = Some(place);
        self.engine_state.undebugged = false;
        self.engine_run_again();
    }

    /// The same without the debugger, so that nothing stops the scripts and they run as fast as in a published game. While
    /// a marker is chosen the game begins there.
    pub(super) fn engine_run_undebugged(&mut self) {
        let view = workspace!(self);
        if let Some(place) = view.and_then(EngineWorkspaceView::place_to_play) {
            return self.engine_run_from(place);
        }
        self.engine_state.from_first = false;
        self.engine_state.from_place = None;
        self.engine_state.undebugged = true;
        self.engine_run_again();
    }

    /// Plays the game from the scene it starts with.
    fn engine_run_game(&mut self) {
        self.engine_state.from_first = true;
        self.engine_state.from_place = None;
        self.engine_state.undebugged = false;
        self.engine_run_again();
    }

    /// Plays as the last time.
    pub(super) fn engine_run_again(&mut self) {
        if self.engine_state.child.is_some() {
            self.set_status("The game is already running", false);
            return;
        }
        if self.engine_closing() {
            self.engine_state.play_waiting = true;
            self.set_status("The game starts when the previous one has closed", false);
            return;
        }
        self.engine_state.play_waiting = false;
        if self.project_page_refuse() {
            return;
        }
        let from_first = self.engine_state.from_first;
        let open = workspace!(self).filter(|_| !from_first).and_then(EngineWorkspaceView::open_scene);
        let Some(root) = self.engine_root() else {
            self.set_status("Open the folder of the game", true);
            return;
        };
        let Some(Runner {
            program,
            mut args,
            bridge_flag,
        }) = runner_for(&root, open.clone())
        else {
            // A program of HIDL that is no game starts with the same keys, from the workspace that debugs it.
            if open.is_none() && root.join("project.hor").is_file() && publish::entry_scene(&root).is_none() {
                let start = if self.engine_state.undebugged { "run.without_debugging" } else { "debug.continue" };
                self.engine_leave();
                self.queue.push(AppAction::RunCommand(start.to_owned()));
                return;
            }
            self.set_status(
                "Nothing to run: no Cargo.toml, project file or game project in this folder",
                true,
            );
            return;
        };
        let runtime = Runtime::listen().ok();
        let endpoint = runtime.as_ref().map(|runtime| runtime.endpoint().to_owned());
        // With a bridge the runtime player runs the scripts.
        let is_in_the_player = bridge_flag && endpoint.is_some();
        let reach = if is_in_the_player { Reach::in_the_player(&root) } else { Reach::Everything };
        if !self.engine_may_play(&root, reach) {
            return;
        }
        if let Some(view) = workspace_mut!(self)
            && !view.save()
        {
            self.set_status("Save the open scene before starting the preview", true);
            return;
        }
        if let Some(view) = workspace_mut!(self)
        {
            view.warn_before_play();
        }
        if let Some(place) = self.engine_state.from_place.clone().filter(|_| bridge_flag) {
            args.extend(["--from".to_owned(), place]);
        }
        let mut cmd = Command::new(&program);
        if let Some(runtime) = &runtime {
            runtime.let_in(&mut cmd);
        }
        if let Some(endpoint) = endpoint {
            if bridge_flag {
                args.extend(["--bridge".to_owned(), endpoint]);
                // Held before its first tick until the debugger has said where to stop.
                if self.tools.debug.script_stops() > 0 && !self.engine_state.undebugged {
                    args.push("--wait-for-debugger".to_owned());
                }
            } else {
                cmd.env(horizon::bridge::ENVIRONMENT_VARIABLE, endpoint);
            }
        }
        // With what was pressed a game can be played again whose program has ended.
        let kept = if bridge_flag { inputs_of(&root).ok() } else { None };
        if let Some(file) = &kept {
            args.extend(["--keep-inputs".to_owned(), file.to_string_lossy().into_owned()]);
        }
        cmd.args(&args)
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: its output is ours
        }
        let scene = open.or_else(|| publish::entry_scene(&root)).filter(|_| bridge_flag);
        match cmd.spawn() {
            Ok(mut child) => {
                let (tx, rx) = channel();
                if let Some(out) = child.stdout.take() {
                    pump(out, false, tx.clone());
                }
                if let Some(err) = child.stderr.take() {
                    pump(err, true, tx);
                }
                self.engine_state.sent_scripts.clear();
                self.engine_state.taken_scripts.clear();
                self.engine_state.last_fault = None;
                self.engine_state.last_words.clear();
                self.engine_state.fallen = None;
                self.engine_state.stopped = None;
                self.engine_state.runs += 1;
                self.engine_state.keeps_inputs = kept.map(|file| (root.clone(), file));
                self.engine_state.child = Some(child);
                self.engine_state.runtime = runtime;
                // The counts of the run before are not this game's
                self.tools_take_game_heat(Vec::new());
                if !self.tools.debug.is_debugging() {
                    self.tools.debug.ribbon_mut().clear();
                    self.tools.debug.pins_mut().clear_history();
                }
                self.engine_state.lines = Some(rx);
                self.engine_state.paused = false;
                self.engine_clear_pause_file();
                let banner = format!("> {program} {}", args.join(" "));
                self.tools.output.append_line(
                    OutputChannelId::Tasks,
                    banner.clone(),
                    OutputStream::System,
                    false,
                );
                if let Some(view) = workspace_mut!(self)
                {
                    view.push_console(banner, false);
                }
                self.engine_sync_view();
                // What is edited while the game runs shows in it at once.
                if let (Some(scene), Some(view)) = (
                    scene,
                    workspace_mut!(self),
                ) {
                    view.follow_scene(&root.join(scene));
                }
                self.set_status("Game preview started", false);
            }
            Err(err) => self.set_status(format!("Can't start {program}: {err}"), true),
        }
    }

    /// The last game, if its program ended by itself.
    pub(super) fn engine_fallen(&self) -> Option<Fallen> {
        self.engine_state.fallen.clone()
    }

    /// A game that has stopped by a fault since this was last asked.
    pub(super) fn engine_take_stopped(&mut self) -> Option<Stopped> {
        self.engine_state.stopped.take()
    }

    /// Which of the games it is that Hex has started, counted from 1.
    pub(super) const fn engine_run_number(&self) -> u64 {
        self.engine_state.runs
    }

    /// Lets a game that is debugged end by itself, so that a breakpoint in what it ends with is reached. Gives `false`
    /// when there is nothing to wait for, also when it was asked before, and then the game has to be stopped.
    ///
    /// A second Stop is therefore one that doesn't wait.
    pub(super) fn engine_let_end(&mut self) -> bool {
        let debug = &self.tools.debug;
        let has_debugger =
            debug.is_game() && debug.script_breakpoints() > 0 && !debug.is_stopped() && !debug.is_waiting();
        if !has_debugger || self.engine_state.child.is_none() || self.engine_state.ends_since.is_some() {
            return false;
        }
        let runtime = self.engine_state.runtime.as_mut();
        if !runtime.is_some_and(|runtime| runtime.control(BridgeControlAction::Stop)) {
            return false;
        }
        self.engine_state.ends_since = Some(Instant::now());
        self.set_status("Stopping the game. Stop again to terminate it immediately.", false);
        true
    }

    /// A script of this entity stands still, so the workspace shows it when somebody goes there.
    pub(super) fn engine_show_stopped(&mut self, entity: u64) {
        if let Some(view) = workspace_mut!(self) {
            view.stopped_in(entity);
        }
    }

    /// Whether a game that was stopped still has its last words to say.
    pub(super) fn engine_is_ending(&self) -> bool {
        self.engine_state.ends_since.is_some()
    }

    /// Stop, as somebody asks for it.
    fn engine_stop_or_let_end(&mut self) {
        if !self.engine_let_end() {
            self.engine_stop(true);
        }
    }

    /// Stops the game after all when it takes too long to end by itself.
    fn engine_watch_the_end(&mut self) {
        let Some(since) = &mut self.engine_state.ends_since else { return };
        if self.tools.debug.is_stopped() {
            *since = Instant::now();
        } else if since.elapsed() > LAST_WORDS {
            self.engine_stop(true);
        }
    }

    pub(super) fn engine_stop(&mut self, say: bool) {
        self.engine_state.ends_since = None;
        let waiting = std::mem::take(&mut self.engine_state.play_waiting);
        let Some(mut child) = self.engine_state.child.take() else {
            if say {
                let said = if waiting { "Game preview stopped" } else { "No game running" };
                self.set_status(said, false);
            }
            return;
        };
        let mut runtime = self.engine_state.runtime.take();
        // It ends by itself then, so that its scripts can save.
        let asked = runtime.as_mut().is_some_and(|runtime| runtime.control(BridgeControlAction::Stop));
        // Waiting for it takes some hundred milliseconds, which is not for the window's thread.
        let held = Arc::new(());
        self.engine_state.closing = Some(held.clone());
        self.farewell.run("hex-close-game", move || {
            let since = Instant::now();
            while asked && since.elapsed() < LAST_WORDS && matches!(child.try_wait(), Ok(None)) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
            drop(runtime);
            drop(held);
        });
        self.engine_state.last_lines = self.engine_state.lines.take();
        self.engine_state.paused = false;
        self.engine_clear_pause_file();
        self.engine_sync_view();
        if say {
            self.set_status("Game preview stopped", false);
        }
    }

    /// A file was let go over the Engine workspace.
    pub(super) fn engine_drop_file(&mut self, path: PathBuf) {
        self.engine_state.dropped.push(path);
        self.engine_state.dropped_at = Some(Instant::now());
    }

    /// Hands the files that were let go to the Engine, all of them together. While files are dragged over it, a window
    /// doesn't hear where the pointer is, so the first movement after that is waited for.
    pub(super) fn engine_take_dropped(&mut self, mouse: glam::Vec2) {
        // The mouse of the other window says nothing here.
        if self.engine_state.out.is_some() && !self.engine_state.windows.at_work {
            return;
        }
        if self.engine_state.dropped_at.is_none_or(|at| at.elapsed() < DROP_SETTLES) {
            return;
        }
        self.engine_state.dropped_at = None;
        let files = std::mem::take(&mut self.engine_state.dropped);
        if let Some(view) = workspace_mut!(self)
        {
            view.take_files(files, mouse);
        }
    }

    /// When the next frame is owed to the running game or to files that are being taken into the project. `None` without either.
    /// What the folder of the project has to say wakes the window by itself.
    pub(super) fn engine_poll_delay(&self) -> Option<std::time::Duration> {
        if self.engine_state.play_waiting || self.engine_state.last_lines.is_some() {
            return Some(POLL_SHOWN);
        }
        let game = poll_delay(
            self.engine_state.child.is_some(),
            self.engine_has_keys(),
            self.engine_state.paused,
        );
        let view = workspace!(self).filter(|_| self.engine_has_keys());
        let taking = view.is_some_and(EngineWorkspaceView::is_taking_files);
        let files = (taking || !self.engine_state.dropped.is_empty()).then_some(DROP_SETTLES / 4);
        let unsure = view.and_then(EngineWorkspaceView::files_delay);
        game.into_iter().chain(files).chain(unsure).min()
    }

    /// Whether the last stopped game still has its files.
    fn engine_closing(&self) -> bool {
        self.engine_state.closing.as_ref().is_some_and(|held| Arc::strong_count(held) > 1)
    }

    fn engine_pause_file(&self) -> Option<PathBuf> {
        Some(
            self.engine_root()?
                .join(".hex")
                .join("engine")
                .join("pause"),
        )
    }

    fn engine_clear_pause_file(&self) {
        if let Some(file) = self.engine_pause_file() {
            let _ = std::fs::remove_file(file);
        }
    }

    /// `F8` in the Engine workspace.
    fn engine_pause_resume(&mut self) {
        if self.engine_state.child.is_none() {
            self.set_status("No game running. Start one with \"Engine: Play Current Scene\".", false);
            return;
        }
        // A script that stands at a breakpoint goes on through the debugger.
        if self.tools.debug.is_game() && self.tools.debug.is_stopped() {
            self.tools.debug.continue_execution();
            return;
        }
        let paused = !self.engine_state.paused;
        let action = if paused {
            BridgeControlAction::Pause
        } else {
            BridgeControlAction::Resume
        };
        if self
            .engine_state
            .runtime
            .as_mut()
            .is_some_and(|runtime| runtime.control(action))
        {
            self.engine_state.paused = paused;
            self.engine_sync_view();
            return;
        }
        let Some(file) = self.engine_pause_file() else {
            return;
        };
        let done = if paused {
            file.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, b"paused"))
        } else {
            std::fs::remove_file(&file).or_else(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(e)
                }
            })
        };
        match done {
            Ok(()) => {
                self.engine_state.paused = paused;
                self.engine_sync_view();
                self.set_status(
                    if paused {
                        "Game preview paused"
                    } else {
                        "Game preview resumed"
                    },
                    false,
                );
            }
            Err(err) => self.set_status(format!("Can't pause the game: {err}"), true),
        }
    }

    /// `Ctrl+Alt+R` in the Engine workspace.
    fn engine_hot_reload(&mut self) {
        if !self.engine_on_show() {
            self.set_status(
                "Hot Reload Assets is only available in the Engine workspace",
                false,
            );
            return;
        }
        let Some(root) = self.engine_root() else {
            self.set_status("Open the folder of the game", true);
            return;
        };
        let assets = root.join("assets");
        if !assets.is_dir() {
            self.set_status("No assets folder in this project", false);
            return;
        }
        let mut left = MOST_ASSETS;
        let touched = touch_all(&assets, &mut left);
        self.set_status(
            format!("Hot reload: {touched} asset file(s) updated"),
            false,
        );
    }

    /// Tells the language server what other programs did to the scripts, scenes and prefabs of the project, or its
    /// errors would stay after they were repaired. A running game hears of the scripts, also when nobody has looked at the
    /// Engine workspace yet, which hears of them by itself.
    fn engine_follow_project(&mut self) {
        let changes = self.engine_project_news();
        if !changes.is_empty() {
            let now = self.now_ms();
            self.tools.on_files_changed(&changes, now);
            if let Some(view) = self.engine_state.side.and_then(|id| self.ui.get_mut::<SidePreview>(id)) {
                let files: Vec<_> = changes.iter().map(|(path, _)| path.clone()).collect();
                view.files_changed(&files);
            }
            let scripts = changes.into_iter().filter(|(path, _)| self.engine_script_name(path).is_some());
            let scripts = scripts.filter_map(|(path, change)| match change {
                FileChange::Deleted => Some((path, None)),
                _ => std::fs::read_to_string(&path).ok().map(|text| (path, Some(text))),
            });
            let scripts = scripts.collect();
            self.engine_follow_scripts(scripts);
        }
        let renamed = std::mem::take(&mut self.engine_state.project_files.renamed);
        self.engine_follow_names(&renamed);
    }

    /// What is new in the folder of the project since the last time. The Engine workspace writes scripts too, those of the
    /// kinds of markers for one, so what the folder has is looked up as soon as a project is open in either workspace.
    fn engine_project_news(&mut self) -> Vec<(PathBuf, FileChange)> {
        let is_hidl = |path: &Path| path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("hor"));
        let is_wanted = if self.engine_state.active {
            !self.engine_state.project_files.has_begun()
        } else {
            self.engine_state.child.is_some() || self.editor.active_path().is_some_and(is_hidl)
        };
        let Some(root) = self.engine_root().filter(|_| is_wanted) else { return Vec::new() };
        let news = self.engine_state.project_files.poll(&root).into_iter();
        news.map(|(path, there)| (path, if there { FileChange::Changed } else { FileChange::Deleted })).collect()
    }

    /// Files of the project are called something else now. The scenes, prefabs and scripts that name them go along, in the
    /// text of who has them open with unsaved changes and otherwise on the disk. Told twice it finds nothing any more.
    pub(super) fn engine_follow_names(&mut self, moved: &[Moved]) {
        if moved.is_empty() {
            return;
        }
        let Some((root, names)) = self.engine_root().and_then(|root| Some((root.clone(), Names::new(&root, moved)?))) else {
            return;
        };
        self.editor.finish_saves();
        let view = workspace_mut!(self);
        let mut taken = view.map(|view| view.take_names(&names)).unwrap_or_default();
        self.unmount_active_editor();
        let unsaved: Vec<PathBuf> = (self.editor.tabs().iter().filter(|tab| tab.is_dirty()))
            .filter_map(|tab| tab.path().filter(|path| path.starts_with(&root)).map(Path::to_path_buf))
            .collect();
        let named_there = self.with_editor(|editor| {
            let mut named = Vec::new();
            for path in &unsaved {
                let at = (0..editor.tab_count()).find(|at| editor.tab(*at).and_then(|tab| tab.path()) == Some(path));
                let Some(tab) = at.and_then(|at| editor.tab_mut(at)) else { continue };
                let place = |line: usize, column: usize| LspPosition::new(line as u32, column as u32);
                let edits: Vec<_> = (tab.document().lines().iter().enumerate())
                    .flat_map(|(line, text)| names.edits(text).into_iter().map(move |edit| (line, edit)))
                    .map(|(line, (at, name))| TextEdit::new(LspRange::new(place(line, at.start), place(line, at.end)), name))
                    .collect();
                if !edits.is_empty() && apply_lsp_edits(tab.document_mut(), &edits, PositionEncodingKind::Utf8) {
                    named.push(path.clone());
                }
            }
            named
        });
        if !named_there.is_empty() {
            self.tabs_dirty = true;
            self.mount_active_editor();
        }
        taken.extend(named_there);
        let written = names.write(&root, |path| taken.iter().chain(&unsaved).any(|other| other == path));
        let mut said = Vec::new();
        for (path, written) in written {
            match written {
                Ok(()) => taken.push(path),
                Err(error) => said.push((format!("Can't rename the references in {}: {error}", path.display()), true)),
            }
        }
        taken.sort();
        taken.dedup();
        let first = taken.first().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned());
        let what = names.said();
        match (first, taken.len()) {
            (Some(first), 1) => said.push((format!("{what}. References updated in {first}."), false)),
            (Some(first), count) => said.push((format!("{what}. References updated in {first} and {} more files.", count - 1), false)),
            (None, _) => {}
        }
        for (text, is_error) in said {
            let view = workspace_mut!(self);
            if let Some(view) = view {
                view.push_console(text.clone(), is_error);
            }
            self.set_status(text, is_error);
        }
    }

    /// Shows what the game has against its newest scripts. With the next save that it takes, or when it ends, that goes again.
    fn engine_follow_refusal(&mut self) {
        let none = Trouble::default();
        let runtime = self.engine_state.runtime.as_ref();
        let trouble = runtime.map_or(&none, Runtime::trouble);
        if *trouble == self.engine_state.trouble {
            return;
        }
        let (trouble, still_runs) = (trouble.clone(), runtime.is_some_and(Runtime::connected));
        let root = self.engine_root().unwrap_or_default();
        let mut refused = Vec::new();
        if let Some(waits) = &trouble.refused {
            refused.extend(refused_scripts(&waits.why, &waits.scripts, &waits.settled, &root));
        }
        if let Some((why, scripts)) = &trouble.failed {
            refused.extend(refused_scripts(why, scripts, &[], &root));
        }
        if let (Some((_, sentence)), Some(first)) = (trouble.says(), refused.first()) {
            let name = first.path.file_name().unwrap_or_default().to_string_lossy();
            let what = first.message.lines().next().unwrap_or_default();
            let said = format!("{sentence}. {name}:{}: {what}", first.line + 1);
            self.set_status(said, true);
        } else if still_runs {
            self.set_status("Scripts reloaded in the running game", false);
        }
        (self.engine_state.trouble, self.engine_state.refused) = (trouble, refused);
        self.diagnostics_dirty = true;
        self.ui.request_redraw();
    }

    /// The game waits for a new text of each script that it refused, or to hear that it is gone. If a change was thrown away that
    /// only the editor had, the file has the right text, and nobody else sends it.
    fn engine_look_at_refused(&mut self) {
        let runtime = self.engine_state.runtime.as_ref();
        let Some(refused) = runtime.and_then(|runtime| runtime.trouble().refused.as_ref()) else { return };
        if self.engine_state.refused_seen.is_some_and(|at| at.elapsed() < LOOK_AT_REFUSED) {
            return;
        }
        let scripts = refused.scripts.clone();
        self.engine_state.refused_seen = Some(Instant::now());
        let Some(root) = self.engine_root() else { return };
        let read = |path: PathBuf| match std::fs::read_to_string(&path) {
            Ok(text) => Some((path, Some(text))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some((path, None)),
            Err(_) => None,
        };
        self.engine_follow_scripts(scripts.iter().filter_map(|script| read(root.join(script))).collect());
    }

    /// Every frame: what the game wrote goes to the Tasks output and the Engine console,
    /// frame time is updated, and the end of the game is noticed.
    pub(super) fn engine_tick(&mut self) {
        if !self.engine_state.active {
            self.engine_track_dawn_focus();
        }
        self.engine_follow_project();
        self.engine_side_sync();
        self.engine_publish_tick();
        // A window of its own looks after the workspace itself, for as long as it draws.
        if !self.engine_window_draws() {
            if self.engine_on_show() {
                self.engine_tell_bar();
            }
            self.engine_tick_workspace();
        }
    }

    /// The part of this that the window does which shows the workspace.
    pub(super) fn engine_tick_workspace(&mut self) {
        let is_trusted = self.tools.is_workspace_trusted();
        if let Some(view) = workspace_mut!(self) {
            view.set_trusted(is_trusted);
        }
        let view = workspace!(self).filter(|_| self.engine_on_show());
        let unreadable = view.map_or_else(Vec::new, EngineWorkspaceView::unreadable_places);
        if unreadable != self.engine_state.unreadable {
            self.engine_state.unreadable = unreadable;
            self.diagnostics_dirty = true;
        }
        if self.engine_state.play_waiting && !self.engine_closing() {
            self.engine_run_again();
        }
        self.engine_follow_refusal();
        if !self.engine_on_show() && self.engine_state.child.is_none() {
            self.engine_state.last_frame_at = None;
            if workspace!(self).is_some_and(EngineWorkspaceView::follows_folder)
                && let Some(view) = workspace_mut!(self)
            {
                view.leave_folder();
            }
            return;
        }
        if self.engine_has_keys() {
            let pending = self.engine_state.pending_shortcut.take();
            let actions: Vec<_> = self.queue.drain().collect();
            let mut queued = false;
            for action in actions {
                let command = match action {
                    AppAction::SaveActive => Some("engine.save_document"),
                    AppAction::SaveActiveAs => Some("engine.save_document_as"),
                    AppAction::Undo => Some("engine.undo_document"),
                    AppAction::Redo => Some("engine.redo_document"),
                    _ => None,
                };
                if let Some(command) = command {
                    queued |= Some(command) == pending;
                    self.queue.push(AppAction::RunCommand(command.into()));
                } else {
                    self.queue.push(action);
                }
            }
            if let Some(command) = pending.filter(|_| !queued) {
                self.queue.push(AppAction::RunCommand(command.into()));
            }
        }
        // The heat is beside the code of a script, which the Engine view covers.
        let shows_heat = self.tools_state.extras.heatmap.enabled
            && !self.engine_state.active
            && self.editor.active_path().is_some_and(|path| path.extension().is_some_and(|kind| kind == "hor"));
        let view = workspace!(self);
        let shows_drawings = view.is_none_or(EngineWorkspaceView::shows_drawings);
        if let Some(runtime) = &mut self.engine_state.runtime {
            runtime.show_heat(shows_heat);
            runtime.show_drawings(shows_drawings);
            let pins = self.tools.debug.pins().rows();
            runtime.set_pinned(pins.iter().map(|pin| pin.name()));
        }
        let mut sample = self.engine_state.runtime.as_mut().map(Runtime::poll);
        self.engine_look_at_refused();
        self.engine_follow_refusal();
        if let Some(ribbon) = sample.as_mut().and_then(|sample| sample.ribbon.take()) {
            self.engine_take_ribbon(ribbon);
        }
        if let Some((text, refused)) = sample.as_mut().and_then(|sample| sample.told.take()) {
            self.set_status(text, refused);
        }
        if let Some((name, why)) = sample.as_mut().and_then(|sample| sample.not_loaded.take()) {
            self.engine_state_not_loaded(&name, why);
        }
        let view = workspace_mut!(self);
        if let Some((name, new)) = view.and_then(EngineWorkspaceView::take_renamed_state) {
            if new == BEFORE_LOADING {
                self.set_status(format!("\u{201c}{new}\u{201d} is reserved for the state before loading a snapshot. Choose another name."), true);
            } else {
                self.engine_ask_state("rename_state", json!({ "name": name, "newName": new }));
            }
        }
        // Before the counts, which are of the new lines from then on.
        for (name, text) in sample.as_mut().map(|sample| std::mem::take(&mut sample.taken)).unwrap_or_default() {
            if let Some(root) = self.engine_root() {
                self.tools_game_runs(&root.join(&name), &text);
            }
            self.engine_state.taken_scripts.insert(name, text);
        }
        // The editor's gutter and the Engine view both show how hot the lines are.
        if let Some(heat) = sample.as_ref().and_then(|sample| sample.heat.clone()) {
            self.tools_take_game_heat(heat);
        }
        if let Some(paused) = sample.as_ref().and_then(|sample| sample.paused) {
            self.engine_state.paused = paused;
        }
        let now = Instant::now();
        if let Some(prev) = self.engine_state.last_frame_at {
            let dt_ms = (now - prev).as_secs_f32() * 1000.0;
            if dt_ms > 0.1 && dt_ms < 500.0 {
                self.engine_state.frame_ms = self.engine_state.frame_ms * 0.9 + dt_ms * 0.1;
            }
        }
        self.engine_state.last_frame_at = Some(now);

        let mut wrote = false;
        let mut failed = None;
        let mut collected = Vec::new();
        let closed = !self.engine_closing();
        for rx in [&self.engine_state.last_lines, &self.engine_state.lines].into_iter().flatten() {
            for line in rx.try_iter().take(500) {
                let stream = if line.stderr {
                    OutputStream::Stderr
                } else {
                    OutputStream::Stdout
                };
                self.tools.output.channel_mut(OutputChannelId::Tasks).grow(&line.text, stream, line.whole.is_some());
                if let Some(whole) = line.whole.as_ref().filter(|_| line.stderr) {
                    note_fault(&mut self.engine_state.last_fault, whole);
                    note_words(&mut self.engine_state.last_words, whole);
                    failed = failed.or_else(|| script_fault(whole));
                }
                collected.push(line);
                wrote = true;
            }
        }
        if closed && !wrote {
            self.engine_state.last_lines = None;
        }
        if let (Some(why), true, Some(root)) = (failed, self.engine_state.child.is_some(), self.engine_root()) {
            self.engine_state.stopped = Some(Stopped { root, why, run: self.engine_state.runs });
        }
        let (mut open, mut asked_map) = (Vec::new(), None);
        let mut editor_dialog = None;
        let mut install_modules = false;
        let (mut rewritten, mut renamed) = (Vec::new(), Vec::new());
        let bounds = self.engine_workspace_bounds();
        // A name that changes in every file leaves those alone.
        let unsaved: Vec<PathBuf> = (self.editor.tabs().iter().filter(|tab| tab.is_dirty()))
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect();
        if (self.engine_on_show() || !collected.is_empty() || sample.is_some())
            && let Some(view) = workspace_mut!(self)
        {
            for line in collected {
                view.grow_console(&line.text, line.stderr, line.whole.is_some());
            }
            view.set_runtime(self.engine_state.child.is_some(), self.engine_state.paused);
            view.frame_ms = self.engine_state.frame_ms;
            let refused = self.engine_state.trouble.says().map(|says| says.0).zip(self.engine_state.refused.first());
            if view.refused.as_ref().map(|(sign, why)| (*sign, why)) != refused {
                view.refused = refused.map(|(sign, why)| (sign, why.clone()));
                wrote = true;
            }
            if let Some(bounds) = bounds {
                wrote |= view.follow_incoming(bounds);
            }
            view.unsaved_tabs = unsaved;
            // The folder first, for it says when the open documents are to be looked at.
            let news = view.follow_folder();
            wrote |= news.redraw | view.follow_files();
            (rewritten, renamed) = (news.scripts, news.moved);
            if let Some(runtime) = self.engine_state.runtime.as_mut().filter(|runtime| runtime.connected()) {
                for path in news.assets {
                    runtime.send(&BridgeMessage::ReloadAsset { path, request_id: None });
                }
            }
            let refreshed = sample.as_ref().is_some_and(|sample| {
                sample.rows.is_some()
                    || sample.metrics.is_some()
                    || sample.changes.is_some()
                    || sample.history.is_some()
                    || sample.states.is_some()
                    || !sample.logs.is_empty()
            });
            if let Some(sample) = sample {
                view.runtime_sample(sample);
            }
            open = view.drain_open();
            asked_map = view.take_asked_map();
            editor_dialog = view.take_editor_file_dialog();
            install_modules = view.take_character_install_request();
            if let Some(runtime) = &mut self.engine_state.runtime
                && runtime.connected()
            {
                let edits = view.live_edits();
                for edit in &edits {
                    runtime.send(edit);
                }
                // While a movement number is dragged, the game is asked where it would lead.
                if self
                    .engine_state
                    .override_asked
                    .is_none_or(|at| at.elapsed() >= OVERRIDE_EVERY)
                    && let Some((entity, component, field, value)) = movement_override(&edits)
                {
                    self.engine_state.override_asked = Some(Instant::now());
                    runtime.preview_replay(&entity, None, &[(component, field, value)]);
                }
            }
            if wrote || refreshed {
                engine_ui!(self).request_redraw();
            }
        }
        self.engine_follow_scripts(rewritten);
        self.engine_follow_names(&renamed);
        // A drag of the Time Ribbon takes the running game with it.
        if self.engine_state.child.is_some()
            && let Some(tick) = self.tools.debug.ribbon_mut().take_engine_target()
        {
            self.engine_rewind(tick);
        }
        // Continue in the debugger, for a game that no line of a script holds.
        if self.tools.debug.ribbon_mut().take_goes_on() && self.engine_state.paused {
            self.engine_pause_resume();
        }
        self.engine_send_camera();
        if let Some(asked) = asked_map {
            self.engine_ask_for_map(asked);
        }
        if install_modules {
            self.updates_run_command("help.modules");
        }
        if let Some(dialog) = editor_dialog {
            let picked = dialog.picked;
            self.pick(&dialog.request, move |_, path| {
                picked(Path::new(&path));
            });
        }
        for (path, location) in open {
            let action = if let Some((line, column)) = location {
                AppAction::OpenFileAt { path, line, column }
            } else {
                AppAction::OpenFile(path)
            };
            self.engine_leave();
            self.queue.push(action);
        }
        self.engine_watch_the_end();
        let ended = self
            .engine_state
            .child
            .as_mut()
            .and_then(|child| child.try_wait().ok().flatten());
        if let Some(status) = ended {
            // Its last words may have come after the look above.
            let rest: Vec<_> = self.engine_state.lines.take().map(|lines| lines.try_iter().collect()).unwrap_or_default();
            for line in rest {
                if let Some(whole) = line.whole.as_ref().filter(|_| line.stderr) {
                    note_fault(&mut self.engine_state.last_fault, whole);
                    note_words(&mut self.engine_state.last_words, whole);
                }
                let view = workspace_mut!(self);
                if let Some(view) = view {
                    view.grow_console(&line.text, line.stderr, line.whole.is_some());
                }
            }
            self.engine_state.child = None;
            self.engine_state.runtime = None;
            self.engine_state.lines = None;
            self.engine_state.paused = false;
            self.engine_clear_pause_file();
            self.engine_sync_view();
            self.engine_follow_refusal();
            let was_asked = self.engine_state.ends_since.take().is_some();
            if let Some((root, inputs)) = self.engine_state.keeps_inputs.take().filter(|_| !status.success() && !was_asked) {
                let words = std::mem::take(&mut self.engine_state.last_words).into();
                let why = self.engine_state.last_fault.as_deref().map_or_else(|| format!("the process exited ({status})"), in_short);
                self.engine_state.stopped = Some(Stopped { root: root.clone(), why, run: self.engine_state.runs });
                self.engine_state.fallen = Some(Fallen::of_the_person(root, inputs, words, status));
            }
            let said = match self.engine_state.last_fault.take().filter(|_| !status.success()) {
                None if was_asked && status.success() => "Game preview stopped".to_owned(),
                Some(fault) => format!("Game stopped: {fault}"),
                None => format!("Game exited ({status})"),
            };
            self.set_status(said, !status.success());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{note_fault, pieces, script_name};
    use crate::app::shortcut_tests::{app, with_a_file};

    #[test]
    fn a_line_is_shown_before_it_ends() {
        let (mut held, mut line) = (Vec::new(), String::new());
        let mut read = |bytes: &[u8], end: bool| {
            held.extend_from_slice(bytes);
            pieces(&mut held, &mut line, end)
        };
        let piece = |text: &str, whole: Option<&str>| (text.to_owned(), whole.map(str::to_owned));
        assert_eq!(read(b"one", false), [piece("one", None)]);
        assert_eq!(read(b" two\r\nthree\n", false), [piece(" two", Some("one two")), piece("three", Some("three"))]);
        // A letter of two bytes, and the end of a line, that come in halves.
        assert_eq!(read(b"caf\xc3", false), [piece("caf", None)]);
        assert_eq!(read(b"\xa9\r", false), [piece("\u{e9}", None)]);
        assert_eq!(read(b"\n", false), [piece("", Some("caf\u{e9}"))]);
        // What is no text at all doesn't end it.
        assert_eq!(read(b"\xff!", false), [piece("\u{fffd}!", None)]);
        assert_eq!(read(b"", true), [piece("", Some("\u{fffd}!"))]);
        assert!(read(b"", true).is_empty());
    }

    #[test]
    fn the_reason_of_the_end_is_what_the_player_said() {
        let mut kept = None;
        let lines = ["", "a warning of the driver", "horizon-player: scripts/A.hor:16: Unknown name 'B'", "note: more"];
        for line in lines {
            note_fault(&mut kept, line);
        }
        assert_eq!(kept.as_deref(), Some("scripts/A.hor:16: Unknown name 'B'"));
        for line in ["horizon-player: script compilation failed:", "", "a.hor:47: R001 unknown name", "b.hor:3: another"] {
            note_fault(&mut kept, line);
        }
        assert_eq!(kept.as_deref(), Some("script compilation failed: a.hor:47: R001 unknown name"));
    }

    #[test]
    fn a_game_that_cargo_builds_waits_until_its_folder_is_trusted() {
        let (mut window, folder) = with_a_file("trust-game");
        let project = folder.join("project");
        let manifest = project.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"game\"\nversion = \"0.1.0\"\nedition = \"2024\"\n").unwrap();
        let hex = app(&mut window);
        hex.engine_enter();
        hex.engine_run_game();
        // It is asked in the window where Play was pressed, so not on a card, which only the first window has.
        let asked = hex.asked().expect("a question");
        assert!(asked.starts_with("This game runs as a separate process") && asked.contains(&project.display().to_string()), "{asked}");
        assert!(hex.engine_state.child.is_none());
        hex.leave_question();
        assert!(!hex.tools.policy.trusts(&project));
        hex.engine_run_game();

        // It goes on after the yes, and finds nothing to run any more.
        std::fs::remove_file(manifest).unwrap();
        hex.answer("Trust and Play");
        assert!(hex.tools.policy.trusts(&project) && hex.asked().is_none());
        assert!(hex.engine_state.child.is_none());
        let said = hex.status_info().message.clone();
        assert!(said.contains("no Cargo.toml"), "{said}");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn only_scripts_below_the_game_folder_are_reloaded() {
        let root = Path::new("game");
        let name = |file: &str| script_name(root, &root.join(file));
        assert_eq!(
            name("scripts/player.hor").as_deref(),
            Some("scripts/player.hor")
        );
        assert_eq!(name("scenes/level.scene.hor"), None);
        assert_eq!(name("project.hor"), None);
        assert_eq!(name("assets/hero.png"), None);
        assert_eq!(script_name(root, Path::new("other/player.hor")), None);
    }
}

#[cfg(test)]
mod margin_tests {
    use glam::vec2;
    use horizon::ui::editor::CodeEditor;
    use horizon_core::Rect;
    use horizon_input::InputState;
    use horizon_ui::{Action, FloatingCard};

    use super::{SIDE_SHAPE, side_size};
    use crate::HexApp;
    use crate::app::args::LaunchOptions;

    /// A PNG of one opaque pixel.
    const ONE_PIXEL: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x38,
        0x91, 0x62, 0xf4, 0x1f, 0x00, 0x05, 0xb4, 0x02, 0x5e, 0x1f, 0x3a, 0xfb, 0xcb, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn a_scene_gets_margin_pictures_and_the_live_view_only_when_asked() {
        let dir = std::env::temp_dir().join(format!("hex-margin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        let picture = dir.join("block.png");
        std::fs::write(&picture, ONE_PIXEL).expect("picture written");
        let project = dir.join("project.hor");
        std::fs::write(&project, "").expect("project written");
        let scene = dir.join("level.scene.hor");
        std::fs::write(
            &scene,
            "scene 2d\nentity Block {\n  Sprite2D sprite {\n    asset: \"block.png\",\n  },\n}\n",
        )
        .expect("scene written");

        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(scene.clone(), None, None);
        app.sync_editor_tabs();
        app.mount_active_editor();
        let view = Rect::new(0.0, 0.0, 1440.0, 900.0);
        let mut pictures = 0;
        for _ in 0..200 {
            app.ui.update(&InputState::default(), view, 1.0 / 60.0);
            app.engine_side_sync();
            pictures = app
                .with_mounted_editor(|code: &mut CodeEditor| code.line_pictures().len())
                .unwrap_or(0);
            if pictures > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(pictures, 1, "the entity's sprite is in the margin");
        assert!(app.engine_state.side_area.is_none(), "no live view unasked");

        app.engine_side_toggle();
        app.engine_side_sync();
        assert!(app.engine_state.side_area.is_some(), "the live view shows");
        let card = app.engine_state.side_card.expect("its card");
        assert_eq!(app.ui.get::<FloatingCard>(card).expect("its card").title, "level");
        assert!(app.session_scene_preview().is_some_and(|kept| kept.is_open), "the project has it like this from now on");

        assert!(app.engine_side_action(card, &Action::Custom(FloatingCard::CLOSED.into())));
        app.engine_side_sync();
        assert!(app.engine_state.side_area.is_none() && !app.engine_side_is_on(), "the switch at the tabs goes out with it");

        let _ = std::fs::remove_file(picture);
        let _ = std::fs::remove_file(scene);
        let _ = std::fs::remove_file(project);
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn the_preview_keeps_its_shape_and_leaves_room_for_the_text() {
        for editor in [vec2(1600.0, 900.0), vec2(900.0, 700.0), vec2(1400.0, 460.0)] {
            let size = side_size(editor, None).expect("there is room");
            let content = size - FloatingCard::AROUND;
            assert!((content.x / content.y - SIDE_SHAPE).abs() < 0.03, "{editor} gets {size}");
            assert!(size.x <= editor.x * 0.42 + 1.0 && size.y <= editor.y * 0.6 + 1.0, "{editor} gets {size}");
        }
        assert_eq!(side_size(vec2(420.0, 700.0), None), None, "it would hide the text");
        assert_eq!(side_size(vec2(1600.0, 900.0), Some(vec2(700.0, 500.0))), Some(vec2(700.0, 500.0)));
        let shrunk = side_size(vec2(800.0, 500.0), Some(vec2(700.0, 500.0)));
        assert_eq!(shrunk, Some(vec2(560.0, 425.0)), "a size that somebody chose gives way in a small window");
    }

    #[test]
    fn a_game_is_paused_after_a_step_back() {
        use crate::engine::runtime::{Runtime, tests::{WayIn, fake_game}};
        let mut runtime = Runtime::listen().expect("a door");
        let game = fake_game(WayIn::of(&runtime));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while runtime.history().is_none() && std::time::Instant::now() < deadline {
            runtime.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.engine_state.runtime = Some(runtime);
        assert!(!app.engine_is_paused());
        let view = app.engine_mount();
        app.engine_handle_action(view, &Action::Custom("engine:back".into()));
        assert!(app.engine_is_paused(), "it holds one tick earlier");
        // The link ends with the window, so the game has to have answered before.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let runtime = app.engine_state.runtime.as_mut().expect("the game");
            if runtime.history().is_some_and(|history| history.tick == 3) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "the game never answered");
            runtime.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(app);
        let asked = game.join().expect("the game ends with the link");
        assert!(asked.iter().any(|asked| asked["op"] == "rewind_to_tick" && asked["args"]["tick"] == 9), "{asked:?}");
    }

    #[test]
    fn a_running_game_wakes_an_idle_window() {
        use super::{POLL_QUIET, POLL_SHOWN, poll_delay};

        assert_eq!(poll_delay(false, true, false), None);
        assert_eq!(poll_delay(true, true, false), Some(POLL_SHOWN));
        assert_eq!(poll_delay(true, true, true), Some(POLL_QUIET));
        assert_eq!(poll_delay(true, false, false), Some(POLL_QUIET));
    }
}

#[cfg(test)]
mod large_scene_tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use horizon::GameEngine;

    use super::*;
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::app::typing_tests::Window;

    /// A scene like a big 3D one: many entities with a few lines each, half of them made from prefabs.
    fn large_scene(folder: &Path, entities: usize) -> PathBuf {
        let _ = fs::remove_dir_all(folder);
        for part in ["scenes", "prefabs", "assets"] {
            fs::create_dir_all(folder.join("project").join(part)).expect("a temporary folder");
        }
        let project = folder.join("project");
        fs::write(project.join("project.hor"), "project { name: \"Large\" }\n").expect("written");
        for prefab in 0..20 {
            let text = format!(
                "prefab 2d\nentity Thing{prefab} {{\n  position: (0, 0),\n  Sprite2D sprite {{\n    asset: \"assets/t{prefab}.png\",\n  }},\n}}\n"
            );
            fs::write(
                project.join(format!("prefabs/thing{prefab}.prefab.hor")),
                text,
            )
            .expect("written");
        }
        let mut text = "scene 2d\n".to_owned();
        for id in 0..entities {
            let base = if id % 2 == 0 {
                format!(" : prefabs.thing{}", id % 20)
            } else {
                String::new()
            };
            text += &format!(
                "\nentity Part{id}{base} {{\n  position: ({id}, 4),\n  Sprite2D sprite {{\n    asset: \"assets/t{}.png\",\n    tint: 0xffffff,\n    order_in_layer: 3\n  }}\n}}\n",
                id % 20
            );
        }
        let scene = project.join("scenes/large.scene.hor");
        fs::write(&scene, text).expect("written");
        scene
    }

    fn app(window: &mut Window) -> &mut HexApp {
        window.0.top_scene_mut::<HexApp>().expect("the app")
    }

    #[test]
    fn a_scene_chosen_in_the_search_box_opens_in_the_workspace_in_front() {
        let folder = std::env::temp_dir().join(format!("hex-chosen-scene-{}", std::process::id()));
        let scene = large_scene(&folder, 4);
        let other = scene.with_file_name("other.scene.hor");
        fs::write(&other, "scene 2d\nentity Only { position: (0, 0) }\n").expect("written");
        let script = scene.with_file_name("notes.hor");
        fs::write(&script, "// nothing\n").expect("written");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        app(&mut window).open_folder(folder.join("project"));
        window.frame();
        // The scene in the Engine, the file in front in the code workspace, and which of the two is in front.
        let choose = |window: &mut Window, path: &Path| {
            app(window).nav_choose_file(path.to_owned(), None);
            window.frame();
            window.frame();
            let app = app(window);
            let engine = app.engine_active();
            let shown = app
                .engine_state
                .widget
                .and_then(|id| app.ui.get::<EngineWorkspaceView>(id))
                .and_then(EngineWorkspaceView::document_path)
                .map(Path::to_path_buf);
            let text = app.with_editor(|editor| editor.active_path().map(Path::to_path_buf));
            (engine, shown.filter(|_| engine), text)
        };
        let first = choose(&mut window, &scene);
        assert_eq!(first, (false, None, Some(scene.clone())), "as text");
        app(&mut window).engine_enter();
        window.frame();
        let second = choose(&mut window, &other);
        assert_eq!(
            second,
            (true, Some(other.clone()), Some(scene.clone())),
            "in the Engine"
        );
        let third = choose(&mut window, &script);
        assert_eq!(
            third,
            (false, None, Some(script.clone())),
            "text comes to the front"
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_script_that_the_engine_workspace_writes_is_news_for_the_code() {
        let folder = std::env::temp_dir().join(format!("hex-news-of-the-engine-{}", std::process::id()));
        let scene = large_scene(&folder, 4);
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        // The Engine is in front from the first frame on, as after a start that goes on where one was.
        app(&mut window).open_folder(folder.join("project"));
        app(&mut window).engine_enter();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !app(&mut window).engine_state.project_files.has_begun() {
            assert!(std::time::Instant::now() < deadline, "nobody looks at the folder");
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(app(&mut window).engine_poll_delay(), None, "without a game nothing wakes the window by the clock");
        let script = scene.with_file_name("Markers.hor");
        fs::write(&script, "component Start {}\n").expect("written");
        window.frame();
        assert!(app(&mut window).engine_project_news().is_empty(), "it is told when the code is in front");
        app(&mut window).engine_leave();
        app(&mut window).open_file_at(scene.clone(), None, None);
        let mut news = Vec::new();
        while news.is_empty() {
            assert!(std::time::Instant::now() < deadline, "the code hears nothing of the script");
            news = app(&mut window).engine_project_news();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(&news[..], [(path, FileChange::Changed)] if *path == script), "{news:?}");
        let _ = fs::remove_dir_all(&folder);
    }

    /// The mouse and the trackpad over a scene, sent through the window. A right click chooses a thing and opens the
    /// menu of the scene, two fingers move it along, a wheel and a pinch zoom at the pointer.
    #[test]
    fn a_scene_has_its_own_menu_and_follows_two_fingers() {
        use horizon_core::Vec2;
        use horizon_input::{InputEvent, MouseButton, Phase, Pointer, Scroll, ScrollPhase, ScrollUnit};

        let folder = std::env::temp_dir().join(format!("hex-scene-touch-{}", std::process::id()));
        let scene = large_scene(&folder, 0);
        let text = "scene 2d\nentity One { position: (0, 0) }\nentity Two { position: (200, 60) }\n";
        fs::write(&scene, text).expect("written");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        app(&mut window).open_folder(folder.join("project"));
        app(&mut window).open_file_at(scene, None, None);
        window.frame();
        app(&mut window).engine_enter();
        for _ in 0..60 {
            window.frame();
        }
        let widget = app(&mut window).engine_state.widget.expect("the Engine");
        let seen = |window: &mut Window, id: usize| {
            app(window).ui.get::<EngineWorkspaceView>(widget).expect("the Engine").seen(id)
        };
        let click = |window: &mut Window, at: Vec2, button| {
            window.0.push_input(InputEvent::moved(at));
            window.frame();
            for phase in [Phase::Down, Phase::Up] {
                window.0.push_input(InputEvent::Pointer(Pointer::mouse(phase, at, button)));
                window.frame();
            }
        };
        let (_, _, _, area, two) = seen(&mut window, 1);
        assert!(area.contains(two), "{two} in {area:?}");
        for id in [1, 0] {
            let at = seen(&mut window, id).4;
            click(&mut window, at, MouseButton::Right);
            assert_eq!(seen(&mut window, id).0, Some(id));
            let hex = app(&mut window);
            assert!(!hex.shell_tab_menu_open(), "the menu of the code");
            assert_eq!(hex.ui.captured(), Some(widget), "the menu of the scene");
            window.0.push_input(InputEvent::key(horizon_input::Key::Escape, true));
            window.frame();
            assert_eq!(app(&mut window).ui.captured(), None);
        }

        let point = area.center() + Vec2::new(90.0, 40.0);
        window.0.push_input(InputEvent::moved(point));
        window.frame();
        let (_, pan, zoom, ..) = seen(&mut window, 0);
        let fingers = Scroll {
            delta: Vec2::new(-35.0, 22.0),
            unit: ScrollUnit::Pixels,
            phase: ScrollPhase::Touching,
        };
        window.0.push_input(InputEvent::Scroll(fingers));
        window.frame();
        let moved = seen(&mut window, 0);
        assert_eq!((moved.1 - pan, moved.2), (Vec2::new(-35.0, 22.0), zoom));

        let share = |window: &mut Window| {
            let (one, two) = (seen(window, 0).4, seen(window, 1).4);
            (point - one) / (two - one)
        };
        let before = share(&mut window);
        window.0.push_input(InputEvent::Magnify(0.2));
        window.frame();
        let pinched = seen(&mut window, 0).2;
        assert!((pinched / zoom - 1.22).abs() < 0.01, "{zoom} to {pinched}");
        assert!(share(&mut window).distance(before) < 0.01, "the point under the fingers stays");
        window.0.push_input(InputEvent::Scroll(Scroll::lines(Vec2::new(0.0, 1.0))));
        window.frame();
        assert!(seen(&mut window, 0).2 > pinched * 1.1, "a wheel zooms");
        let _ = fs::remove_dir_all(&folder);
    }

    /// The longest of some frames after `change`.
    fn longest(window: &mut Window, frames: usize, change: impl FnOnce(&mut HexApp)) -> Duration {
        let started = Instant::now();
        change(app(window));
        window.frame();
        let mut longest = started.elapsed();
        for _ in 1..frames {
            let started = Instant::now();
            window.frame();
            longest = longest.max(started.elapsed());
            std::thread::sleep(Duration::from_millis(2));
        }
        longest
    }

    #[test]
    #[ignore = "measures, run it alone in a release build"]
    fn how_long_a_large_scene_holds_up_a_frame() {
        let folder = std::env::temp_dir().join(format!("hex-large-scene-{}", std::process::id()));
        let scene = large_scene(&folder, 5000);
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        app(&mut window).open_folder(folder.join("project"));
        for _ in 0..200 {
            window.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
        let opened = longest(&mut window, 300, |app| {
            app.open_file_at(scene.clone(), None, None)
        });
        let moved = longest(&mut window, 60, |app| {
            app.with_editor(|editor| editor.go_to_position(20_000, 0));
            app.mount_active_editor();
        });
        let typed = longest(&mut window, 60, |app| {
            app.with_mounted_editor(|code| code.insert_text(" "));
        });
        let engine = longest(&mut window, 200, HexApp::engine_enter);
        let back = longest(&mut window, 200, HexApp::engine_leave);
        println!(
            "open {opened:.1?}, caret {moved:.1?}, letter {typed:.1?}, to the Engine {engine:.1?}, back {back:.1?}"
        );
        let _ = fs::remove_dir_all(&folder);
    }
}
