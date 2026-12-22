//! The view's side of the HIDL server (WP-3.9) and of the editor: what it asks, how it reads the answers, how a change
//! the person made goes to the server or, failing that, to the local rewrite, and the small hooks the app calls (the
//! caret, a save, the folders pictures are in).
//!
//! The view holds no connection. The app asks it for the requests it wants made ([`DesignerView::take_service_requests`]),
//! makes them against the document's language server, and hands each answer back with
//! [`DesignerView::accept_service_reply`]. A view with no server behaves as it always did.

use super::*;
use crate::designer::service::{self, PendingEdit};
use crate::designer::wire::{
    self, AssetInfo, Capabilities, EditReply, LayoutTree, PreviewTree, Swatches, WireError,
};

/// How long the layout has to rest before the server is asked about it again.
const REST_SECONDS: f32 = 0.35;
/// How long an edit waits for the server before the change is made some other way.
const EDIT_TIMEOUT_SECONDS: f32 = 8.0;

impl DesignerView {
    /// Whether the document has a HIDL server to ask. The app says so each time it knows.
    pub fn set_service_available(&mut self, available: bool) {
        if self.wire.is_available() != available {
            self.edit_refused = false;
        }
        if !available {
            if let Some(PendingEdit { change, .. }) = self.wire.drop_pending() {
                self.pending_since = None;
                self.make_without_server(&change);
            }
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
        let mode = if self.session.is_service_model() {
            "layout read from the server"
        } else {
            "server connected"
        };
        match self.wire.pending() {
            Some(_) => format!("HIDL: {mode}, making a change"),
            None => format!("HIDL: {mode}"),
        }
    }

    /* Saving */

    /// Notes that the layout was saved as it is.
    pub fn mark_saved(&mut self) {
        let before = self.session.revision();
        self.session.mark_saved();
        self.wire.retarget(before, self.session.revision());
    }

    /// Notes a save of the file when the text saved is the layout's code. Says whether it was.
    pub fn mark_saved_as(&mut self, text: &str) -> bool {
        let before = self.session.revision();
        let was = self.session.mark_saved_as(text);
        self.wire.retarget(before, self.session.revision());
        was
    }

    /// Whether the layout has changes that are not saved.
    pub fn is_modified(&self) -> bool {
        self.session.is_modified()
    }

    /* The caret */

    /// The editor's caret went to a line and a byte of it (0-based): selects the component the code there is in. The
    /// designer's own reading answers when it can, then the server's tree, and the server is asked where neither knows.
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
        self.select_at(offset, position);
    }

    fn select_at(&mut self, offset: usize, position: wire::WirePosition) {
        let revision = self.session.revision();
        let mut name = if self.session.is_service_model() {
            None
        } else {
            self.session.part_at_offset(offset)
        };
        if name.is_none() && self.wire.tree_is_current(revision) {
            name = self.wire.name_at(position);
        }
        match name {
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
        let place = if self.session.is_service_model() {
            self.wire
                .position_of(&name)
                .and_then(|position| wire::offset_of(self.session.text(), position))
                .map(|offset| {
                    let text = self.session.text();
                    let line = text[..offset].matches('\n').count();
                    let column = offset - text[..offset].rfind('\n').map_or(0, |at| at + 1);
                    (line, column)
                })
        } else {
            self.session.declaration_position(&name)
        };
        if let Some((line, column)) = place {
            self.actions
                .push(DesignerAction::SelectionAt { line, column });
        }
    }

    /* Asking */

    /// What the view wants asked of the server now. Call it each tick; it holds back while the layout is being
    /// changed, and comes back with the questions about the new text when it rests.
    pub fn take_service_requests(&mut self) -> Vec<ServiceRequest> {
        let revision = self.session.revision();
        if self.revision_seen.0 != revision {
            self.revision_seen = (revision, Instant::now());
        }
        if let Some(since) = self.pending_since {
            if since.elapsed().as_secs_f32() > EDIT_TIMEOUT_SECONDS {
                self.pending_since = None;
                if let Some(PendingEdit { change, .. }) = self.wire.drop_pending() {
                    self.edit_refused = true;
                    self.make_without_server(&change);
                }
            }
        }
        let resting = self.drag.is_none()
            && self.edit.is_none()
            && self.slider.is_none()
            && self.revision_seen.1.elapsed().as_secs_f32() >= REST_SECONDS;
        if self.wire.is_available() && resting {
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
                if stale || !self.wire.tree_is_current(self.session.revision()) {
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
                    self.wire.accept_preview(preview, self.session.revision());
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
        // Code the designer's own reading finds nothing in, in the language of the server: the server's tree is the layout
        if tree.is_layout
            && !tree.nodes.is_empty()
            && (self.session.is_service_model() || self.session.shape().parts.is_empty())
        {
            let (shape, _) = service::shape_from_tree(&tree);
            self.session.adopt_service_shape(shape, tree.has_errors);
        }
        let revision = self.session.revision();
        let source = self.session.source();
        self.wire
            .accept_tree(tree, revision, self.session.shape(), source);
        self.wire.mark_asked(revision);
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
        let current = !stale && pending.revision == self.session.revision();
        match reply {
            Ok(value) => {
                let Some(done) = EditReply::from_json(&value) else {
                    self.make_without_server(&pending.change);
                    return;
                };
                if !current {
                    self.say("The layout changed while the server was making that change. It was not made.", true);
                    return;
                }
                if !done.changed || done.edits.is_empty() {
                    return;
                }
                let text = match wire::apply_edits(self.session.text(), &done.edits) {
                    Ok(text) => text,
                    Err(_) => {
                        self.make_without_server(&pending.change);
                        return;
                    }
                };
                let before = self.session.revision();
                let select = self.selection_after(&pending.change);
                let adopted = self
                    .session
                    .adopt_edit(&text, &pending.change.label(), select);
                self.finish(before);
                if adopted.is_err() {
                    // The designer reads the code differently and refused it: its own rewrite makes the change
                    self.make_without_server(&pending.change);
                }
            }
            Err(error) => {
                if error.is_verdict() {
                    self.say(&error.message, true);
                    return;
                }
                if matches!(
                    error.kind,
                    wire::WireErrorKind::Unsupported | wire::WireErrorKind::NoSession
                ) {
                    self.edit_refused = true;
                }
                if !current {
                    self.say("The layout changed while the server was making that change. It was not made.", true);
                    return;
                }
                self.make_without_server(&pending.change);
            }
        }
    }

    /// What is selected after a change the server made.
    fn selection_after(&self, change: &Change) -> Option<Vec<String>> {
        match change {
            Change::Add { name, .. } => Some(vec![name.clone()]),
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

    /// Makes a change the person asked for: by the server when it can take it, by the local rewrite when it can't, and
    /// with the reason on the status line when neither can. Says whether it was made or sent.
    pub(super) fn change(&mut self, change: Change) -> bool {
        if self.try_server(&change) {
            return true;
        }
        self.make_without_server(&change)
    }

    /// Sends a change to the server. Says whether it went (a change that can't, or that the server isn't there for,
    /// stays to be made by the local rewrite).
    pub(super) fn try_server(&mut self, change: &Change) -> bool {
        // A run of small steps (typing, a slider) is the local rewrite's: one step of the history for the whole run
        if matches!(
            change,
            Change::Set {
                gesture: Some(_),
                ..
            }
        ) {
            return false;
        }
        let revision = self.session.revision();
        if self.edit_refused || !self.wire.can_edit(revision) {
            return false;
        }
        let operations = match self.wire.tree() {
            Some(tree) => match service::operations_for(change, tree, self.wire.ids()) {
                Ok(operations) if !operations.is_empty() => operations,
                _ => return false,
            },
            None => return false,
        };
        match self.wire.begin_edit(change.clone(), operations, revision) {
            Ok(_) => {
                self.pending_since = Some(Instant::now());
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn make_without_server(&mut self, change: &Change) -> bool {
        let before = self.session.revision();
        let result = self.apply_local(change);
        self.finish(before);
        match result {
            Ok(()) => true,
            Err(why) => {
                self.say(&why, true);
                false
            }
        }
    }

    fn apply_local(&mut self, change: &Change) -> Result<(), String> {
        if self.session.is_service_model() {
            return Err("This layout is read from the HIDL server, and the server could not make that change.".to_owned());
        }
        match change {
            Change::Set {
                owner,
                key,
                value,
                gesture,
            } => self
                .session
                .set_property(owner, key, &inspector::wire_to_local(value), *gesture),
            Change::SetMany {
                owner,
                values,
                label,
            } => {
                let written: Vec<(String, String)> = values
                    .iter()
                    .map(|(key, value)| (key.clone(), inspector::wire_to_local(value)))
                    .collect();
                self.session.set_properties(owner, &written, label)
            }
            Change::SetEach { edits, label } => {
                let written: Vec<(String, Vec<(String, String)>)> = edits
                    .iter()
                    .map(|(owner, values)| {
                        (
                            owner.clone(),
                            values
                                .iter()
                                .map(|(key, value)| (key.clone(), inspector::wire_to_local(value)))
                                .collect(),
                        )
                    })
                    .collect();
                self.session.set_properties_of(&written, label)
            }
            Change::Clear { owner, key } => self.session.clear_property(owner, key),
            Change::Rename { from, to } => self.session.rename(from, to),
            Change::Add {
                kind,
                parent,
                index,
                ..
            } => self
                .session
                .add_component(kind, parent.as_deref(), *index)
                .map(|_| ()),
            Change::Delete { names } => {
                if names.as_slice() == self.session.selection() {
                    self.session.delete_selected()
                } else {
                    for name in names {
                        self.session.delete_component(name)?;
                    }
                    Ok(())
                }
            }
            Change::Move {
                name,
                parent,
                index,
            } => self.session.move_component(name, parent.as_deref(), *index),
            Change::SetStyle { .. } => Err(
                "A style can only be set through the HIDL server, which isn't answering."
                    .to_owned(),
            ),
        }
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
        if !self.wire.tree_is_current(self.session.revision()) {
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
