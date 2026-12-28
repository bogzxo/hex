//! The window with the extensions: somebody's own and those that come with Hex at the left, and at the right what the chosen one is
//! for, its settings, its commands and what it may do.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_hidl::Value;
use horizon_input::{Key, Modifiers};
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page, PageRow};
use horizon_ui::lists::ListLine;
use horizon_ui::theme::Tone;
use horizon_ui::units::Unit;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EmptyState, EventCtx};

use crate::extensions::Extensions;
use crate::extensions::manifest::{
    CURRENT_HOST_ABI, ExtensionCommandInfo, ExtensionSetting, ExtensionSettingKind, ExtensionSource, ExtensionViewContribution,
};
use crate::extensions::runtime::{ExtensionEditRequest, ExtensionNotice};
use crate::extensions::trust::Trust;
use crate::extensions::view_host::PendingExtensionEdit;

// The parts of the view.
const SEARCH: &str = "search";
const LIST: &str = "list";
const PAGE: &str = "page";
const EMPTY: &str = "empty";
const FOOT: &str = "foot";

/// How wide the list is.
const LEFT: f32 = 290.0;
/// So many of the last messages of an extension stand on its page.
const MOST_SAID: usize = 8;

const IS_ON: &str = "on";
const FILES: &str = "files";
const TRUST: &str = "trust";
const NO_TRUST: &str = "no-trust";
const AGAIN: &str = "again";
const FORGET: &str = "forget";
const FOLDER: &str = "folder";
const NEW: &str = "new";
const AGENTS: &str = "agents";
/// Before the id of a setting, a command, a view and a change that waits.
const SETTING: &str = "setting:";
const COMMAND: &str = "command:";
const VIEW: &str = "view:";
const ALLOW: &str = "allow:";
const REFUSE: &str = "refuse:";

const OWN_TITLE: &str = "Your own extensions stand here";
const OWN: &str = "An extension is a folder with a project.hor and your scripts. Put it into the extensions folder, and it stands in this list \
                   at once. It runs as soon as you have said that you trust it.";
const NOT_YET: &str = "Trust it only if you know who made it. It could read and change the files in the folders you have open, the text on \
                       screen and the clipboard.";
const HAS_CHANGED: &str = "You trusted it, but its files are others now, so Hex hasn't started it. It could read and change the files in \
                           the folders you have open, the text on screen and the clipboard.";
const MAY: &str = "It reads and changes files in the folders you have open, the text on screen and the clipboard. It can't start programs.";

/// Whoever looks for one of these here finds where they are. They aren't extensions.
const KNOWN_AGENTS: [&str; 3] = ["Antigravity", "Claude Code", "Codex"];

/// An extension as it was when the window last looked.
#[derive(Debug, Clone)]
pub struct ExtensionCardSnapshot {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub folder: PathBuf,
    pub source: ExtensionSource,
    pub enabled: bool,
    pub active: bool,
    pub trust: Trust,
    pub failed: Option<String>,
    /// The version of Hex that it was made for, if this one is too different.
    pub made_for: Option<String>,
    pub settings: Vec<ExtensionSetting>,
    pub setting_values: Vec<(String, Value)>,
    pub commands: Vec<ExtensionCommandInfo>,
    pub views: Vec<ExtensionViewContribution>,
}

impl ExtensionCardSnapshot {
    fn is_own(&self) -> bool {
        self.source == ExtensionSource::User
    }

    /// Nobody said yet that it may run, with the files that it has now.
    fn waits_for_trust(&self) -> bool {
        matches!(self.trust, Trust::Missing | Trust::Changed)
    }

    /// What its row says. One that runs says nothing.
    fn state(&self, asks: bool) -> Option<(&'static str, Tone)> {
        if self.failed.is_some() {
            Some(("failed", Tone::Danger))
        } else if self.made_for.is_some() {
            Some(("for another Hex", Tone::Danger))
        } else if self.trust == Trust::Missing {
            Some(("not trusted", Tone::Warning))
        } else if self.trust == Trust::Changed {
            Some(("changed", Tone::Warning))
        } else if asks {
            Some(("asks", Tone::Warning))
        } else {
            (!self.enabled).then_some(("off", Tone::Neutral))
        }
    }

    fn goes_with(&self, query: &str, state: Option<&str>) -> bool {
        let query = query.trim().to_lowercase();
        let all = [&*self.name, &*self.id, &*self.description, &*self.author, state.unwrap_or_default()];
        all.iter().any(|text| text.to_lowercase().contains(&query))
    }

    fn value_for(&self, setting: &ExtensionSetting) -> Value {
        let kept = self.setting_values.iter().find(|(key, _)| *key == setting.key);
        kept.map_or_else(|| setting.default.clone(), |(_, value)| value.clone())
    }

    /// `2.0.0, by bogz, comes with Hex`.
    fn says(&self) -> String {
        let by = match (self.author.trim(), self.waits_for_trust()) {
            ("", true) => "by somebody Hex doesn't know".to_owned(),
            ("", false) => String::new(),
            (author, _) => format!("by {author}"),
        };
        let from = if self.is_own() { "" } else { "comes with Hex" };
        let all = [self.version.trim(), &by, from];
        all.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
    }
}

/// What somebody did in the window, for the program to do.
#[derive(Debug, Clone, PartialEq)]
pub enum ManagerAction {
    SetEnabled { extension_id: String, enabled: bool },
    Activate { extension_id: String },
    /// Shows what the extension may do and asks whether it may run.
    AskForTrust { extension_id: String },
    TakeTrustBack { extension_id: String },
    SetSetting { extension_id: String, key: String, value: Value },
    RunCommand { extension_id: String, command: String },
    OpenView { extension_id: String, view_id: String },
    ApproveEdit(u64),
    RejectEdit(u64),
    /// Its messages needn't be kept any longer.
    ForgetNotices { extension_id: String },
    /// Its files open in tabs, so that somebody can read them before they trust it.
    OpenFiles(PathBuf),
    OpenFolder,
    New,
    ShowAgents,
}

/// What is chosen, and what a line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Chosen {
    Label,
    /// The line that says that there is none of somebody's own.
    Own,
    Extension(String),
    Agent(&'static str),
}

/// What the window shows and does.
#[derive(Default)]
pub struct ExtensionsManager {
    cards: Vec<ExtensionCardSnapshot>,
    notices: Vec<ExtensionNotice>,
    pending_edits: Vec<PendingExtensionEdit>,
    query: String,
    lines: Rc<Vec<ListLine>>,
    stand_for: Vec<Chosen>,
    chosen: Option<Chosen>,
    actions: Vec<ManagerAction>,
    asks: Asks,
}

pub type ExtensionsManagerView = View<ExtensionsManager>;

impl ExtensionsManager {
    /// Shows the extensions as `registry` has them now.
    pub fn sync_from(&mut self, registry: &Extensions) {
        let cards = registry.list().iter().map(|entry| {
            let manifest = &entry.manifest;
            let module = manifest.module.as_ref().filter(|module| !module.is_host_abi_compatible(CURRENT_HOST_ABI));
            let values = manifest.settings.iter();
            let values = values.filter_map(|setting| Some((setting.key.clone(), registry.setting_value(&manifest.id, &setting.key)?)));
            ExtensionCardSnapshot {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                description: manifest.description.clone(),
                version: manifest.version.clone(),
                author: manifest.author.clone(),
                folder: manifest.folder.clone(),
                source: manifest.source,
                enabled: entry.enabled,
                active: entry.is_active(),
                trust: entry.trust,
                failed: entry.failed.clone(),
                made_for: module.map(|module| module.host_abi.clone()),
                settings: manifest.settings.clone(),
                setting_values: values.collect(),
                commands: entry.commands(),
                views: entry.views(),
            }
        });
        self.cards = cards.collect();
        self.list();
    }

    pub fn set_notices(&mut self, notices: Vec<ExtensionNotice>) {
        self.notices = notices;
    }

    pub fn set_pending_edits(&mut self, edits: Vec<PendingExtensionEdit>) {
        self.pending_edits = edits;
        self.list();
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.list();
        self.asks.top(LIST);
    }

    pub fn selected_id(&self) -> Option<&str> {
        match &self.chosen {
            Some(Chosen::Extension(id)) => Some(id),
            _ => None,
        }
    }

    pub fn select(&mut self, id: impl Into<String>) {
        self.query.clear();
        self.chosen = Some(Chosen::Extension(id.into()));
        self.list();
        self.asks.reveal(LIST);
    }

    /// Whether [`take_actions`](Self::take_actions) has something to give. Asked first, as a mutable borrow builds the view again.
    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn take_actions(&mut self) -> Vec<ManagerAction> {
        std::mem::take(&mut self.actions)
    }

    fn card(&self) -> Option<&ExtensionCardSnapshot> {
        let id = self.selected_id()?;
        self.cards.iter().find(|card| card.id == id)
    }

    fn edits_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a PendingExtensionEdit> {
        self.pending_edits.iter().filter(move |edit| by(&edit.request).eq_ignore_ascii_case(id))
    }

    /// The lines of the list again. What is chosen stays, or is the first line that is left.
    fn list(&mut self) {
        let mut lines: Vec<(ListLine, Chosen)> = Vec::new();
        let label = |name: &str| (ListLine { name: name.to_owned(), is_label: true, ..ListLine::default() }, Chosen::Label);
        let is_searching = !self.query.trim().is_empty();
        for (is_own, name) in [(true, "Yours"), (false, "Come with Hex")] {
            let mut cards: Vec<_> = self.cards.iter().filter(|card| card.is_own() == is_own).collect();
            cards.sort_by_cached_key(|card| card.name.to_lowercase());
            let of_these = cards.into_iter().filter_map(|card| {
                let state = card.state(self.edits_of(&card.id).next().is_some());
                card.goes_with(&self.query, state.map(|(says, _)| says)).then(|| {
                    let says = state.map(|(says, tone)| (says.to_owned(), tone)).into_iter().collect();
                    let line = ListLine { name: card.name.clone(), says, is_quiet: !card.enabled, ..ListLine::default() };
                    (line, Chosen::Extension(card.id.clone()))
                })
            });
            let mut of_these: Vec<_> = of_these.collect();
            if of_these.is_empty() && is_own && !is_searching {
                of_these.push((ListLine { name: "None yet".to_owned(), ..ListLine::default() }, Chosen::Own));
            }
            if !of_these.is_empty() {
                lines.push(label(name));
                lines.append(&mut of_these);
            }
        }
        let query = self.query.trim().to_lowercase();
        let is_agent = |name: &&&str| query.len() > 1 && (name.to_lowercase().contains(&query) || "agents".starts_with(&*query));
        let agents: Vec<_> = KNOWN_AGENTS.iter().filter(is_agent).collect();
        if !agents.is_empty() {
            lines.push(label("Agents"));
            let line = |name: &str| ListLine { name: name.to_owned(), says: vec![("in the settings".to_owned(), Tone::Neutral)], ..ListLine::default() };
            lines.extend(agents.into_iter().map(|name| (line(name), Chosen::Agent(name))));
        }
        let (lines, stand_for): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
        (self.lines, self.stand_for) = (Rc::new(lines), stand_for);
        let is_there = self.chosen.as_ref().is_some_and(|chosen| self.stand_for.contains(chosen));
        if !is_there {
            self.chosen = self.stand_for.iter().find(|one| **one != Chosen::Label).cloned();
        }
    }

    fn foot(&self) -> String {
        let (all, off) = (self.cards.len(), self.cards.iter().filter(|card| !card.enabled).count());
        let all = if all == 1 { "1 extension".to_owned() } else { format!("{all} extensions") };
        if off == 0 { all } else { format!("{all}, {off} off") }
    }

    fn page(&self, card: &ExtensionCardSnapshot) -> Page {
        let mut page = Page::new(&*card.id, &*card.name, card.says());
        if card.is_own() {
            page.tools.push(Tool::new(FILES, "Open Its Files").with_variant(horizon_ui::Variant::Secondary));
        }
        if !card.waits_for_trust() {
            page.tools.push(Tool::switch(IS_ON, "", card.enabled).with_tip(if card.enabled { "Turn It Off" } else { "Turn It On" }));
        }
        let blocks = &mut page.blocks;
        if !card.description.trim().is_empty() {
            blocks.push(Block::words(card.description.trim()));
        }
        blocks.extend(self.cards_of(card));
        if !card.settings.is_empty() && !card.waits_for_trust() {
            let changed = card.settings.iter().filter(|setting| card.value_for(setting) != setting.default).count();
            let many = card.settings.len();
            let note = match changed {
                0 => String::new(),
                1 => format!("1 of {many} differs from the default"),
                _ => format!("{changed} of {many} differ from the default"),
            };
            blocks.push(Block::noted("Settings", note));
            blocks.extend(card.settings.iter().map(|setting| Block::Row(row_of(setting, &card.value_for(setting)))));
        }
        if !card.commands.is_empty() {
            blocks.push(Block::section("Commands"));
            blocks.extend(card.commands.iter().map(|command| {
                let keys = command.shortcut.as_deref().map(crate::settings::keys_shown).unwrap_or_default();
                let id = format!("{COMMAND}{}", command.name);
                let run = Tool::new(id.clone(), "Run").with_tip(format!("Run {}", command.title));
                Block::Row(PageRow::new(id, &*command.title, Holds::Keys(keys)).with_tool(run))
            }));
        }
        if !card.views.is_empty() {
            blocks.push(Block::section("Views"));
            blocks.extend(card.views.iter().map(|view| {
                let id = format!("{VIEW}{}", view.id);
                let open = Tool::new(id.clone(), "Open").with_tip(format!("Open {}", view.title));
                Block::Row(PageRow::new(id, &*view.title, Holds::Nothing).with_tool(open))
            }));
        }
        let of_it = self.notices.iter().filter(|notice| notice.is_of(&card.id) && !notice.is_quiet_note());
        let said: Vec<&str> = of_it.map(ExtensionNotice::text).collect();
        if !said.is_empty() {
            blocks.push(Block::section("What it said"));
            blocks.push(Block::Output(said[said.len().saturating_sub(MOST_SAID)..].join("\n")));
            blocks.push(Block::Tools(vec![Tool::new(FORGET, "Clear")]));
        }
        if !card.waits_for_trust() {
            blocks.push(Block::section("What it may do"));
            blocks.push(Block::words(MAY));
        }
        if card.is_own() && card.trust == Trust::Given {
            blocks.push(Block::quiet("You trust it. It starts with Hex until one of its files changes."));
            blocks.push(Block::Tools(vec![
                Tool::new(NO_TRUST, "Don't Trust It Any More").with_variant(horizon_ui::Variant::Secondary),
            ]));
        }
        page
    }

    /// What has to be decided or is wrong, before everything else.
    fn cards_of(&self, card: &ExtensionCardSnapshot) -> Vec<Block> {
        let button = |id: String, name: &str| Tool::new(id, name).with_variant(horizon_ui::Variant::Secondary);
        let mut cards = Vec::new();
        if card.waits_for_trust() {
            let (title, says) =
                if card.trust == Trust::Changed { ("It has changed", HAS_CHANGED) } else { ("It has not run yet", NOT_YET) };
            cards.push(Block::Card {
                title: title.to_owned(),
                tone: Tone::Warning,
                says: says.to_owned(),
                path: whole(&card.folder),
                tools: vec![button(TRUST.to_owned(), "Trust and Start...")],
            });
        }
        if let Some(why) = &card.failed {
            cards.push(Block::Card {
                title: "It doesn't run".to_owned(),
                tone: Tone::Danger,
                says: why.clone(),
                path: String::new(),
                tools: if card.waits_for_trust() { Vec::new() } else { vec![button(AGAIN.to_owned(), "Try Again")] },
            });
        }
        if let Some(other) = &card.made_for {
            cards.push(Block::Card {
                title: "It is made for another Hex".to_owned(),
                tone: Tone::Danger,
                says: format!("It needs version {other} of what Hex offers to extensions, and this Hex has {CURRENT_HOST_ABI}. Somebody has to build it again."),
                path: String::new(),
                tools: Vec::new(),
            });
        }
        cards.extend(self.edits_of(&card.id).map(|edit| {
            let (title, says) = match &edit.request {
                ExtensionEditRequest::Select { .. } => ("It wants to choose other text", String::new()),
                ExtensionEditRequest::ReplaceText { from, text, .. } => {
                    ("It wants to change the text on screen", format!("In line {} it would write:\n{}", from.line, start_of(text)))
                }
            };
            Block::Card {
                title: title.to_owned(),
                tone: Tone::Warning,
                says,
                path: String::new(),
                tools: vec![button(format!("{ALLOW}{}", edit.id), "Allow"), button(format!("{REFUSE}{}", edit.id), "Don't Allow")],
            }
        }));
        cards
    }

    fn agent_page(name: &str) -> Page {
        let mut page = Page::new(name, name, "An agent, not an extension");
        page.blocks = vec![
            Block::words("Agents are a part of Hex. Which of them you use, with which model and what they may do is in the settings."),
            Block::Tools(vec![Tool::new(AGENTS, "Open the Settings of Agents").with_variant(horizon_ui::Variant::Secondary)]),
        ];
        page
    }

    fn pressed(&mut self, button: &str) {
        let action = match button {
            FOLDER => Some(ManagerAction::OpenFolder),
            NEW => Some(ManagerAction::New),
            AGENTS => Some(ManagerAction::ShowAgents),
            _ => self.pressed_on_page(button),
        };
        self.actions.extend(action);
    }

    fn pressed_on_page(&self, button: &str) -> Option<ManagerAction> {
        let card = self.card()?;
        let extension_id = card.id.clone();
        Some(match button {
            FILES => ManagerAction::OpenFiles(card.folder.clone()),
            TRUST => ManagerAction::AskForTrust { extension_id },
            NO_TRUST => ManagerAction::TakeTrustBack { extension_id },
            AGAIN => ManagerAction::Activate { extension_id },
            FORGET => ManagerAction::ForgetNotices { extension_id },
            _ => {
                let (what, id) = button.split_once(':')?;
                match &button[..=what.len()] {
                    COMMAND => ManagerAction::RunCommand { extension_id, command: id.to_owned() },
                    VIEW => ManagerAction::OpenView { extension_id, view_id: id.to_owned() },
                    ALLOW => ManagerAction::ApproveEdit(id.parse().ok()?),
                    REFUSE => ManagerAction::RejectEdit(id.parse().ok()?),
                    _ => return None,
                }
            }
        })
    }

    /// Another value for a setting of the extension that is shown.
    fn set(&mut self, row: &str, value: impl FnOnce(&ExtensionSetting) -> Option<Value>) {
        let Some(card) = self.card() else { return };
        let Some(setting) = row.strip_prefix(SETTING).and_then(|key| card.settings.iter().find(|setting| setting.key == key)) else { return };
        let Some(value) = value(setting).filter(|value| *value != card.value_for(setting)) else { return };
        let (extension_id, key) = (card.id.clone(), setting.key.clone());
        // Until the extension has it, so that a field shows what was typed.
        if let Some(card) = self.cards.iter_mut().find(|card| card.id == extension_id) {
            card.setting_values.retain(|(kept, _)| *kept != key);
            card.setting_values.push((key.clone(), value.clone()));
        }
        self.actions.push(ManagerAction::SetSetting { extension_id, key, value });
    }

    fn on_page(&mut self, event: DetailsEvent) {
        match event {
            DetailsEvent::Pressed(button) => self.pressed(&button),
            DetailsEvent::Switched(id, enabled) if id == IS_ON => {
                let action = self.selected_id().map(|id| ManagerAction::SetEnabled { extension_id: id.to_owned(), enabled });
                self.actions.extend(action);
            }
            DetailsEvent::Switched(row, is_on) => self.set(&row, |_| Some(Value::Bool(is_on))),
            DetailsEvent::Typed(row, text) => self.set(&row, |_| Some(Value::String(text))),
            DetailsEvent::Number(row, number) => {
                self.set(&row, |setting| setting.fitted(&Value::Number(if setting.is_whole { number.round() } else { number })));
            }
            DetailsEvent::Chose(row, at) => self.set(&row, |setting| Some(Value::String(setting.choices.get(at)?.clone()))),
            DetailsEvent::Entered(_) | DetailsEvent::Left(_) | DetailsEvent::Colored(..) | DetailsEvent::Picked(_) => {}
        }
    }
}

/// Who wants the change.
fn by(request: &ExtensionEditRequest) -> &str {
    match request {
        ExtensionEditRequest::Select { extension_id, .. } | ExtensionEditRequest::ReplaceText { extension_id, .. } => extension_id,
    }
}

/// The first lines of a text that an extension wants to write.
fn start_of(text: &str) -> String {
    const MOST: usize = 6;
    let mut lines: Vec<&str> = text.lines().take(MOST + 1).collect();
    if lines.len() > MOST {
        lines[MOST] = "\u{2026}";
    }
    lines.join("\n")
}

/// The whole path, without the form that Windows gives it for long ones.
fn whole(folder: &Path) -> String {
    dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf()).to_string_lossy().into_owned()
}

fn row_of(setting: &ExtensionSetting, value: &Value) -> PageRow {
    let text = |is_code| Holds::Text { text: said(value), hint: String::new(), is_code, is_wrong: false };
    let holds = match setting.kind {
        ExtensionSettingKind::Flag => Holds::Switch(value.as_bool().unwrap_or_default()),
        ExtensionSettingKind::Number => Holds::Number {
            value: value.as_f64().unwrap_or_default(),
            range: if setting.ranged() { [setting.least, setting.most] } else { [f64::MIN, f64::MAX] },
            step: setting.step,
            unit: Unit::NONE,
            has_slider: setting.slider,
            is_whole: setting.is_whole,
        },
        ExtensionSettingKind::Choice => {
            let named = setting.choices.iter().enumerate();
            let names = named.map(|(at, choice)| setting.labels.get(at).filter(|label| !label.is_empty()).unwrap_or(choice).clone());
            let now = said(value);
            let chosen = setting.choices.iter().position(|choice| choice.eq_ignore_ascii_case(&now)).unwrap_or(usize::MAX);
            Holds::Choice { names: names.collect(), chosen }
        }
        ExtensionSettingKind::Path => text(true),
        ExtensionSettingKind::Text => text(false),
    };
    let title = if setting.title.is_empty() { &setting.key } else { &setting.title };
    PageRow::new(format!("{SETTING}{}", setting.key), &**title, holds).helped(&*setting.about).changed(*value != setting.default)
}

fn said(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Bool(is_on) => is_on.to_string(),
        _ => String::new(),
    }
}

impl ViewModel for ExtensionsManager {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        parts.field(SEARCH, Field { hint: "Search the extensions", is_search: true, ..Field::new(&self.query) });
        let at = self.chosen.as_ref().and_then(|chosen| self.stand_for.iter().position(|one| one == chosen));
        parts.list(LIST, Rows::new(Rc::clone(&self.lines) as _).chosen(at).empty("No extension goes with that"));
        parts.beside(LEFT);
        match &self.chosen {
            Some(Chosen::Own) => parts.own(
                EMPTY,
                None,
                || EmptyState::new("extensions", OWN_TITLE, OWN).with_button("New Extension...").with_button("Open Extensions Folder"),
                |_| {},
            ),
            Some(Chosen::Agent(name)) => parts.details(PAGE, Self::agent_page(name)),
            _ => parts.details(PAGE, self.card().map(|card| self.page(card)).unwrap_or_default()),
        }
        let button = |id, name| Tool::new(id, name).with_variant(horizon_ui::Variant::Secondary);
        parts.foot(FOOT, self.foot(), vec![button(FOLDER, "Open Extensions Folder"), button(NEW, "New Extension...")]);
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (SEARCH, Said::Typed(text)) => self.set_query(text),
            (LIST, Said::Chose(Some(at)) | Said::Took(at, _)) => {
                self.chosen = self.stand_for.get(at).filter(|one| **one != Chosen::Label).cloned().or(self.chosen.take());
            }
            (PAGE, Said::Details(event)) => self.on_page(event),
            (EMPTY, Said::Own(Action::Selected(at))) => self.pressed(if at == 0 { NEW } else { FOLDER }),
            (FOOT, Said::Pressed(button)) => self.pressed(&button),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    /// Escape empties the search before it closes the window.
    fn key(&mut self, _spot: Spot, key: Key, _mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        let does = key == Key::Escape && !self.query.is_empty();
        if does {
            self.set_query("");
        }
        does
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_core::Rect;
    use horizon_input::{InputEvent, InputState, MouseButton};
    use horizon_ui::accessibility::Role;
    use horizon_ui::{Ui, Widget as _, WidgetId};

    const PLACE: Rect = Rect::new(0.0, 0.0, 990.0, 616.0);

    struct Window {
        ui: Ui,
        view: WidgetId,
        input: InputState,
    }

    impl Window {
        fn new(cards: Vec<ExtensionCardSnapshot>) -> Self {
            let mut ui = Ui::new();
            let mut model = ExtensionsManager { cards, ..ExtensionsManager::default() };
            model.list();
            let view = ui.add(ExtensionsManagerView::of(model));
            ui.style_mut(view).expect("the view").fill = horizon_layout::Fill::Both;
            let mut window = Self { ui, view, input: InputState::default() };
            window.frame();
            window
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, PLACE, 0.1);
            self.input.end_frame();
        }

        fn view(&mut self) -> &mut ExtensionsManagerView {
            self.ui.get_mut(self.view).expect("the view")
        }

        /// What stands in the window for whoever hears it.
        fn said(&mut self) -> String {
            format!("{:?}", self.view().access_node(PLACE).expect("a view says what is in it"))
        }

        /// Presses what has this name.
        fn press(&mut self, role: Role, name: &str) {
            let node = self.view().access_node(PLACE).expect("a view says what is in it");
            let at = node.find(role, name).unwrap_or_else(|| panic!("no {name} in {node:?}")).bounds;
            for down in [true, false] {
                self.input.push(InputEvent::mouse(MouseButton::Left, down, at.center()));
                self.frame();
            }
        }
    }

    fn setting(kind: ExtensionSettingKind, key: &str, default: Value) -> ExtensionSetting {
        ExtensionSetting {
            key: key.to_owned(),
            title: String::new(),
            about: String::new(),
            kind,
            default,
            choices: vec!["a".to_owned(), "b".to_owned()],
            labels: Vec::new(),
            help: Vec::new(),
            least: 0.0,
            most: 10.0,
            step: 1.0,
            slider: false,
            is_whole: true,
        }
    }

    fn card(name: &str, source: ExtensionSource) -> ExtensionCardSnapshot {
        ExtensionCardSnapshot {
            id: name.to_lowercase().replace(' ', "_"),
            name: name.to_owned(),
            description: format!("What {name} is for."),
            version: "2.0.0".to_owned(),
            author: "bogz".to_owned(),
            folder: std::env::temp_dir().join("extensions").join(name),
            source,
            enabled: true,
            active: true,
            trust: if source == ExtensionSource::User { Trust::Given } else { Trust::NotNeeded },
            failed: None,
            made_for: None,
            settings: Vec::new(),
            setting_values: Vec::new(),
            commands: Vec::new(),
            views: Vec::new(),
        }
    }

    fn names(view: &ExtensionsManager) -> Vec<&str> {
        view.lines.iter().map(|line| line.name.as_str()).collect()
    }

    #[test]
    fn without_one_of_somebodys_own_it_says_how_to_make_one() {
        let mut window = Window::new(vec![card("Todo", ExtensionSource::BuiltIn)]);
        assert_eq!(names(window.view()), ["Yours", "None yet", "Come with Hex", "Todo"]);
        assert!(window.said().contains(OWN_TITLE), "{}", window.said());
        window.press(Role::Button, "Open Extensions Folder");
        assert_eq!(window.view().take_actions(), [ManagerAction::OpenFolder]);
    }

    #[test]
    fn one_that_nobody_trusts_shows_where_it_is_and_nothing_that_would_run_it() {
        let mut wait = card("Marks", ExtensionSource::User);
        (wait.trust, wait.active, wait.author) = (Trust::Missing, false, String::new());
        wait.settings = vec![setting(ExtensionSettingKind::Flag, "loud", Value::Bool(false))];
        let folder = whole(&wait.folder);
        let mut window = Window::new(vec![card("Todo", ExtensionSource::BuiltIn), wait]);
        assert_eq!(window.view().selected_id(), Some("marks"));
        let view = window.view();
        let page = view.page(view.card().expect("it is there"));
        assert!(page.blocks.iter().any(|block| matches!(block, Block::Card { path, .. } if *path == folder)), "{page:?}");
        assert_eq!(page.says, "2.0.0, by somebody Hex doesn't know");
        assert!(!page.tools.iter().any(|tool| tool.id == IS_ON), "it can't be switched on around the question");
        assert!(!page.blocks.contains(&Block::section("Settings")));
        window.press(Role::Button, "Trust and Start...");
        assert_eq!(window.view().take_actions(), [ManagerAction::AskForTrust { extension_id: "marks".to_owned() }]);
    }

    #[test]
    fn a_row_only_says_what_is_not_as_usual() {
        let mut off = card("Emmet", ExtensionSource::BuiltIn);
        off.enabled = false;
        let mut failed = card("Marks", ExtensionSource::User);
        failed.failed = Some("line 3 is wrong".to_owned());
        let mut window = Window::new(vec![card("Todo", ExtensionSource::BuiltIn), off, failed]);
        let says: Vec<_> = window.view().lines.iter().map(|line| line.says.first().map(|(says, _)| says.clone()).unwrap_or_default()).collect();
        assert_eq!(says, ["", "failed", "", "off", ""]);
        assert_eq!(window.view().foot(), "3 extensions, 1 off");
        // What a row says finds it too.
        window.view().set_query("off");
        assert_eq!(names(window.view()), ["Come with Hex", "Emmet"]);
        assert_eq!(window.view().selected_id(), Some("emmet"));
    }

    #[test]
    fn somebody_who_looks_for_an_agent_is_led_to_the_settings() {
        let mut window = Window::new(vec![card("Todo", ExtensionSource::BuiltIn)]);
        assert!(!names(window.view()).contains(&"Claude Code"), "it is no extension");
        window.view().set_query("claude");
        window.frame();
        assert_eq!(names(window.view()), ["Agents", "Claude Code"]);
        window.press(Role::Button, "Open the Settings of Agents");
        assert_eq!(window.view().take_actions(), [ManagerAction::ShowAgents]);
        window.view().set_query("");
        assert_eq!(names(window.view()), ["Yours", "None yet", "Come with Hex", "Todo"]);
    }

    #[test]
    fn a_setting_is_changed_on_the_page_and_counted() {
        let mut one = card("Todo", ExtensionSource::BuiltIn);
        one.settings = vec![
            setting(ExtensionSettingKind::Flag, "loud", Value::Bool(false)),
            setting(ExtensionSettingKind::Choice, "how", Value::String("a".to_owned())),
            setting(ExtensionSettingKind::Number, "most", Value::Number(3.0)),
        ];
        let mut window = Window::new(vec![one]);
        window.view().select("todo");
        window.frame();
        window.press(Role::Switch, "loud");
        let set = |key: &str, value| ManagerAction::SetSetting { extension_id: "todo".to_owned(), key: key.to_owned(), value };
        assert_eq!(window.view().take_actions(), [set("loud", Value::Bool(true))]);
        assert!(window.said().contains("1 of 3 differs from the default"), "{}", window.said());
        window.view().on_page(DetailsEvent::Chose(format!("{SETTING}how"), 1));
        window.view().on_page(DetailsEvent::Number(format!("{SETTING}most"), 40.0));
        // It is that already.
        window.view().on_page(DetailsEvent::Chose(format!("{SETTING}how"), 1));
        assert_eq!(window.view().take_actions(), [set("how", Value::String("b".to_owned())), set("most", Value::Number(10.0))]);
    }

    #[test]
    fn a_change_that_waits_is_allowed_or_not_beside_its_text() {
        let mut window = Window::new(vec![card("Todo", ExtensionSource::BuiltIn)]);
        let place = |line| crate::extensions::ExtensionTextPos { line, column: 1 };
        let request = ExtensionEditRequest::ReplaceText {
            extension_id: "TODO".to_owned(),
            from: place(4),
            to: place(4),
            text: "// done".to_owned(),
            caret_offset: None,
        };
        window.view().set_pending_edits(vec![PendingExtensionEdit { id: 7, request }]);
        window.view().select("todo");
        window.frame();
        assert_eq!(window.view().lines.last().expect("the row").says[0].0, "asks");
        assert!(window.said().contains("In line 4 it would write"), "{}", window.said());
        window.press(Role::Button, "Don't Allow");
        assert_eq!(window.view().take_actions(), [ManagerAction::RejectEdit(7)]);
    }

    #[test]
    fn its_messages_stand_on_its_page_alone() {
        let say = |id: &str, text: &str| ExtensionNotice::Say { extension_id: id.to_owned(), extension_name: id.to_owned(), text: text.to_owned() };
        let mut window = Window::new(vec![card("Todo", ExtensionSource::BuiltIn), card("Emmet", ExtensionSource::BuiltIn)]);
        window.view().set_notices(vec![say("TODO", "three left"), say("emmet", "no such word")]);
        window.view().select("todo");
        window.frame();
        let said = window.said();
        assert!(said.contains("three left") && !said.contains("no such word"), "{said}");
        window.press(Role::Button, "Clear");
        assert_eq!(window.view().take_actions(), [ManagerAction::ForgetNotices { extension_id: "todo".to_owned() }]);
        assert_eq!(start_of("1\n2\n3\n4\n5\n6\n7\n8"), "1\n2\n3\n4\n5\n6\n\u{2026}");
    }
}
