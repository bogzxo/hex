//! Hex branded welcome / start page: the question "What do you want to do?" with three goal cards
//! (write code, make a game, open a folder), recent projects, and the getting-started checklist.
//!
//! Direct Rust port of C# `Hex.Dawn/Assets/hex/welcome.hor`,
//! `Hex.Dawn/Shell/DawnScene.Welcome.cs`, `Hex.Dawn/Shell/DawnScene.PlainWelcome.cs`,
//! and `Hex.Dawn/Shell/DawnScene.WelcomeChecklist.cs`.
//!
//! Built entirely with native Horizon UI widgets (`Panel`, `ScrollPanel`, `ImageView`,
//! `Label`, `Button`) using Hex's real embedded app icons, Codicons, fonts, and [`Theme`].
//! [`WelcomeView::new`] is cheap and side-effect-free (no widget creation, no image decode,
//! no disk I/O). Call [`WelcomeView::mount`] to attach under any host container.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::{Origin, Rect};
use horizon_graphics::Font;
use horizon_layout::Style;
use horizon_ui::controls::{Button, Label};
use horizon_ui::display::{ImageFit, ImageView};
use horizon_ui::panels::{Panel, ScrollPanel};
use horizon_ui::{Action, Ui, WidgetId};

use crate::bridge::AppAction;
use crate::settings::{RecentFiles, SHOWN_RECENT};

use super::Theme;
use super::icons::AppIconVariant;

/// The brand mark's side before the first layout (`DawnScene.Welcome.cs`).
const ICON_SIDE: f32 = 56.0;
/// Gap between the checklist column and the right column of Agents and What's New.
const COLUMN_GAP: f32 = 40.0;
/// Maximum page width (`720px` centered Welcome composition).
const WIDEST: f32 = 720.0;
/// Maximum width of the Recent list column (`DawnScene.Welcome.cs:46`).
const RECENT_WIDEST: f32 = 720.0;
/// Threshold below which lower columns stack vertically (`DawnScene.Welcome.cs:46`).
const STACKED: f32 = 620.0;
/// Threshold below which the brand mark and title shrink (`DawnScene.Welcome.cs:76`).
const NARROW: f32 = 420.0;
/// Folder inspection cap for [`has_layouts_near`] (`DawnScene.PlainWelcome.cs:24`).
const LAYOUT_LOOK_FOLDERS: usize = 64;
/// Directories skipped when probing for `.hor` layouts (`DawnScene.PlainWelcome.cs:27`).
const NOT_LAYOUT_FOLDERS: &[&str] = &[
    "bin",
    "obj",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
];
/// `.hor` metadata files that are not UI layouts (`DawnScene.PlainWelcome.cs:31`).
const NOT_LAYOUT_FILES: &[&str] = &["tasks.hor", "extension.hor"];

/// A single actionable step in the welcome page's Getting Started checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WelcomeStep {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub done: bool,
    pub action_label: String,
    pub action: AppAction,
}

impl WelcomeStep {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        detail: impl Into<String>,
        done: bool,
        action_label: impl Into<String>,
        action: AppAction,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
            done,
            action_label: action_label.into(),
            action,
        }
    }
}

/// Interactive row widgets created for each recent file/folder entry.
#[derive(Debug, Clone)]
struct RecentRow {
    button: WidgetId,
    folder_label: WidgetId,
    path: PathBuf,
    is_dir: bool,
}

/// Interactive row widgets created for each Getting Started checklist step.
#[derive(Debug, Clone)]
struct ChecklistRow {
    button: WidgetId,
    /// The visible button that does the step (`Pick Theme`, `Run First Program`, ...).
    go: WidgetId,
    go_label: String,
    detail: WidgetId,
    action: AppAction,
}

/// One button inside a goal card and what it asks the host to do.
#[derive(Debug, Clone)]
struct CardButton {
    id: WidgetId,
    label: &'static str,
    action: AppAction,
}

/// One of the three answers to "What do you want to do?".
#[derive(Debug, Clone)]
struct GoalCard {
    back: WidgetId,
    title: WidgetId,
    blurb: WidgetId,
    blurb_text: &'static str,
    buttons: Vec<CardButton>,
}

// The `welcome.*` command ids below are answered in `app/dawn_extras/onboarding.rs`.

/// Command id of the guided "make a character jump higher" lesson.
const LESSON_COMMAND: &str = "welcome.lesson.jump";
/// Command id of the checklist's "Run First Program" button.
const RUN_FIRST_COMMAND: &str = "welcome.run_first";

/// Internal widget handles owned by a mounted [`WelcomeView`].
#[derive(Debug)]
struct Mounted {
    root: WidgetId,
    scroll: WidgetId,
    icon: WidgetId,
    title_hex: WidgetId,
    title_three: WidgetId,
    release_name: WidgetId,
    release_version: WidgetId,
    subtitle: WidgetId,
    /// Write code, Make a game, Open a folder.
    cards: [GoalCard; 3],
    recent_title: WidgetId,
    recent_rows: Vec<RecentRow>,
    new_file: WidgetId,
    new_project: WidgetId,
    new_layout: WidgetId,
    checklist_title: WidgetId,
    checklist_toggle: WidgetId,
    checklist_count: WidgetId,
    checklist_rows: Vec<ChecklistRow>,
    /// One segment per step, green when done (the C# progress bar under the header).
    progress: Vec<WidgetId>,
    agents_title: WidgetId,
    agents_new: WidgetId,
    news_title: WidgetId,
    news_text: WidgetId,
    news_open: WidgetId,
    footer_commands: WidgetId,
    footer_keys: WidgetId,
    footer_language: WidgetId,
    footer_changes: WidgetId,
}

/// Branded Hex welcome/start view with recent project picker, empty-state commands,
/// Getting Started checklist, and footer links.
#[derive(Debug)]
pub struct WelcomeView {
    mounted: Option<Mounted>,
    visible: bool,
    plain_mode: bool,
    checklist_hidden: bool,
    agents_visible: bool,
    release_name: String,
    release_version: String,
    recent: Vec<PathBuf>,
    /// The steps as the host supplied them, to tell a real change from the same list again.
    host_steps: Vec<WelcomeStep>,
    /// The host's steps with the "run a first program" step, in the order they are shown.
    steps: Vec<WelcomeStep>,
    /// Whether a program was ever run, which ticks that step.
    ran_program: bool,
    last_bounds: Rect,
}

impl Default for WelcomeView {
    fn default() -> Self {
        Self::new()
    }
}

impl WelcomeView {
    /// Construct a lightweight, unmounted welcome view (no widget creation, no I/O).
    #[must_use]
    pub fn new() -> Self {
        Self {
            mounted: None,
            visible: true,
            plain_mode: false,
            checklist_hidden: true,
            agents_visible: true,
            release_name: "Horizon Rust".to_owned(),
            release_version: env!("CARGO_PKG_VERSION").to_owned(),
            recent: Vec::new(),
            host_steps: Vec::new(),
            steps: Vec::new(),
            ran_program: false,
            last_bounds: Rect::ZERO,
        }
    }

    /// Root panel ID when mounted (for host layering/visibility).
    #[must_use]
    pub fn root(&self) -> Option<WidgetId> {
        self.mounted.as_ref().map(|m| m.root)
    }

    /// Whether `id` belongs to this welcome view (including dynamic recent/checklist rows).
    #[must_use]
    pub fn has_widget(&self, id: WidgetId) -> bool {
        let Some(m) = &self.mounted else {
            return false;
        };
        if id == m.root
            || id == m.scroll
            || id == m.icon
            || id == m.title_hex
            || id == m.title_three
            || id == m.release_name
            || id == m.release_version
            || id == m.subtitle
            || id == m.recent_title
            || id == m.new_file
            || id == m.new_project
            || id == m.new_layout
            || id == m.checklist_title
            || id == m.checklist_toggle
            || id == m.checklist_count
            || id == m.agents_title
            || id == m.agents_new
            || id == m.news_title
            || id == m.news_text
            || id == m.news_open
            || id == m.footer_commands
            || id == m.footer_keys
            || id == m.footer_language
            || id == m.footer_changes
        {
            return true;
        }
        m.cards.iter().any(|card| {
            card.back == id
                || card.title == id
                || card.blurb == id
                || card.buttons.iter().any(|b| b.id == id)
        }) || m
            .recent_rows
            .iter()
            .any(|r| r.button == id || r.folder_label == id)
            || m.checklist_rows
                .iter()
                .any(|r| r.button == id || r.go == id || r.detail == id)
            || m.progress.contains(&id)
    }

    /// Whether the view is marked visible.
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        self.visible
    }

    /// Whether the plain code-first welcome ordering is active (C# `DawnScene.PlainWelcome.cs`).
    #[must_use]
    pub const fn is_plain_mode(&self) -> bool {
        self.plain_mode
    }

    /// Toggle plain code-first start ordering (`New File`, `Open File...`, `New Project...`,
    /// `New Layout`) versus designer start ordering (`New Layout`, `New File`, `Open File...`,
    /// `New Project...`).
    pub fn set_plain_mode(&mut self, ui: &mut Ui, plain: bool, theme: &Theme) {
        if self.plain_mode == plain {
            return;
        }
        self.plain_mode = plain;
        self.apply_theme(ui, theme);
        if self.last_bounds.width > 0.0 {
            self.layout(ui, self.last_bounds, theme);
        }
    }

    /// Update the release name and version shown beneath the Hex wordmark.
    pub fn set_release_info(
        &mut self,
        ui: &mut Ui,
        name: impl Into<String>,
        version: impl Into<String>,
    ) {
        self.release_name = name.into();
        self.release_version = version.into();
        if let Some(m) = &self.mounted {
            if let Some(lbl) = ui.get_mut::<Label>(m.release_name) {
                lbl.set_text(&self.release_name);
            }
            ui.set_visible(m.release_name, !self.release_name.is_empty());
            if let Some(lbl) = ui.get_mut::<Label>(m.release_version) {
                lbl.set_text(&self.release_version);
            }
            ui.set_visible(m.release_version, !self.release_version.is_empty());
            if let Some(lbl) = ui.get_mut::<Label>(m.news_title) {
                lbl.set_text(news_heading(&self.release_version, &self.release_name));
            }
        }
    }

    /// Whether the Getting Started checklist is folded to its header line.
    #[must_use]
    pub const fn is_checklist_hidden(&self) -> bool {
        self.checklist_hidden
    }

    pub fn set_checklist_hidden(&mut self, ui: &mut Ui, hidden: bool, theme: &Theme) {
        self.checklist_hidden = hidden;
        self.sync_checklist_toggle(ui);
        if self.last_bounds.width > 0.0 {
            self.layout(ui, self.last_bounds, theme);
        }
    }

    /// Mount the welcome widget tree under `parent` (or as a root when `parent` is `None`).
    pub fn mount(&mut self, ui: &mut Ui, parent: Option<WidgetId>, theme: &Theme) -> WidgetId {
        if let Some(existing) = self.root() {
            return existing;
        }
        let c = theme.colors();
        let mut panel = Panel::new();
        panel.color = (!self.plain_mode).then_some(c.panel_bg.with_alpha(1.0));
        let root = match parent {
            Some(p) => ui.add_child(p, panel),
            None => ui.add(panel),
        };
        let scroll = ui.add_child(root, ScrollPanel::new());

        // The orange mark of C# `HexIdentity.ICON` whatever the build, sized from the first frame so
        // an image that is not laid out yet can never fill the page.
        let mut img = ImageView::new(AppIconVariant::Stable.decode().ok());
        img.fit = ImageFit::Contain;
        img.align = Origin::Center;
        let icon = ui.add_child(scroll, img);
        place(ui, icon, 0.0, 0.0, ICON_SIDE, ICON_SIDE);

        let mut lbl_hex = Label::new("Hex");
        lbl_hex.align = Origin::Left;
        lbl_hex.color = Some(c.text);
        let title_hex = ui.add_child(scroll, lbl_hex);

        let mut lbl_three = Label::new("3");
        lbl_three.align = Origin::Left;
        lbl_three.color = Some(c.accent);
        let title_three = ui.add_child(scroll, lbl_three);

        let mut rel_name = Label::new(&self.release_name);
        rel_name.align = Origin::Left;
        rel_name.color = Some(c.text);
        let release_name = ui.add_child(scroll, rel_name);
        ui.set_visible(release_name, !self.release_name.is_empty());

        let mut rel_ver = Label::new(&self.release_version);
        rel_ver.align = Origin::Left;
        rel_ver.color = Some(c.dim_text);
        let release_version = ui.add_child(scroll, rel_ver);
        ui.set_visible(release_version, !self.release_version.is_empty());

        let mut sub = Label::new(QUESTION);
        sub.align = Origin::Left;
        sub.wrap = true;
        sub.color = Some(c.text);
        let subtitle = ui.add_child(scroll, sub);

        let cards = [
            add_card(
                ui,
                scroll,
                "Write code",
                "A ready scratch file with a few lines in it. No folder or project needed.",
                &[
                    ("Python", "welcome.write.py"),
                    ("C", "welcome.write.c"),
                    ("C#", "welcome.write.cs"),
                    ("HIDL", "welcome.write.hor"),
                ]
                .map(|(label, command)| (label, AppAction::RunCommand(command.to_owned()))),
            ),
            add_card(
                ui,
                scroll,
                "Make a game",
                "Change one number and watch the character jump higher, in about a minute.",
                &[
                    (
                        "Jump higher in 60s",
                        AppAction::RunCommand(LESSON_COMMAND.to_owned()),
                    ),
                    (
                        "Play a sample",
                        AppAction::RunCommand("sample.open_super_solstice".to_owned()),
                    ),
                ],
            ),
            add_card(
                ui,
                scroll,
                "Open a folder",
                "Hex finds its languages, git and tasks from there.",
                &[
                    ("Open Folder...", AppAction::OpenFolderDialog),
                    ("Open File...", AppAction::OpenFileDialog),
                    ("Clone...", AppAction::RunCommand("git.clone".to_owned())),
                ],
            ),
        ];

        let mut rec_title = Label::new("Recent");
        rec_title.align = Origin::Left;
        rec_title.color = Some(c.text);
        let recent_title = ui.add_child(scroll, rec_title);

        let new_file = add_action_button(
            ui,
            scroll,
            "file_add",
            "New File",
            true,
            false,
            Origin::Left,
        );
        let new_project = add_action_button(
            ui,
            scroll,
            "new_folder",
            "New Project...",
            true,
            false,
            Origin::Left,
        );
        let new_layout = add_action_button(
            ui,
            scroll,
            "new_file",
            "New Layout",
            true,
            false,
            Origin::Left,
        );

        let mut chk_title = Label::new("Getting started");
        chk_title.align = Origin::Left;
        chk_title.color = Some(c.text);
        let checklist_title = ui.add_child(scroll, chk_title);

        let checklist_toggle = add_action_button(
            ui,
            scroll,
            "",
            if self.checklist_hidden {
                "Show"
            } else {
                "Hide"
            },
            true,
            false,
            Origin::Center,
        );

        let mut count_lbl = Label::new("");
        count_lbl.align = Origin::Left;
        count_lbl.color = Some(c.dim_text);
        let checklist_count = ui.add_child(scroll, count_lbl);

        let mut agents_lbl = Label::new("Agents");
        agents_lbl.align = Origin::Left;
        agents_lbl.color = Some(c.text);
        let agents_title = ui.add_child(scroll, agents_lbl);
        let agents_new =
            add_action_button(ui, scroll, "add", "New Agent", true, false, Origin::Left);

        let mut news_lbl = Label::new(news_heading(&self.release_version, &self.release_name));
        news_lbl.align = Origin::Left;
        news_lbl.color = Some(c.text);
        let news_title = ui.add_child(scroll, news_lbl);
        let mut news_body = Label::new(NEWS_TEXT);
        news_body.align = Origin::Left;
        news_body.wrap = true;
        news_body.color = Some(c.dim_text);
        let news_text = ui.add_child(scroll, news_body);
        let news_open = add_action_button(
            ui,
            scroll,
            "color-mode",
            "Open Appearance",
            true,
            false,
            Origin::Left,
        );

        let footer_commands = add_action_button(
            ui,
            scroll,
            "symbol_misc",
            &crate::settings::keys_shown("Command Palette (Ctrl+Shift+P)"),
            true,
            false,
            Origin::Left,
        );
        let footer_keys = add_action_button(
            ui,
            scroll,
            "keyboard",
            "Keyboard Shortcuts",
            true,
            false,
            Origin::Left,
        );
        let footer_language = add_action_button(
            ui,
            scroll,
            "book",
            "HIDL Reference",
            true,
            false,
            Origin::Left,
        );
        let footer_changes = add_action_button(
            ui,
            scroll,
            "history",
            "Release Notes",
            true,
            false,
            Origin::Left,
        );

        self.mounted = Some(Mounted {
            root,
            scroll,
            icon,
            title_hex,
            title_three,
            release_name,
            release_version,
            subtitle,
            cards,
            recent_title,
            recent_rows: Vec::new(),
            new_file,
            new_project,
            new_layout,
            checklist_title,
            checklist_toggle,
            checklist_count,
            checklist_rows: Vec::new(),
            progress: Vec::new(),
            agents_title,
            agents_new,
            news_title,
            news_text,
            news_open,
            footer_commands,
            footer_keys,
            footer_language,
            footer_changes,
        });

        self.rebuild_recent_rows(ui);
        self.rebuild_checklist_rows(ui);
        self.apply_theme(ui, theme);
        ui.set_visible(root, self.visible);
        root
    }

    /// Remove all welcome widgets from `ui` and release handles.
    pub fn unmount(&mut self, ui: &mut Ui) {
        if let Some(m) = self.mounted.take() {
            ui.remove(m.root);
        }
        self.last_bounds = Rect::ZERO;
    }

    /// Show or hide the entire welcome view.
    pub fn set_visible(&mut self, ui: &mut Ui, visible: bool) {
        self.visible = visible;
        if let Some(m) = &self.mounted {
            ui.set_visible(m.root, visible);
        }
    }

    /// Populate the recent files/projects list from [`crate::settings::RecentFiles`].
    pub fn set_recent_files(&mut self, ui: &mut Ui, recent: &RecentFiles, theme: &Theme) {
        self.set_recent_paths(ui, recent.entries(), theme);
    }

    /// Show or hide the right-column Agents card (hidden when `ModuleId::Agentic` is disabled).
    pub fn set_agents_visible(&mut self, ui: &mut Ui, visible: bool, theme: &Theme) {
        if self.agents_visible == visible {
            return;
        }
        self.agents_visible = visible;
        if let Some(m) = &self.mounted {
            ui.set_visible(m.agents_title, visible);
            ui.set_visible(m.agents_new, visible);
        }
        if self.last_bounds.width > 0.0 {
            self.layout(ui, self.last_bounds, theme);
        }
    }

    /// Populate the recent files/projects list from raw paths (at most [`SHOWN_RECENT`]).
    pub fn set_recent_paths(&mut self, ui: &mut Ui, paths: &[PathBuf], theme: &Theme) {
        let next: Vec<PathBuf> = paths.iter().take(SHOWN_RECENT).cloned().collect();
        if self.recent == next {
            return;
        }
        self.recent = next;
        self.rebuild_recent_rows(ui);
        self.apply_theme(ui, theme);
        if self.last_bounds.width > 0.0 {
            self.layout(ui, self.last_bounds, theme);
        }
    }

    /// Populate the Getting Started checklist with real host-supplied steps. The step to run a
    /// first program is added here and ticked by [`Self::set_ran_program`].
    pub fn set_checklist(&mut self, ui: &mut Ui, steps: Vec<WelcomeStep>, theme: &Theme) {
        if self.host_steps == steps {
            return;
        }
        self.host_steps = steps;
        self.refresh_checklist(ui, theme);
    }

    /// Ticks (or clears) the "Run your first program" step.
    pub fn set_ran_program(&mut self, ui: &mut Ui, ran: bool, theme: &Theme) {
        if self.ran_program == ran {
            return;
        }
        self.ran_program = ran;
        if !self.host_steps.is_empty() {
            self.refresh_checklist(ui, theme);
        }
    }

    fn refresh_checklist(&mut self, ui: &mut Ui, theme: &Theme) {
        let was_all_done = !self.steps.is_empty() && self.steps.iter().all(|s| s.done);
        self.steps = goal_steps(&self.host_steps, self.ran_program);
        // Fold once when the last step completes (C# `DawnScene.WelcomeChecklist.cs:97`).
        if !was_all_done && !self.steps.is_empty() && self.steps.iter().all(|s| s.done) {
            self.checklist_hidden = true;
        }
        self.rebuild_checklist_rows(ui);
        self.apply_theme(ui, theme);
        if self.last_bounds.width > 0.0 {
            self.layout(ui, self.last_bounds, theme);
        }
    }

    /// Re-apply active Hex [`Theme`] colors, typography, and icon tint to all mounted widgets.
    pub fn apply_theme(&mut self, ui: &mut Ui, theme: &Theme) {
        let Some(m) = &self.mounted else {
            return;
        };
        let c = theme.colors();
        let ty = theme.typography();
        let ui_font = ui.font.clone();
        let has_history = !self.recent.is_empty();

        if let Some(panel) = ui.get_mut::<Panel>(m.root) {
            panel.color = (!self.plain_mode).then_some(c.panel_bg.with_alpha(1.0));
        }

        set_label_style(
            ui,
            m.title_hex,
            c.text,
            ty.ui_px(&ui_font, horizon_ui::theme::TextRole::Title),
        );
        set_label_style(
            ui,
            m.title_three,
            c.accent,
            ty.ui_px(&ui_font, horizon_ui::theme::TextRole::Title),
        );
        set_label_style(ui, m.release_name, c.text, ty.caption_px(&ui_font));
        set_label_style(ui, m.release_version, c.dim_text, ty.caption_px(&ui_font));
        set_label_style(
            ui,
            m.subtitle,
            c.text,
            ty.ui_px(&ui_font, horizon_ui::theme::TextRole::Heading),
        );
        for card in &m.cards {
            if let Some(panel) = ui.get_mut::<Panel>(card.back) {
                panel.color = Some(c.control_bg);
                panel.outline = Some(c.subtle_border);
                panel.radius = 10.0;
            }
            set_label_style(ui, card.title, c.text, ty.heading_px(&ui_font));
            set_label_style(ui, card.blurb, c.dim_text, ty.caption_px(&ui_font));
        }
        set_label_style(ui, m.recent_title, c.text, ty.heading_px(&ui_font));
        set_label_style(ui, m.checklist_title, c.text, ty.heading_px(&ui_font));
        set_label_style(ui, m.checklist_count, c.dim_text, ty.caption_px(&ui_font));
        set_label_style(ui, m.agents_title, c.text, ty.heading_px(&ui_font));
        set_label_style(ui, m.news_title, c.text, ty.heading_px(&ui_font));
        set_label_style(ui, m.news_text, c.dim_text, ty.caption_px(&ui_font));
        for (segment, step) in m.progress.iter().zip(self.steps.iter()) {
            if let Some(panel) = ui.get_mut::<Panel>(*segment) {
                panel.color = Some(if step.done {
                    c.success
                } else {
                    c.dim_text.with_alpha(0.25)
                });
            }
        }

        // One accented button per card; Open Folder only on first launch with no recent history
        // (C# line 508).
        if let Some(button) = m.cards[2].buttons.first()
            && let Some(btn) = ui.get_mut::<Button>(button.id)
        {
            btn.primary = !has_history;
        }
        ui.set_visible(m.recent_title, has_history);

        for row in &m.recent_rows {
            if let Some(lbl) = ui.get_mut::<Label>(row.folder_label) {
                lbl.color = Some(c.dim_text);
                lbl.size = ty.caption_px(&ui_font);
            }
        }
        for (row, step) in m.checklist_rows.iter().zip(self.steps.iter()) {
            if let Some(btn) = ui.get_mut::<Button>(row.button) {
                btn.set_icon_color(Some(if step.done { c.success } else { c.dim_text }));
            }
            if let Some(btn) = ui.get_mut::<Button>(row.go) {
                btn.primary = false;
            }
            if let Some(lbl) = ui.get_mut::<Label>(row.detail) {
                lbl.color = Some(c.dim_text);
                lbl.size = ty.caption_px(&ui_font);
            }
        }
        self.sync_checklist_toggle(ui);
    }

    /// Perform responsive C# `WelcomeSizing.Fit` layout inside `bounds`.
    pub fn layout(&mut self, ui: &mut Ui, bounds: Rect, theme: &Theme) {
        self.last_bounds = bounds;
        let Some(m) = &self.mounted else {
            return;
        };
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }

        // The page sits where the host put it: at `bounds`, or where its style already is when the
        // host hands over a rectangle of its own size at the origin.
        let (root_x, root_y) = if bounds.x != 0.0 || bounds.y != 0.0 {
            (bounds.x, bounds.y)
        } else {
            ui.style_mut(m.root)
                .map_or((0.0, 0.0), |style| (style.position.x, style.position.y))
        };
        place(ui, m.root, root_x, root_y, bounds.width, bounds.height);
        place(ui, m.scroll, 0.0, 0.0, bounds.width, bounds.height);

        let font = ui.font.clone();
        let ty = theme.typography();
        let margin = (bounds.width * 0.05).clamp(16.0, 56.0).round();
        let content_w = (bounds.width - margin * 2.0 - 12.0).clamp(160.0, WIDEST);
        let left_x = ((bounds.width - content_w) * 0.5).max(margin).round();
        let stacked = content_w < STACKED;
        let narrow = content_w < NARROW;

        let mut y = (bounds.height * 0.07).clamp(20.0, 88.0).round();

        // Brand row: icon + Hex3 + release line
        let icon_side = if narrow { 40.0 } else { ICON_SIDE };
        place(ui, m.icon, left_x, y, icon_side, icon_side);
        let title_px = horizon_ui::theme::authored_height_to_em(
            ty.ui_font_size * if narrow { 0.34 } else { 0.44 },
            &font,
        );
        let text_x = left_x + icon_side + 16.0;
        let hex_w = font.measure("Hex", title_px).x.ceil();
        let three_w = font.measure("3", title_px).x.ceil();
        let title_h = font.line_height(title_px).ceil();
        if let Some(l) = ui.get_mut::<Label>(m.title_hex) {
            l.size = title_px;
        }
        if let Some(l) = ui.get_mut::<Label>(m.title_three) {
            l.size = title_px;
        }
        place(ui, m.title_hex, text_x, y, hex_w + 2.0, title_h);
        place(ui, m.title_three, text_x + hex_w, y, three_w + 4.0, title_h);

        let rel_px = ty.caption_px(&font);
        let rel_h = font.line_height(rel_px).ceil();
        let rel_y = y + title_h + 2.0;
        let mut rx = text_x;
        if !self.release_name.is_empty() {
            let w = font.measure(&self.release_name, rel_px).x.ceil() + 4.0;
            place(ui, m.release_name, rx, rel_y, w, rel_h);
            rx += w + 8.0;
        }
        if !self.release_version.is_empty() {
            let w = font.measure(&self.release_version, rel_px).x.ceil() + 4.0;
            place(ui, m.release_version, rx, rel_y, w, rel_h);
        }
        y += icon_side.max(title_h + 2.0 + rel_h) + 20.0;

        // The one question the page asks.
        let sub_w = content_w;
        let sub_px = ty.ui_px(&font, horizon_ui::theme::TextRole::Heading);
        let sub_lines = font.wrap(QUESTION, sub_px, sub_w).len().max(1);
        let sub_h = (sub_lines as f32 * font.line_height(sub_px)).ceil();
        place(ui, m.subtitle, left_x, y, sub_w, sub_h);
        y += sub_h + 14.0;
        y = layout_cards(ui, &m.cards, &font, theme, left_x, y, content_w, stacked) + 26.0;

        // Recent projects/files (leads page when non-empty)
        let recent_rows = m.recent_rows.clone();
        let recent_w = content_w.min(RECENT_WIDEST);
        if !recent_rows.is_empty() {
            let h_px = ty.heading_px(&font);
            let h_h = font.line_height(h_px).ceil();
            place(ui, m.recent_title, left_x, y, recent_w, h_h);
            y += h_h + 6.0;
            let body_px = ty.body_px(&font);
            let cap_px = ty.caption_px(&font);
            for row in &recent_rows {
                let row_h = 44.0;
                let file_name = row
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| row.path.display().to_string());
                let folder = shortened_parent(&row.path);
                let pad_x = button_text_offset(&font, body_px);
                let name_w = font.measure(&file_name, body_px).x;
                let gap = 10.0;
                let max_name_chars = if name_w + pad_x + 12.0 > recent_w {
                    ((file_name.chars().count() as f32) * (recent_w - pad_x - 12.0).max(40.0)
                        / name_w.max(1.0))
                    .floor()
                    .max(6.0) as usize
                } else {
                    file_name.chars().count()
                };
                let shown_name = middle_truncate(&file_name, max_name_chars);
                let shown_name_w = font.measure(&shown_name, body_px).x;
                if let Some(btn) = ui.get_mut::<Button>(row.button) {
                    btn.label = shown_name;
                }
                place(ui, row.button, left_x, y, recent_w, row_h);

                let folder_room = recent_w - pad_x - shown_name_w - gap - 8.0;
                let show_folder = !folder.is_empty() && folder_room >= 90.0;
                ui.set_visible(row.folder_label, show_folder);
                if show_folder {
                    let max_chars = ((folder.chars().count() as f32) * folder_room
                        / font.measure(&folder, cap_px).x.max(1.0))
                    .floor()
                    .max(6.0) as usize;
                    let shown_folder = middle_truncate(&folder, max_chars);
                    let fh = font.line_height(cap_px).ceil();
                    if let Some(lbl) = ui.get_mut::<Label>(row.folder_label) {
                        lbl.set_text(shown_folder);
                    }
                    place(
                        ui,
                        row.folder_label,
                        left_x + pad_x + shown_name_w + gap,
                        y + (row_h - fh) * 0.5,
                        folder_room,
                        fh,
                    );
                }
                y += row_h + 2.0;
            }
            y += 22.0;
        }

        // Quieter secondary row (ordering depends on plain_mode, matching C# DawnScene.Welcome.cs:291)
        let body_px = ty.body_px(&font);
        let secondary: [(WidgetId, &str); 3] = if self.plain_mode {
            [
                (m.new_file, "New File"),
                (m.new_project, "New Project..."),
                (m.new_layout, "New Layout"),
            ]
        } else {
            [
                (m.new_layout, "New Layout"),
                (m.new_file, "New File"),
                (m.new_project, "New Project..."),
            ]
        };
        let icon_extra = icon_button_extra(&font, body_px, 12.0);
        y = layout_button_row(
            ui, &font, &secondary, left_x, y, content_w, 32.0, 6.0, body_px, icon_extra,
        );
        y += 28.0;

        // Getting Started checklist on the left, Agents and What's New in a column beside it
        // (C# `DawnScene.Welcome.cs`); stacked under it when the page is narrow.
        let checklist_rows = m.checklist_rows.clone();
        let progress = m.progress.clone();
        let has_steps = !checklist_rows.is_empty();
        ui.set_visible(m.checklist_title, has_steps);
        ui.set_visible(m.checklist_count, has_steps);
        ui.set_visible(m.checklist_toggle, has_steps);
        let col_room = (content_w - COLUMN_GAP).max(160.0);
        let col_w = if stacked || !has_steps {
            content_w
        } else {
            (col_room * 0.56).floor()
        };
        let block_top = y;
        let h_px = ty.heading_px(&font);
        let h_h = font.line_height(h_px).ceil();
        let cap_px = ty.caption_px(&font);
        let cap_h = font.line_height(cap_px).ceil();
        let mut left_y = y;
        if has_steps {
            let toggle_label = if self.checklist_hidden {
                "Show"
            } else {
                "Hide"
            };
            let toggle_w = plain_button_width(&font, toggle_label, body_px, 12.0);
            let title_w = font.measure("Getting started", h_px).x.ceil() + 8.0;
            place(ui, m.checklist_title, left_x, left_y, title_w, h_h);
            let count_text = format!(
                "{} of {} done",
                self.steps.iter().filter(|s| s.done).count(),
                self.steps.len()
            );
            let count_w = font.measure(&count_text, cap_px).x.ceil() + 8.0;
            place(
                ui,
                m.checklist_count,
                left_x + title_w + 8.0,
                left_y + (h_h - cap_h) * 0.5,
                count_w,
                cap_h,
            );
            place(
                ui,
                m.checklist_toggle,
                left_x + col_w - toggle_w,
                left_y - 3.0,
                toggle_w,
                h_h + 6.0,
            );
            left_y += h_h + 8.0;

            // One segment per step, green once done.
            let gap = 4.0;
            let count = progress.len().max(1) as f32;
            let seg_w = ((col_w - gap * (count - 1.0)) / count).floor().max(4.0);
            for (i, segment) in progress.iter().enumerate() {
                place(
                    ui,
                    *segment,
                    left_x + i as f32 * (seg_w + gap),
                    left_y,
                    seg_w,
                    3.0,
                );
            }
            left_y += 3.0 + 10.0;

            for row in &checklist_rows {
                ui.set_visible(row.button, !self.checklist_hidden);
                ui.set_visible(row.go, !self.checklist_hidden);
                ui.set_visible(row.detail, !self.checklist_hidden);
                if !self.checklist_hidden {
                    let go_w = plain_button_width(&font, &row.go_label, body_px, 16.0)
                        .min((col_w * 0.5).floor());
                    place(
                        ui,
                        row.button,
                        left_x,
                        left_y,
                        (col_w - go_w - 8.0).max(40.0),
                        30.0,
                    );
                    place(ui, row.go, left_x + col_w - go_w, left_y + 2.0, go_w, 26.0);
                    left_y += 30.0;
                    place(
                        ui,
                        row.detail,
                        left_x + 28.0,
                        left_y,
                        (col_w - 28.0).max(40.0),
                        cap_h,
                    );
                    left_y += cap_h + 6.0;
                }
            }
            left_y += 20.0;
        }

        // The right column: Agents, then what is new in this release.
        let (side_x, side_w, mut side_y) = if stacked || !has_steps {
            (left_x, content_w.min(RECENT_WIDEST), left_y)
        } else {
            (
                left_x + col_w + COLUMN_GAP,
                (col_room - col_w).max(160.0),
                block_top,
            )
        };
        ui.set_visible(m.agents_title, self.agents_visible);
        ui.set_visible(m.agents_new, self.agents_visible);
        if self.agents_visible {
            place(ui, m.agents_title, side_x, side_y, side_w, h_h);
            side_y += h_h + 6.0;
            place(
                ui,
                m.agents_new,
                side_x,
                side_y,
                icon_button_width(&font, "New Agent", body_px, 12.0).min(side_w),
                30.0,
            );
            side_y += 30.0 + 18.0;
        }
        place(ui, m.news_title, side_x, side_y, side_w, h_h);
        side_y += h_h + 6.0;
        let news_lines = font.wrap(NEWS_TEXT, cap_px, side_w).len().max(1);
        let news_h = (news_lines as f32 * font.line_height(cap_px)).ceil();
        place(ui, m.news_text, side_x, side_y, side_w, news_h);
        side_y += news_h + 8.0;
        place(
            ui,
            m.news_open,
            side_x,
            side_y,
            icon_button_width(&font, "Open Appearance", body_px, 12.0).min(side_w),
            30.0,
        );
        side_y += 30.0 + 20.0;
        // With the checklist collapsed the left column is short while the right one (Agents, what is
        // new) is tall: the help row sits under the left column, not under the tallest of the two.
        let beside = !stacked && has_steps;
        y = if beside { left_y - 12.0 } else { side_y };

        // Footer help row
        let commands = crate::settings::keys_shown("Command Palette (Ctrl+Shift+P)");
        let footer: [(WidgetId, &str); 4] = [
            (m.footer_commands, &commands),
            (m.footer_keys, "Keyboard Shortcuts"),
            (m.footer_language, "HIDL Reference"),
            (m.footer_changes, "Release Notes"),
        ];
        let footer_end = layout_button_row(
            ui,
            &font,
            &footer,
            left_x,
            y,
            if beside { col_w } else { content_w },
            30.0,
            8.0,
            body_px,
            icon_extra,
        );
        y = if beside {
            footer_end.max(side_y)
        } else {
            footer_end
        };
        y += 32.0;

        if let Some(scroll) = ui.get_mut::<ScrollPanel>(m.scroll) {
            scroll.set_content_height(y);
        }
    }

    /// Translate a Horizon widget action into a Hex [`AppAction`], handling internal
    /// checklist fold/unfold toggles automatically.
    pub fn handle_action(
        &mut self,
        ui: &mut Ui,
        widget: WidgetId,
        action: &Action,
        theme: &Theme,
    ) -> Option<AppAction> {
        if !matches!(action, Action::Pressed) {
            return None;
        }
        let m = self.mounted.as_ref()?;
        if let Some(button) = m
            .cards
            .iter()
            .flat_map(|card| card.buttons.iter())
            .find(|b| b.id == widget)
        {
            return Some(button.action.clone());
        }
        if widget == m.new_file {
            return Some(AppAction::NewFile);
        }
        if widget == m.new_project {
            return Some(AppAction::RunCommand("project.new".to_owned()));
        }
        if widget == m.new_layout {
            return Some(AppAction::RunCommand("layout.new".to_owned()));
        }
        if widget == m.agents_new {
            return Some(AppAction::RunCommand("agents.new".to_owned()));
        }
        if widget == m.news_open {
            return Some(AppAction::RunCommand("settings.appearance".to_owned()));
        }
        if widget == m.footer_commands {
            return Some(AppAction::ToggleCommandPalette);
        }
        if widget == m.footer_keys {
            return Some(AppAction::RunCommand("settings.keybindings".to_owned()));
        }
        if widget == m.footer_language {
            return Some(AppAction::RunCommand("help.hidl".to_owned()));
        }
        if widget == m.footer_changes {
            return Some(AppAction::RunCommand("help.release_notes".to_owned()));
        }
        if widget == m.checklist_toggle {
            let next = !self.checklist_hidden;
            self.set_checklist_hidden(ui, next, theme);
            return None;
        }
        if let Some(row) = m.recent_rows.iter().find(|r| r.button == widget) {
            return Some(if row.is_dir {
                AppAction::OpenFolder(row.path.clone())
            } else {
                AppAction::OpenFile(row.path.clone())
            });
        }
        if let Some(row) = m
            .checklist_rows
            .iter()
            .find(|r| r.button == widget || r.go == widget)
        {
            return Some(row.action.clone());
        }
        None
    }

    // ---- Internal builders ----------------------------------------------------------------------

    fn rebuild_recent_rows(&mut self, ui: &mut Ui) {
        let Some(m) = &mut self.mounted else {
            return;
        };
        for old in m.recent_rows.drain(..) {
            ui.remove(old.button);
            ui.remove(old.folder_label);
        }
        for path in &self.recent {
            let is_dir = path.is_dir();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let icon = file_icon_for_path(path);
            let button = add_action_button(ui, m.scroll, icon, &name, true, false, Origin::Left);
            let tooltip = path.display().to_string();
            ui.set_tooltip(button, Some(&tooltip));
            let mut folder_lbl = Label::new("");
            folder_lbl.align = Origin::Left;
            let folder_label = ui.add_child(m.scroll, folder_lbl);
            m.recent_rows.push(RecentRow {
                button,
                folder_label,
                path: path.clone(),
                is_dir,
            });
        }
    }

    fn rebuild_checklist_rows(&mut self, ui: &mut Ui) {
        let Some(m) = &mut self.mounted else {
            return;
        };
        for old in m.checklist_rows.drain(..) {
            ui.remove(old.button);
            ui.remove(old.go);
            ui.remove(old.detail);
        }
        for old in m.progress.drain(..) {
            ui.remove(old);
        }
        for step in &self.steps {
            let icon = if step.done { "check" } else { "circle_outline" };
            let button =
                add_action_button(ui, m.scroll, icon, &step.label, true, false, Origin::Left);
            let go = add_action_button(
                ui,
                m.scroll,
                "",
                &step.action_label,
                false,
                false,
                Origin::Center,
            );
            let mut detail_lbl = Label::new(&step.detail);
            detail_lbl.align = Origin::Left;
            let detail = ui.add_child(m.scroll, detail_lbl);
            m.checklist_rows.push(ChecklistRow {
                button,
                go,
                go_label: step.action_label.clone(),
                detail,
                action: step.action.clone(),
            });
            m.progress.push(ui.add_child(m.scroll, Panel::new()));
        }
    }

    fn sync_checklist_toggle(&self, ui: &mut Ui) {
        let Some(m) = &self.mounted else {
            return;
        };
        let done = self.steps.iter().filter(|s| s.done).count();
        let count = self.steps.len();
        if let Some(lbl) = ui.get_mut::<Label>(m.checklist_title) {
            lbl.set_text("Getting started");
        }
        if let Some(lbl) = ui.get_mut::<Label>(m.checklist_count) {
            lbl.set_text(if count == 0 {
                String::new()
            } else if done == count {
                "All done".to_owned()
            } else {
                format!("{done} of {count} done")
            });
        }
        if let Some(btn) = ui.get_mut::<Button>(m.checklist_toggle) {
            btn.label = if self.checklist_hidden {
                "Show".to_owned()
            } else {
                "Hide".to_owned()
            };
        }
    }
}

// ---- Pure helpers (shared with host / testable without GPU) -----------------------------------

/// Whether any folder has a `.hor` UI layout at its root or one directory level down
/// (direct port of C# `DawnScene.PlainWelcome.HasLayoutsNear`).
#[must_use]
pub fn has_layouts_near(folders: &[PathBuf]) -> bool {
    for folder in folders {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && is_layout_file(&path) {
                return true;
            }
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && !name.starts_with('.')
                    && !NOT_LAYOUT_FOLDERS
                        .iter()
                        .any(|skip| skip.eq_ignore_ascii_case(name))
                {
                    subdirs.push(path);
                }
            }
        }
        for sub in subdirs.into_iter().take(LAYOUT_LOOK_FOLDERS) {
            let Ok(children) = std::fs::read_dir(sub) else {
                continue;
            };
            for child in children.flatten() {
                let p = child.path();
                if p.is_file() && is_layout_file(&p) {
                    return true;
                }
            }
        }
    }
    false
}

/// Codicon name for a recent path entry (directories vs common code/asset extensions).
#[must_use]
pub fn file_icon_for_path(path: &Path) -> &'static str {
    if path.is_dir() {
        return "folder";
    }
    if let Some(icon) = crate::workspace::hor_kind_icon(path) {
        return icon;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some(
            "rs" | "cs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "h" | "hpp"
            | "hor",
        ) => "file_code",
        Some("md" | "txt") => "book",
        Some("toml" | "json" | "yaml" | "yml") => "settings_gear",
        _ => "file",
    }
}

/// Truncate long names/paths from the middle with `…` (matching C# `HexText.MiddleOf`).
#[must_use]
pub fn middle_truncate(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 4 {
        return text.to_owned();
    }
    let keep = max_chars - 1;
    let head = keep.div_ceil(2);
    let tail = keep / 2;
    let mut out = String::with_capacity(text.len());
    out.extend(&chars[..head]);
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

fn is_layout_file(path: &Path) -> bool {
    let is_hor = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("hor"));
    if !is_hor {
        return false;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    !NOT_LAYOUT_FILES
        .iter()
        .any(|skip| skip.eq_ignore_ascii_case(name))
}

/// What the release's card says (C# `DawnScene.Welcome.cs` What's New).
const NEWS_TEXT: &str = "Choose theme, mode and material independently in Appearance. Save presets, \
undo a preset change, and see when system settings override a choice.";

/// `New in 4.0.9 Adderall`.
fn news_heading(version: &str, name: &str) -> String {
    match (version.is_empty(), name.is_empty()) {
        (true, true) => "New in this release".to_owned(),
        (false, true) => format!("New in {version}"),
        (true, false) => format!("New in {name}"),
        (false, false) => format!("New in {version} {name}"),
    }
}

/// The one question the first screen asks.
const QUESTION: &str = "What do you want to do?";

/// The checklist in the order it is shown: a look, a first program, a language, then the rest.
/// Each keeps the host's action and done state; the first three get a plain button name.
fn goal_steps(host: &[WelcomeStep], ran_program: bool) -> Vec<WelcomeStep> {
    if host.is_empty() {
        return Vec::new();
    }
    let find = |id: &str| host.iter().find(|s| s.id == id);
    let mut out = Vec::with_capacity(host.len() + 1);
    if let Some(look) = find("look") {
        let mut step = look.clone();
        step.action_label = "Pick Theme".to_owned();
        out.push(step);
    }
    out.push(WelcomeStep::new(
        "run",
        "Run your first program",
        "A three line program, run with the green button",
        ran_program,
        "Run First Program",
        AppAction::RunCommand(RUN_FIRST_COMMAND.to_owned()),
    ));
    if let Some(servers) = find("servers") {
        let mut step = servers.clone();
        step.label = "Set up a language".to_owned();
        step.action_label = "Set Up a Language".to_owned();
        out.push(step);
    }
    out.extend(
        host.iter()
            .filter(|s| s.id != "look" && s.id != "servers")
            .cloned(),
    );
    out
}

fn add_card(
    ui: &mut Ui,
    parent: WidgetId,
    title: &'static str,
    blurb: &'static str,
    buttons: &[(&'static str, AppAction)],
) -> GoalCard {
    // The background goes in first so everything else paints on top of it.
    let back = ui.add_child(parent, Panel::new());
    let mut title_label = Label::new(title);
    title_label.align = Origin::Left;
    let title = ui.add_child(parent, title_label);
    let mut blurb_label = Label::new(blurb);
    blurb_label.align = Origin::Left;
    blurb_label.wrap = true;
    let blurb_id = ui.add_child(parent, blurb_label);
    let buttons = buttons
        .iter()
        .enumerate()
        .map(|(index, (label, action))| CardButton {
            id: add_action_button(ui, parent, "", label, false, index == 0, Origin::Center),
            label: *label,
            action: action.clone(),
        })
        .collect();
    GoalCard {
        back,
        title,
        blurb: blurb_id,
        blurb_text: blurb,
        buttons,
    }
}

/// Places the three cards side by side (or stacked on a narrow page) at one height. Returns the
/// bottom edge.
#[allow(clippy::too_many_arguments)]
fn layout_cards(
    ui: &mut Ui,
    cards: &[GoalCard; 3],
    font: &Font,
    theme: &Theme,
    left_x: f32,
    top: f32,
    content_w: f32,
    stacked: bool,
) -> f32 {
    const PAD: f32 = 14.0;
    const GAP: f32 = 12.0;
    const BUTTON_H: f32 = 30.0;
    const BUTTON_GAP: f32 = 6.0;

    let ty = theme.typography();
    let title_h = font.line_height(ty.heading_px(font)).ceil();
    let cap_px = ty.caption_px(font);
    let body_px = ty.body_px(font);
    let card_w = if stacked {
        content_w
    } else {
        ((content_w - GAP * 2.0) / 3.0).floor()
    };
    let inner_w = (card_w - PAD * 2.0).max(40.0);

    let blurb_h = |card: &GoalCard| {
        (font.wrap(card.blurb_text, cap_px, inner_w).len().max(1) as f32 * font.line_height(cap_px))
            .ceil()
    };
    let button_rows = |card: &GoalCard| {
        let mut x = 0.0;
        let mut rows = 1usize;
        for button in &card.buttons {
            let w = plain_button_width(font, button.label, body_px, 8.0).min(inner_w);
            if x > 0.0 && x + w > inner_w {
                rows += 1;
                x = 0.0;
            }
            x += w + BUTTON_GAP;
        }
        rows as f32
    };
    let height_of = |card: &GoalCard| {
        let rows = button_rows(card);
        PAD + title_h
            + 6.0
            + blurb_h(card)
            + 12.0
            + rows * BUTTON_H
            + (rows - 1.0) * BUTTON_GAP
            + PAD
    };
    let tallest = cards.iter().map(height_of).fold(0.0f32, f32::max);

    let mut y = top;
    for (index, card) in cards.iter().enumerate() {
        let x = if stacked {
            left_x
        } else {
            left_x + index as f32 * (card_w + GAP)
        };
        let height = if stacked { height_of(card) } else { tallest };
        place(ui, card.back, x, y, card_w, height);
        place(ui, card.title, x + PAD, y + PAD, inner_w, title_h);
        let blurb_y = y + PAD + title_h + 6.0;
        place(ui, card.blurb, x + PAD, blurb_y, inner_w, blurb_h(card));
        // Buttons sit on the card's bottom edge so they line up across the three.
        let rows = button_rows(card);
        let mut by = y + height - PAD - rows * BUTTON_H - (rows - 1.0) * BUTTON_GAP;
        let mut bx = 0.0;
        for button in &card.buttons {
            let w = plain_button_width(font, button.label, body_px, 8.0).min(inner_w);
            if bx > 0.0 && bx + w > inner_w {
                bx = 0.0;
                by += BUTTON_H + BUTTON_GAP;
            }
            place(ui, button.id, x + PAD + bx, by, w, BUTTON_H);
            bx += w + BUTTON_GAP;
        }
        if stacked {
            y += height + GAP;
        }
    }
    if stacked { y - GAP } else { y + tallest }
}

fn shortened_parent(path: &Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    let raw = parent.display().to_string();
    let raw = raw.strip_prefix(r"\\?\").map_or(raw.clone(), str::to_owned);
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| PathBuf::from(h).display().to_string());
    if let Some(home) = home
        && !home.is_empty()
        && raw
            .get(..home.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&home))
    {
        return format!("~{}", &raw[home.len()..]);
    }
    raw
}

fn add_action_button(
    ui: &mut Ui,
    parent: WidgetId,
    icon: &str,
    label: &str,
    flat: bool,
    primary: bool,
    align: Origin,
) -> WidgetId {
    let mut btn = Button::new(label);
    btn.primary = primary;
    btn.set_flat(flat);
    btn.set_animated(false);
    btn.set_align_origin(align);
    if !icon.is_empty() {
        let _ = btn.set_icon(icon);
    }
    ui.add_child(parent, btn)
}

fn set_label_style(ui: &mut Ui, id: WidgetId, color: horizon_core::Color, size: f32) {
    if let Some(lbl) = ui.get_mut::<Label>(id) {
        lbl.color = Some(color);
        lbl.size = size;
    }
}

/// Matches `horizon_ui::controls::Button` overhead for a Codicon + label button:
/// `pad.left (12) + pad.right (12) + icon_room(line) + ICON_LABEL_GAP_PX (7)`.
fn button_icon_room(font: &Font, px: f32) -> f32 {
    (font.line_height(px) * (0.9 + 0.22 * 2.0)).round()
}

/// X offset where a left-aligned icon `Button`'s label text begins (`12 + icon_room + 7`).
fn button_text_offset(font: &Font, px: f32) -> f32 {
    12.0 + button_icon_room(font, px) + 7.0
}

fn icon_button_extra(font: &Font, px: f32, safety: f32) -> f32 {
    24.0 + button_icon_room(font, px) + 7.0 + safety
}

fn icon_button_width(font: &Font, label: &str, px: f32, safety: f32) -> f32 {
    button_width(font, label, px, icon_button_extra(font, px, safety))
}

fn plain_button_width(font: &Font, label: &str, px: f32, safety: f32) -> f32 {
    button_width(font, label, px, 24.0 + safety)
}

fn button_width(font: &Font, label: &str, px: f32, extra: f32) -> f32 {
    (font.measure(label, px).x + extra).ceil()
}

#[allow(clippy::too_many_arguments)]
fn layout_button_row(
    ui: &mut Ui,
    font: &Font,
    items: &[(WidgetId, &str)],
    left_x: f32,
    y: f32,
    max_w: f32,
    height: f32,
    gap: f32,
    px: f32,
    extra: f32,
) -> f32 {
    let mut x = left_x;
    let mut row_y = y;
    for &(id, lbl) in items {
        let w = button_width(font, lbl, px, extra).min(max_w);
        if x > left_x && x + w > left_x + max_w {
            x = left_x;
            row_y += height + gap;
        }
        place(ui, id, x, row_y, w, height);
        x += w + gap;
    }
    row_y + height
}

fn place(ui: &mut Ui, id: WidgetId, x: f32, y: f32, w: f32, h: f32) {
    let position = Vec2::new(x, y);
    let size = Vec2::new(w.max(0.0), h.max(0.0));
    if let Some(style) = ui.style(id)
        && style.anchor == Origin::TopLeft
        && style.pivot == Some(Origin::TopLeft)
        && style.position == position
        && style.size == size
    {
        return;
    }
    ui.set_style(
        id,
        Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position,
            size,
            ..Default::default()
        },
    );
}
