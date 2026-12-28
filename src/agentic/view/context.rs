//! What a click with the right button offers in what was said and in the composer, and the tooltips.

use super::{AgenticEvent, AgenticView, ContextMenuEntry, EventCtx, Focus, Hit, Menu, MenuTarget, Rect, Role, Vec2};
use crate::agentic::markdown::{InlineSpan, MdBlock, parse_markdown};

impl AgenticView {
    pub(super) fn hover_tooltip(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if !bounds.contains(point) || self.drag.is_some() {
            return None;
        }
        if self.pane_at(point).is_some() {
            return self.pane_tooltip(point);
        }
        let says = match self.hit_at(point)? {
            Hit::FleetGrip | Hit::SideGrip => "Drag to make it wider, double-click for the usual width",
            Hit::ComposerGrip => "Drag to make it higher",
            Hit::Agent(_) => "Open the Agent",
            Hit::Menu(Menu::Model) => "Which agent answers, and with which model",
            Hit::Menu(Menu::Effort) => "How long it thinks before it answers",
            Hit::Menu(Menu::Mode) => return Some(self.mode_says()),
            Hit::OpenChange(at) => return self.files.get(at).map(|file| file.path.clone()),
            Hit::AcceptChange(_) => "Accept",
            Hit::RejectChange(_) => "Take Back",
            Hit::AcceptAll => "All changes stay, and the list is empty",
            Hit::RejectAll => "Every file is as it was before the agent",
            Hit::Answer { ask, which } => return self.snap.asks.get(ask)?.answers.get(which).map(|(_, says)| says.clone()).filter(|says| !says.is_empty()),
            Hit::Send if self.snap.running => "The agent hears it while it works (Enter)",
            Hit::Send => "Enter sends, Shift+Enter begins a new line",
            Hit::SendLater => "It is sent when this turn is over (Ctrl+Enter)",
            Hit::TakeBack(_) => "Don't send it, write on it instead",
            Hit::CopyCode(..) => "Copy Code",
            Hit::Retry => "Ask the same again",
            Hit::Follow => "When the agent has changed a scene, Hex makes a screenshot of it",
            Hit::OpenPreview => "Look at the scene from here",
            _ => return None,
        };
        Some(says.to_owned())
    }

    pub(super) fn menu_entries(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.menu_target.set(None);
        if !bounds.contains(point) || self.snap.diagnostics.is_some() || self.menu.is_some() || self.pane_at(point).is_some() {
            return Vec::new();
        }
        let target = match self.hit_at(point) {
            Some(Hit::Composer) => Some(MenuTarget::Composer),
            Some(Hit::ComposerGrip | Hit::FleetGrip | Hit::SideGrip) => None,
            _ => self
                .message_regions
                .borrow()
                .iter()
                .rev()
                .find_map(|(rect, target)| rect.contains(point).then_some(*target)),
        };
        let Some(target) = target else {
            return Vec::new();
        };
        let item = ContextMenuEntry::new;
        let entries = match target {
            MenuTarget::Code { .. } => vec![
                item("code-copy", "Copy Code Block").with_icon("copy"),
                item("code-insert", "Insert Code into Composer"),
                item("message-markdown", "Copy Full Message Markdown").with_separator_before(true),
            ],
            MenuTarget::Message { index, .. } => {
                let retryable = !self.snap.running
                    && self.snap.messages.get(..=index).is_some_and(|history| {
                        history.iter().any(|message| message.role == Role::User)
                    });
                vec![
                    item("message-text", "Copy Message Text").with_icon("copy"),
                    item("message-markdown", "Copy Message Markdown"),
                    item("message-quote", "Quote in Composer"),
                    item("message-retry", "Retry from Here")
                        .with_icon("refresh")
                        .with_enabled(retryable)
                        .with_separator_before(true),
                ]
            }
            MenuTarget::Composer => {
                let selection = !self.composer.selection().is_empty();
                let populated = !self.composer.text.is_empty();
                let primary = if cfg!(target_os = "macos") {
                    "Cmd"
                } else {
                    "Ctrl"
                };
                vec![
                    item("composer-cut", "Cut")
                        .with_shortcut(format!("{primary}+X"))
                        .with_enabled(selection),
                    item("composer-copy", "Copy")
                        .with_shortcut(format!("{primary}+C"))
                        .with_enabled(selection),
                    item("composer-paste", "Paste").with_shortcut(format!("{primary}+V")),
                    item("composer-select", "Select All")
                        .with_shortcut(format!("{primary}+A"))
                        .with_enabled(populated),
                    item("composer-open-file", "Add the Open File").with_separator_before(true),
                    item("composer-file", "Add a File\u{2026}"),
                    item("composer-clear", "Clear").with_enabled(populated).with_separator_before(true),
                ]
            }
        };
        self.menu_target.set(Some(target));
        entries
    }

    pub(super) fn run_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let Some(target) = self.menu_target.take() else {
            return false;
        };
        if !ctx.enabled {
            return false;
        }
        match target {
            MenuTarget::Message { chat, index } | MenuTarget::Code { chat, index, .. } => {
                if self.snap.selected_chat != Some(chat) {
                    return false;
                }
                let Some(message) = self.snap.messages.get(index) else {
                    return false;
                };
                match id {
                    "message-text" => ctx.copy_text(plain_message(message.role, &message.text)),
                    "message-markdown" => ctx.copy_text(message.text.clone()),
                    "message-quote" => {
                        let quote = plain_message(message.role, &message.text)
                            .lines()
                            .map(|line| format!("> {line}\n"))
                            .collect::<String>();
                        self.insert_prompt_fragment(quote, ctx);
                    }
                    "message-retry" if !self.snap.running => {
                        self.events.push(AgenticEvent::RetryFrom {
                            chat,
                            message: index,
                        });
                    }
                    "code-copy" | "code-insert" => {
                        let MenuTarget::Code { block, .. } = target else {
                            return false;
                        };
                        let Some(code) = self.code_at(index, block) else {
                            return false;
                        };
                        if id == "code-copy" {
                            ctx.copy_text(code);
                        } else {
                            self.insert_prompt_fragment(code, ctx);
                        }
                    }
                    _ => return false,
                }
            }
            MenuTarget::Composer => return self.edit_composer(id, ctx),
        }
        ctx.redraw();
        true
    }

    fn insert_prompt_fragment(&mut self, mut fragment: String, ctx: &mut EventCtx) {
        if self.composer.selection().is_empty()
            && self.composer.caret > 0
            && !self.composer.text[..self.composer.caret].ends_with('\n')
        {
            fragment.insert(0, '\n');
        }
        if !fragment.ends_with('\n') {
            fragment.push('\n');
        }
        self.paste_composer(&fragment);
        ctx.focus();
    }

    pub(super) fn code_at(&self, index: usize, block: usize) -> Option<String> {
        let message = self.snap.messages.get(index)?;
        match parse_markdown(&message.text).into_iter().nth(block)? {
            MdBlock::CodeBlock { code, .. } => Some(code),
            _ => None,
        }
    }

    pub(super) fn edit_composer(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        match id {
            "composer-cut" | "composer-copy" => {
                let selection = self.composer.selection();
                if selection.is_empty() {
                    return false;
                }
                ctx.copy_text(self.composer.text[selection].to_owned());
                if id == "composer-cut" {
                    self.composer.remove_selection();
                    self.composer_height = None;
                }
            }
            "composer-paste" => self.events.push(AgenticEvent::PasteComposer),
            "composer-select" => self.composer.select_all(),
            "composer-open-file" => self.events.push(AgenticEvent::AttachContext),
            "composer-file" => self.events.push(AgenticEvent::AttachFile),
            "composer-clear" => {
                self.composer.take();
                self.composer_height = None;
            }
            _ => return false,
        }
        self.focus = Some(Focus::Composer);
        ctx.focus();
        ctx.redraw();
        true
    }
}

fn plain_message(role: Role, text: &str) -> String {
    if role != Role::Agent {
        return text.to_owned();
    }
    let plain = |spans: Vec<InlineSpan>| spans.iter().map(InlineSpan::as_str).collect::<String>();
    parse_markdown(text)
        .into_iter()
        .map(|block| match block {
            MdBlock::Heading { spans, .. }
            | MdBlock::Paragraph(spans)
            | MdBlock::Blockquote(spans) => plain(spans),
            MdBlock::ListItem { marker, spans, .. } => format!("{marker} {}", plain(spans)),
            MdBlock::CodeBlock { code, .. } => code,
            MdBlock::Table { headers, rows } => std::iter::once(headers)
                .chain(rows)
                .map(|row| row.into_iter().map(plain).collect::<Vec<_>>().join("\t"))
                .collect::<Vec<_>>()
                .join("\n"),
            MdBlock::Rule => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}
