//! The view's side of the HIDL server (WP-3.9) and of the editor: what it asks, how it reads the answers, how a change
//! the person made goes to the server, and the small hooks the app calls (the caret, a save, the folders pictures are
//! in).
//!
//! The view holds no connection. The app asks it for the requests it wants made ([`DesignerView::take_service_requests`]),
//! makes them against the document's language server, and hands each answer back with
//! [`DesignerView::accept_service_reply`]. With no server a layout is only looked at.

use super::*;
use crate::designer::service;
use crate::designer::wire::{
    self, AssetInfo, Capabilities, EditReply, LayoutTree, PreviewTree, Swatches, WireError,
};

/// How long the layout has to rest before the server is asked about it again.
const REST_SECONDS: f32 = 0.35;
/// How long an edit waits for the server before it is given up.
const EDIT_TIMEOUT_SECONDS: f32 = 8.0;

impl DesignerView {
    /// Whether the document has a HIDL server to ask. The app says so each time it knows.
    pub fn set_service_available(&mut self, available: bool) {
        if !available && self.wire.drop_pending().is_some() {
            self.give_up("The HIDL server went away, the last change was not made.");
        }
        self.wire.set_available(available);
    }

    pub fn service_available(&self) -> bool {
        self.wire.is_available()
    }

    /// What the view has read from the server.
    pub fn service(&self) -> &ServiceModel {
        &self.wire
    }

    /// The folders of the workspace pictures can be in, besides the layout's own.
    pub fn set_workspace_roots(&mut self, roots: Vec<PathBuf>) {
        self.thumb_roots = roots;
    }

    /// Whether the selection follows the editor's caret and the caret follows the selection.
    pub fn set_follow_caret(&mut self, on: bool) {
        self.follow_caret = on;
    }

    pub fn follow_caret(&self) -> bool {
        self.follow_caret
    }

    /// A line for the status bar about the server: what it is doing for the designer.
    pub fn service_summary(&self) -> String {
        if !self.wire.is_available() {
            return String::new();
        }
        let mode = if self.session.is_read() {
            "layout read"
        } else {
            "reading the layout"
        };
        match self.wire.pending() {
            Some(_) => format!("HIDL: {mode}, making a change"),
            None => format!("HIDL: {mode}"),
        }
    }

    /* Saving */

    /// Notes that the layout was saved as it is.
    pub fn mark_saved(&mut self) {
        self.session.mark_saved();
    }

    /// Notes a save of the file when the text saved is the layout's code. Says whether it was.
    pub fn mark_saved_as(&mut self, text: &str) -> bool {
        self.session.mark_saved_as(text)
    }

    /// Whether the layout has changes that are not saved.
    pub fn is_modified(&self) -> bool {
        self.session.is_modified()
    }

    /* The caret */

    /// The editor's caret went to a line and a byte of it (0-based): selects the component the code there is in, by
    /// the server's tree, or by asking the server when that is of older code.
    pub fn caret_moved(&mut self, line: usize, byte_column: usize) {
        if !self.follow_caret
            || self.edit.is_some()
            || self.picker.is_some()
            || matches!(self.drag, Some(Drag::Frame(_)))
        {
            return;
        }
        let text = self.session.text();
        let Some(start) = line_start(text, line) else {
            return;
        };
        let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
        let mut offset = (start + byte_column).min(end);
        while offset > start && !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let position = wire::position_of(text, offset);
        if self.last_caret == Some(position) {
            return;
        }
        self.last_caret = Some(position);
        self.select_at(position);
    }

    fn select_at(&mut self, position: wire::WirePosition) {
        let current = self.wire.tree_is_current(self.session.code_revision());
        match current.then(|| self.wire.name_at(position)).flatten() {
            Some(name) => self.select_from_code(&name),
            None => self.wire.ask_node_at(position),
        }
    }

    /// Selects a component because of where the caret is, without telling the editor to go there.
    fn select_from_code(&mut self, name: &str) {
        if self.session.shape().find(name).is_none() {
            return;
        }
        if self.session.selection() != [name.to_owned()] {
            self.session.select(Some(name));
            self.inspector_scroll = 0.0;
        }
        self.announced = self.session.selection().to_vec();
    }

    /// Tells the app where the code of the selected component is, once for each change of the selection.
    pub(super) fn announce_selection(&mut self) {
        if self.session.selection() == self.announced.as_slice() {
            return;
        }
        self.announced = self.session.selection().to_vec();
        if !self.follow_caret {
            return;
        }
        let Some(name) = self.session.primary().map(|part| part.name.clone()) else {
            return;
        };
        let place = self.place_of(&name);
        if let Some((line, column)) = place {
            self.actions
                .push(DesignerAction::SelectionAt { line, column });
        }
    }

    /// Where a component is written: the line and the byte of it, 0-based.
    pub(super) fn place_of(&self, name: &str) -> Option<(usize, usize)> {
        let text = self.session.text();
        let offset = wire::offset_of(text, self.wire.position_of(name)?)?;
        let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
        Some((text[..offset].matches('\n').count(), offset - start))
    }

    /// What is written for a component, with everything in it.
    pub(super) fn code_of(&self, name: &str) -> Option<String> {
        if !self.wire.tree_is_current(self.session.code_revision()) {
            return None;
        }
        let (text, range) = (self.session.text(), self.wire.node(name)?.range?);
        let (start, end) = (
            wire::offset_of(text, range.start)?,
            wire::offset_of(text, range.end)?,
        );
        let line = &text[text[..start].rfind('\n').map_or(0, |at| at + 1)..];
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let mut lines = text.get(start..end)?.split('\n');
        let mut code = lines.next()?.to_owned();
        for line in lines {
            code.push('\n');
            code.push_str(line.strip_prefix(indent).unwrap_or(line.trim_start()));
        }
        Some(code)
    }

    /* Asking */

    /// What the view wants asked of the server now. Call it each tick; it holds back while the layout is being
    /// changed, and comes back with the questions about the new text when it rests.
    pub fn take_service_requests(&mut self) -> Vec<ServiceRequest> {
        let revision = self.session.code_revision();
        if self.revision_seen.0 != revision {
            self.revision_seen = (revision, Instant::now());
        }
        if let Some(since) = self.pending_since {
            if since.elapsed().as_secs_f32() > EDIT_TIMEOUT_SECONDS
                && self.wire.drop_pending().is_some()
            {
                self.give_up("The HIDL server didn't answer, the change was not made.");
            }
        }
        let resting = self.drag.is_none()
            && self.edit.is_none()
            && self.slider.is_none()
            && self.revision_seen.1.elapsed().as_secs_f32() >= REST_SECONDS;
        if self.wire.is_available() && (resting || !self.waiting.is_empty()) {
            self.wire.ask_context(revision);
        }

        let wanted: Vec<String> = std::mem::take(&mut *self.thumb_wanted.borrow_mut());
        for path in wanted {
            if !self.thumbs.get_mut().is_unknown(&path) {
                continue;
            }
            self.thumbs.get_mut().mark_pending(&path);
            if self.wire.is_available() {
                self.wire.ask_asset(&path, true);
            } else {
                self.read_asset_locally(&path);
            }
        }
        self.wire.take_requests()
    }

    fn read_asset_locally(&mut self, path: &str) {
        let roots = thumb::asset_roots(self.session.path(), &self.thumb_roots);
        let state = thumb::read_workspace_asset(path, &roots);
        self.thumbs.get_mut().set(path, state);
    }

    /// Wants a picture. Called while painting, so it only notes the path: [`Self::take_service_requests`] asks.
    pub(super) fn want_thumb(&self, path: &str) {
        if self.thumbs.borrow().is_unknown(path) {
            let mut wanted = self.thumb_wanted.borrow_mut();
            if !wanted.iter().any(|known| known == path) {
                wanted.push(path.to_owned());
            }
        }
    }

    /* Answers */

    /// Takes the server's answer to a request [`Self::take_service_requests`] gave. `stale` says the document changed
    /// since the request was sent, so what it says is about text that is gone.
    pub fn accept_service_reply(
        &mut self,
        request: &ServiceRequest,
        reply: Result<Value, WireError>,
        stale: bool,
    ) {
        match request {
            ServiceRequest::Edit { token, .. } => self.take_edit_reply(*token, reply, stale),
            ServiceRequest::Capabilities => {
                if let Some(capabilities) =
                    reply.ok().and_then(|value| Capabilities::from_json(&value))
                {
                    self.wire.accept_capabilities(capabilities);
                    self.send_next();
                }
            }
            ServiceRequest::LayoutTree { .. } => {
                if let (false, Some(tree)) = (
                    stale,
                    reply.ok().and_then(|value| LayoutTree::from_json(&value)),
                ) {
                    self.take_tree(tree);
                }
            }
            ServiceRequest::NodeAt { .. } => {
                if stale || !self.wire.tree_is_current(self.session.code_revision()) {
                    return;
                }
                let name = reply
                    .ok()
                    .and_then(|value| value.get("node").and_then(Value::as_str).map(str::to_owned))
                    .and_then(|id| self.wire.ids().name_of(&id).map(str::to_owned));
                if let Some(name) = name {
                    self.select_from_code(&name);
                }
            }
            ServiceRequest::Preview => {
                if let (false, Some(preview)) = (
                    stale,
                    reply.ok().and_then(|value| PreviewTree::from_json(&value)),
                ) {
                    self.wire
                        .accept_preview(preview, self.session.code_revision());
                }
            }
            ServiceRequest::Swatches => {
                if let Some(swatches) = reply.ok().and_then(|value| Swatches::from_json(&value)) {
                    self.wire.accept_swatches(swatches);
                }
            }
            ServiceRequest::AssetThumbnail { path, inline } => {
                self.take_asset(path, *inline, reply)
            }
        }
    }

    /// Takes the layout tree the host has already read (from the server's typed answer, with `stale` as for
    /// [`Self::accept_service_reply`]).
    pub fn accept_service_tree(&mut self, tree: LayoutTree, stale: bool) {
        if !stale {
            self.take_tree(tree);
        }
    }

    fn take_tree(&mut self, tree: LayoutTree) {
        if tree.is_layout {
            let (shape, _) = service::shape_from_tree(&tree);
            self.session.adopt_shape(shape, tree.has_errors);
        }
        let revision = self.session.code_revision();
        self.wire.accept_tree(tree, revision);
        if let Some(name) = self
            .made
            .take()
            .and_then(|id| self.wire.ids().name_of(&id).map(str::to_owned))
        {
            self.session.select(Some(&name));
        }
        self.send_next();
        // The caret may have been waiting for this
        if let Some(position) = self.last_caret {
            if let Some(name) = self.wire.name_at(position) {
                if self.follow_caret {
                    self.select_from_code(&name);
                }
            }
        }
    }

    fn take_asset(&mut self, path: &str, inline: bool, reply: Result<Value, WireError>) {
        let info = reply.ok().and_then(|value| AssetInfo::from_json(&value));
        let Some(info) = info else {
            // No server answer: the workspace's own folders
            self.read_asset_locally(path);
            return;
        };
        let wants = self.thumbs.get_mut().wants_pixels(path, &info);
        self.thumbs.get_mut().accept(&info);
        if wants && !inline {
            self.wire.ask_asset(path, true);
        } else if wants || !info.exists {
            self.read_asset_locally_if_better(path);
        }
    }

    /// The workspace's own folders for a picture the server couldn't show, when they can.
    fn read_asset_locally_if_better(&mut self, path: &str) {
        let roots = thumb::asset_roots(self.session.path(), &self.thumb_roots);
        let state = thumb::read_workspace_asset(path, &roots);
        if matches!(state, ThumbState::Ready(_)) {
            self.thumbs.get_mut().set(path, state);
        }
    }

    fn take_edit_reply(&mut self, token: u64, reply: Result<Value, WireError>, stale: bool) {
        let Some(pending) = self.wire.finish_edit(token) else {
            return;
        };
        self.pending_since = None;
        if stale || pending.revision != self.session.code_revision() {
            self.give_up(
                "The layout changed while the server was making that change. It was not made.",
            );
            return;
        }
        let done = match reply {
            Ok(value) => EditReply::from_json(&value),
            Err(error) => {
                self.give_up(&error.message);
                return;
            }
        };
        let text = done.map(|done| (wire::apply_edits(self.session.text(), &done.edits), done));
        let Some((Ok(text), done)) = text else {
            self.give_up("The HIDL server's answer can't be read, the change was not made.");
            return;
        };
        if !done.changed || done.edits.is_empty() {
            self.send_next();
            return;
        }
        let before = self.session.revision();
        let select = self.selection_after(&pending.change);
        if matches!(pending.change, Change::Paste { .. }) {
            self.made = done.nodes.into_iter().next().flatten();
        }
        let gesture = match &pending.change {
            Change::Set { gesture, .. } => *gesture,
            _ => None,
        };
        self.session
            .adopt_edit(&text, &pending.change.label(), select, gesture);
        self.finish(before);
    }

    /// What is selected after a change the server made.
    fn selection_after(&self, change: &Change) -> Option<Vec<String>> {
        match change {
            Change::Add { name, .. } | Change::Group { name, .. } => Some(vec![name.clone()]),
            Change::Rename { from, to } => Some(
                self.session
                    .selection()
                    .iter()
                    .map(|name| {
                        if name == from {
                            to.clone()
                        } else {
                            name.clone()
                        }
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    /* Changes */

    /// Has the server make a change the person asked for, after those it was asked for before. Says whether it was
    /// asked; the reason why not is on the status line.
    pub(super) fn change(&mut self, change: Change) -> bool {
        if !self.wire.is_available() {
            self.say(
                "A layout is changed by the HIDL server, and there is none for this file.",
                true,
            );
            return false;
        }
        if !self.wire.edits() {
            self.say("This HIDL server doesn't change layouts.", true);
            return false;
        }
        // Steps of the same value that weren't sent are one step
        if let (
            Change::Set { owner, key, .. },
            Some(Change::Set {
                owner: last,
                key: same,
                ..
            }),
        ) = (&change, self.waiting.back())
        {
            if owner == last && key == same {
                self.waiting.pop_back();
            }
        }
        self.waiting.push_back(change);
        self.send_next()
    }

    /// Sends the next change when the server can take one. Says whether nothing was wrong with it.
    fn send_next(&mut self) -> bool {
        let revision = self.session.code_revision();
        if self.waiting.is_empty() || !self.wire.can_edit(revision) {
            return true;
        }
        if self.session.is_broken() {
            self.give_up(
                "The code has errors. Fix them in the code first, then the designer can change it.",
            );
            return false;
        }
        let Some((change, tree)) = self.waiting.pop_front().zip(self.wire.tree()) else {
            return true;
        };
        let operations = service::operations_for(&change, tree, self.wire.ids());
        let sent = operations.and_then(|operations| match operations.is_empty() {
            true => Ok(false),
            false => self
                .wire
                .begin_edit(change, operations, revision)
                .map(|_| true),
        });
        match sent {
            Ok(true) => self.pending_since = Some(Instant::now()),
            Ok(false) => return self.send_next(),
            Err(why) => {
                self.give_up(&why);
                return false;
            }
        }
        true
    }

    /// Lets go of the changes that wait for the server, with the reason on the status line.
    fn give_up(&mut self, why: &str) {
        self.pending_since = None;
        self.waiting.clear();
        self.say(why, true);
    }

    /// The value a property has when the changes on their way are made, if one of them sets it.
    pub(super) fn coming(&self, name: &str, property: &str) -> Option<&WireValue> {
        let pending = self.wire.pending().map(|pending| &pending.change);
        self.waiting
            .iter()
            .rev()
            .chain(pending)
            .find_map(|change| match change {
                Change::Set {
                    owner, key, value, ..
                } if owner == name && key == property => Some(value),
                _ => None,
            })
    }

    /// A line for the status bar, and the banner, in the view and for the app.
    pub(super) fn say(&mut self, text: &str, is_error: bool) {
        let notice = Notice {
            text: text.to_owned(),
            is_error,
        };
        self.status = Some(notice.clone());
        self.actions.push(DesignerAction::Status(notice));
    }

    /* What is known of a property */

    /// What the server typed a property as, while its tree is about the text the designer has.
    pub(super) fn current_typed(&self, name: &str, key: &str) -> Option<&WireValue> {
        if !self.wire.tree_is_current(self.session.code_revision()) {
            return None;
        }
        self.wire
            .node(name)?
            .property(key)
            .map(|property| &property.value)
    }
}

/// Where a line starts in a text, 0-based.
fn line_start(text: &str, line: usize) -> Option<usize> {
    let mut start = 0usize;
    for _ in 0..line {
        start += text[start..].find('\n')? + 1;
    }
    Some(start)
}
