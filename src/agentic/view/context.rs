use super::{
    AgenticEvent, AgenticView, ContextMenuEntry, Event, EventCtx, FONT_PX, Field, Focus, Hit,
    InlineSpan, InputEvent, Key, MdBlock, MenuTarget, MouseButton, Paint, Phase, Rect, RenameChat,
    Role, Vec2, parse_markdown, text_at, text_semibold,
};

impl AgenticView {
    pub(super) fn hover_tooltip(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if !bounds.contains(point) || self.drag.is_some() {
            return None;
        }
        let hit = self.hit_at(point)?;
        let label = match hit {
            Hit::NewChat | Hit::FleetPlus => "New chat",
            Hit::FleetToggle if self.snap.fleet_visible => "Hide Agents sidebar",
            Hit::FleetToggle => "Show Agents sidebar",
            Hit::FleetGrip => "Resize Agents sidebar (double-click to reset)",
            Hit::ComposerGrip => "Resize composer",
            Hit::SystemsLink | Hit::SystemsHeader => "Agent systems and Local AI",
            Hit::Filter => "Filter chats",
            Hit::ClearFilter => "Clear filter",
            Hit::Chat(id) => {
                let chat = self.snap.chats.iter().find(|chat| chat.id == id)?;
                let title = chat.full_title.as_deref().unwrap_or(&chat.title);
                return Some(if title.is_empty() {
                    "New chat".into()
                } else {
                    title.to_owned()
                });
            }
            Hit::CloseChat(_) => "Delete chat",
            Hit::Tab(stage) => return Some(format!("{} ({})", stage.label(), stage.shortcut())),
            Hit::ProviderPicker => "Select agent provider",
            Hit::ProviderOption(index) | Hit::ProviderRow(index) => {
                let provider = self.snap.providers.get(index)?;
                return Some(format!("{} · {}", provider.title, provider.status));
            }
            Hit::History => "Recent chats",
            Hit::RecentChat(id) => {
                return self
                    .snap
                    .recent_chats
                    .iter()
                    .find_map(|(chat, title)| (*chat == id).then(|| title.clone()));
            }
            Hit::Starter(starter) => starter.label(),
            Hit::Attach => "Attach file",
            Hit::AttachContext => "Add context from the active file",
            Hit::Settings => "Agent settings",
            Hit::ModelPill => return Some(format!("Select model · {}", self.snap.model_label)),
            Hit::EffortPill => {
                return Some(format!("Reasoning effort · {}", self.snap.effort_label));
            }
            Hit::ModePill => {
                return Some(format!("Execution permissions · {}", self.pill_labels()[2]));
            }
            Hit::Send if self.snap.running => "Stop generation (Esc)",
            Hit::Send => "Send message (Enter)",
            Hit::CopyCode(..) => "Copy code",
            Hit::CopyMessage(_) => "Copy message Markdown",
            Hit::CopyLast => "Copy last answer",
            Hit::Retry => "Retry last prompt",
            Hit::OpenChangesStage => "View changes",
            Hit::ToggleTool(index) if self.expanded_tools.contains(&index) => {
                "Collapse tool output"
            }
            Hit::ToggleTool(_) => "Expand tool output",
            Hit::ToggleChangeExpand(_) => "Toggle full diff",
            Hit::OpenChange(_) => "Open changed file",
            Hit::AcceptChange(_) => "Keep change",
            Hit::RejectChange(_) => "Revert change",
            Hit::InboxRow(_) => "Open chat",
            Hit::Harness => "View harness calls",
            Hit::AgentData => "Open Agent data",
            Hit::DismissDiagnostics => "Close diagnostics",
            Hit::RenameSave => "Save chat name",
            Hit::RenameCancel => "Cancel rename",
            Hit::MenuOption(menu, index) => {
                use super::ComposerMenu;
                return match menu {
                    ComposerMenu::Model => self
                        .snap
                        .model_options
                        .get(index)
                        .map(|(_, name)| name.clone()),
                    ComposerMenu::Effort => self.snap.effort_options.get(index).cloned(),
                    ComposerMenu::Mode => super::PermissionMode::ALL
                        .get(index)
                        .map(|mode| mode.label().to_owned()),
                };
            }
            Hit::Composer | Hit::RenameInput => return None,
        };
        Some(label.to_owned())
    }

    pub(super) fn menu_entries(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.menu_target.set(None);
        if !bounds.contains(point)
            || self.rename.is_some()
            || self.snap.diagnostics.is_some()
            || self.picker_open
            || self.history_open
            || self.open_menu.is_some()
            || self.systems_popover_open
        {
            return Vec::new();
        }
        let target = match self.hit_at(point) {
            Some(Hit::Chat(chat) | Hit::CloseChat(chat)) => Some(MenuTarget::Chat(chat)),
            Some(Hit::Composer) => Some(MenuTarget::Composer),
            Some(Hit::ComposerGrip | Hit::FleetGrip) => None,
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
            MenuTarget::Chat(id) => {
                let Some(chat) = self.snap.chats.iter().find(|chat| chat.id == id) else {
                    return Vec::new();
                };
                vec![
                    item("chat-new", "New Chat").with_icon("add"),
                    item("chat-rename", "Rename Chat").with_icon("edit"),
                    item("chat-duplicate", "Duplicate Chat").with_icon("copy"),
                    item("chat-transcript", "Copy Transcript as Markdown")
                        .with_enabled(chat.has_messages),
                    item("chat-clear", "Clear Chat Messages")
                        .with_enabled(chat.has_messages && !chat.running)
                        .with_separator_before(true),
                    item("chat-delete", "Delete Chat")
                        .with_icon("trash")
                        .with_danger(true),
                ]
            }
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
                    item("composer-clear", "Clear Composer")
                        .with_enabled(populated)
                        .with_separator_before(true),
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
            MenuTarget::Chat(chat) => {
                let Some(row) = self.snap.chats.iter().find(|row| row.id == chat) else {
                    return false;
                };
                let action = match id {
                    "chat-new" => AgenticEvent::NewChat,
                    "chat-rename" => {
                        let mut field = Field {
                            text: row.title.clone(),
                            ..Field::default()
                        };
                        field.select_all();
                        self.rename = Some(RenameChat { id: chat, field });
                        ctx.focus();
                        ctx.redraw();
                        return true;
                    }
                    "chat-duplicate" => AgenticEvent::DuplicateChat(chat),
                    "chat-transcript" if row.has_messages => AgenticEvent::CopyTranscript(chat),
                    "chat-clear" if row.has_messages && !row.running => {
                        AgenticEvent::ClearChat(chat)
                    }
                    "chat-delete" => AgenticEvent::CloseChat(chat),
                    _ => return false,
                };
                self.events.push(action);
            }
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
                    self.composer_manual_height = None;
                }
            }
            "composer-paste" => self.events.push(AgenticEvent::PasteComposer),
            "composer-select" => self.composer.select_all(),
            "composer-clear" => {
                self.composer.take();
                self.composer_manual_height = None;
            }
            _ => return false,
        }
        self.focus = Some(Focus::Composer);
        ctx.focus();
        ctx.redraw();
        true
    }

    pub(super) fn finish_rename(&mut self, save: bool) {
        if save {
            let Some(rename) = &self.rename else { return };
            let title = rename.field.text.trim();
            if title.is_empty() {
                return;
            }
            self.events
                .push(AgenticEvent::RenameChat(rename.id, title.to_owned()));
        }
        self.rename = None;
    }

    pub(super) fn rename_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let Some(rename) = self.rename.as_mut() else {
            return false;
        };
        match &event.event {
            InputEvent::Key {
                key, down: true, ..
            } => match key {
                Key::Enter | Key::KeypadEnter => self.finish_rename(true),
                Key::Escape => self.finish_rename(false),
                Key::A if event.modifiers.primary() => rename.field.select_all(),
                Key::Backspace => rename.field.back(),
                Key::Delete => rename.field.delete(),
                Key::Left => rename.field.left(event.modifiers.shift),
                Key::Right => rename.field.right(event.modifiers.shift),
                Key::Home => rename.field.home(event.modifiers.shift),
                Key::End => rename.field.end(event.modifiers.shift),
                _ => return false,
            },
            InputEvent::Text(text) | InputEvent::Paste(text) => rename.field.insert(text, false),
            InputEvent::Pointer(pointer)
                if pointer.phase == Phase::Down && pointer.button == MouseButton::Left =>
            {
                match self.hit_at(pointer.position) {
                    Some(Hit::RenameSave) => self.finish_rename(true),
                    Some(Hit::RenameCancel) => self.finish_rename(false),
                    Some(Hit::RenameInput) => {
                        ctx.focus();
                        if let Some(rename) = self.rename.as_mut() {
                            rename.field.set_caret(rename.field.text.len(), false);
                        }
                    }
                    _ => {}
                }
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => {
                self.update_pointer(ctx, pointer.position);
                return true;
            }
            InputEvent::Scroll(_) | InputEvent::Pointer(_) => {}
            _ => return false,
        }
        ctx.consume();
        ctx.redraw();
        true
    }

    pub(super) fn paint_rename(&self, ctx: &mut Paint<'_>) {
        let Some(rename) = &self.rename else { return };
        let theme = *ctx.theme;
        let width = (ctx.bounds.width - 24.0).clamp(120.0, 360.0);
        let center = ctx.bounds.center();
        let card = Rect::new(center.x - width / 2.0, center.y - 67.0, width, 134.0);
        ctx.canvas
            .fill_rect(ctx.bounds, super::Color::BLACK.with_alpha(0.35));
        ctx.canvas.rounded_rect(card, 10.0, theme.elevated);
        ctx.canvas
            .stroke_rect(card, 10.0, 1.0, theme.hairline_strong());
        text_semibold(
            ctx,
            "Rename chat",
            card.x + 14.0,
            card.y + 12.0,
            14.0,
            theme.text,
        );
        let input = Rect::new(card.x + 14.0, card.y + 39.0, card.width - 28.0, 32.0);
        ctx.canvas.rounded_rect(input, 5.0, theme.sunken());
        ctx.canvas.stroke_rect(input, 5.0, 1.0, theme.accent);
        let text_area = Rect::new(input.x + 8.0, input.y + 6.0, input.width - 16.0, 21.0);
        let caret = ctx
            .font
            .offset_of(&rename.field.text, rename.field.caret, FONT_PX);
        let origin = text_area.x - (caret - text_area.width + 2.0).max(0.0);
        ctx.canvas.clipped(text_area, |canvas| {
            let selection = rename.field.selection();
            if !selection.is_empty() {
                let start = ctx
                    .font
                    .offset_of(&rename.field.text, selection.start, FONT_PX);
                let end = ctx
                    .font
                    .offset_of(&rename.field.text, selection.end, FONT_PX);
                canvas.fill_rect(
                    Rect::new(
                        origin + start.min(end),
                        text_area.y,
                        (end - start).abs(),
                        19.0,
                    ),
                    theme.accent.with_alpha(0.3),
                );
            }
            canvas.text(
                ctx.font,
                &rename.field.text,
                Vec2::new(origin, text_area.y),
                FONT_PX,
                theme.text,
            );
            if ctx.focused {
                canvas.fill_rect(
                    Rect::new(origin + caret, text_area.y, 1.5, 17.0),
                    theme.accent,
                );
            }
        });
        let save = Rect::new(card.right() - 78.0, card.bottom() - 44.0, 64.0, 28.0);
        let cancel = Rect::new(save.x - 76.0, save.y, 68.0, save.height);
        for (rect, hit, label) in [
            (cancel, Hit::RenameCancel, "Cancel"),
            (save, Hit::RenameSave, "Save"),
        ] {
            let active = hit == Hit::RenameSave && !rename.field.text.trim().is_empty();
            let shade = if active { theme.accent } else { theme.surface };
            ctx.canvas.rounded_rect(
                rect,
                5.0,
                shade.lerp(theme.hover, self.interaction(hit) * 0.35),
            );
            let width = ctx.font.measure(label, FONT_PX).x;
            let ink = if active {
                super::on_accent_fg(&theme)
            } else {
                theme.text
            };
            text_at(
                ctx,
                label,
                rect.center().x - width * 0.5,
                rect.y + 5.0,
                FONT_PX,
                ink,
            );
        }
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        hits.extend([
            (input, Hit::RenameInput),
            (cancel, Hit::RenameCancel),
            (save, Hit::RenameSave),
        ]);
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
