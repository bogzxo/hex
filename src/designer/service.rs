//! The designer's side of the HIDL server's Hex protocol (WP-3.9): what it asks the server, what it keeps of the
//! answers, and how a change the person made becomes `hidl/designerEdit` operations.
//!
//! There is no connection here. The model queues [`ServiceRequest`]s; the host (`app/designer.rs`) sends them, with
//! the document's URI and the version the server has it at, and hands every answer back to the view, which reads it
//! into this model. So the designer works the same with no server, an old one, or one that refuses: a change that the
//! server can't take is made by the local rewrite (see [`Change`]).
//!
//! Components are the designer's by name and the server's by id (an index path such as `0.1.2`, good for one version
//! of the document). [`IdMap`] is the two views of one tree. For a layout the local reading can't see at all (code in
//! the language of the server), [`shape_from_tree`] makes the shape out of the server's tree, and [`ModelSource`]
//! says the server is the only way to change it.

use serde_json::Value;

use super::shape::{LayoutPart, LayoutShape, PARENT, is_valid_name, sanitize_name};
use super::wire::{
    self, Capabilities, LayoutTree, PreviewTree, Swatches, WireNode, WireOp, WirePosition, WirePreviewNode, WireValue,
};

/// Where the designer's components come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModelSource {
    /// Read out of the code by the designer, edited by the local rewrite.
    #[default]
    Local,
    /// Made from the server's tree, edited only through the server.
    Service,
}

/// A request for the host to make.
#[derive(Clone, Debug, PartialEq)]
pub enum ServiceRequest {
    Capabilities,
    LayoutTree { at: Option<WirePosition> },
    NodeAt { at: WirePosition },
    Preview,
    Swatches,
    AssetThumbnail { path: String, inline: bool },
    Edit { token: u64, operations: Vec<WireOp> },
}

/// Which request an answer is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    Capabilities,
    LayoutTree,
    NodeAt,
    Preview,
    Swatches,
    AssetThumbnail,
    Edit,
}

impl ServiceRequest {
    pub fn kind(&self) -> ServiceKind {
        match self {
            Self::Capabilities => ServiceKind::Capabilities,
            Self::LayoutTree { .. } => ServiceKind::LayoutTree,
            Self::NodeAt { .. } => ServiceKind::NodeAt,
            Self::Preview => ServiceKind::Preview,
            Self::Swatches => ServiceKind::Swatches,
            Self::AssetThumbnail { .. } => ServiceKind::AssetThumbnail,
            Self::Edit { .. } => ServiceKind::Edit,
        }
    }

    pub fn method(&self) -> &'static str {
        self.kind().method()
    }

    /// The parameters of the request for the document at `uri`. `version` is the version the server has the document
    /// at, which an edit has to name.
    pub fn params(&self, uri: &str, version: Option<i64>) -> Result<Value, String> {
        Ok(match self {
            Self::Capabilities => Value::Null,
            Self::LayoutTree { at } => wire::layout_tree_params(uri, *at),
            Self::NodeAt { at } => wire::node_at_params(uri, *at),
            Self::Preview => wire::preview_params(uri, None, true),
            Self::Swatches => wire::document_params(uri),
            Self::AssetThumbnail { path, inline } => wire::asset_thumbnail_params(path, Some(uri), *inline, None),
            Self::Edit { operations, .. } => {
                let version = version.ok_or("the server hasn't got this document open")?;
                wire::designer_edit_params(uri, version, operations)
            }
        })
    }
}

impl ServiceKind {
    pub fn method(self) -> &'static str {
        match self {
            Self::Capabilities => wire::CAPABILITIES_REQUEST,
            Self::LayoutTree => wire::LAYOUT_TREE_REQUEST,
            Self::NodeAt => wire::NODE_AT_REQUEST,
            Self::Preview => wire::PREVIEW_REQUEST,
            Self::Swatches => wire::SWATCHES_REQUEST,
            Self::AssetThumbnail => wire::ASSET_THUMBNAIL_REQUEST,
            Self::Edit => wire::DESIGNER_EDIT_REQUEST,
        }
    }

    /// The kind a method name is the request of.
    pub fn of_method(method: &str) -> Option<Self> {
        [
            Self::Capabilities,
            Self::LayoutTree,
            Self::NodeAt,
            Self::Preview,
            Self::Swatches,
            Self::AssetThumbnail,
            Self::Edit,
        ]
        .into_iter()
        .find(|kind| kind.method() == method)
    }
}

/* Names and ids */

/// The components of a tree by the name the designer has for them and the id the server has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdMap {
    pairs: Vec<(String, String)>,
}

impl IdMap {
    pub fn id_of(&self, name: &str) -> Option<&str> {
        self.pairs.iter().find(|(known, _)| known == name).map(|(_, id)| id.as_str())
    }

    pub fn name_of(&self, id: &str) -> Option<&str> {
        self.pairs.iter().find(|(_, known)| known == id).map(|(name, _)| name.as_str())
    }

    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }
}

/// The ids of a tree for the names a shape has, matched by name where the server has one and by place otherwise: the
/// layout the designer read and the tree the server read are of the same text, so the n-th declared component of a
/// kind is the n-th of that kind in the tree.
pub fn map_local(shape: &LayoutShape, tree: &LayoutTree) -> IdMap {
    let mut map = IdMap::default();
    let nodes = tree.walk();
    for (node, _) in &nodes {
        if let Some(name) = node.name.as_deref() {
            if shape.find(name).is_some() && map.id_of(name).is_none() {
                map.pairs.push((name.to_owned(), node.id.clone()));
            }
        }
    }
    // What the server has no name for: by order among the unnamed of the same kind
    for part in &shape.parts {
        if map.id_of(&part.name).is_some() {
            continue;
        }
        let nth = shape.parts.iter().take_while(|other| other.name != part.name).filter(|other| other.kind == part.kind && map.id_of(&other.name).is_none()).count();
        let unnamed = nodes
            .iter()
            .map(|(node, _)| *node)
            .filter(|node| node.name.is_none() && squash_kind(&node.kind) == squash_kind(&part.kind) && map.name_of(&node.id).is_none())
            .nth(nth);
        if let Some(node) = unnamed {
            map.pairs.push((part.name.clone(), node.id.clone()));
        }
    }
    map
}

fn squash_kind(kind: &str) -> String {
    kind.chars().filter(|c| *c != '_').map(|c| c.to_ascii_lowercase()).collect()
}

/// The layout as the server's tree has it, in the shape the designer works on: every component a part, named as the
/// server names it (or `kind_0_1` from its id), each inside of the one it is inside of, its properties as written.
pub fn shape_from_tree(tree: &LayoutTree) -> (LayoutShape, IdMap) {
    let mut shape = LayoutShape::default();
    let mut map = IdMap::default();
    for (node, parent) in tree.walk() {
        let wanted = node
            .name
            .clone()
            .filter(|name| is_valid_name(name))
            .unwrap_or_else(|| sanitize_name(&format!("{}_{}", node.kind, node.id.replace('.', "_"))));
        let mut name = wanted.clone();
        let mut n = 2u32;
        while map.id_of(&name).is_some() {
            name = format!("{wanted}_{n}");
            n += 1;
        }
        let mut properties: Vec<(String, String)> = Vec::new();
        if let Some(parent) = parent {
            if let Some(parent_name) = map.name_of(&parent.id) {
                properties.push((PARENT.to_owned(), parent_name.to_owned()));
            }
        }
        for property in node.properties.iter().filter(|property| property.name != PARENT) {
            let source = if property.source.trim().is_empty() { "true".to_owned() } else { property.source.clone() };
            properties.push((property.name.clone(), source));
        }
        if let Some(style) = &node.style {
            if node.property("style").is_none() {
                properties.push(("style".to_owned(), style.clone()));
            }
        }
        shape.parts.push(LayoutPart::new(name.clone(), node.kind.clone(), properties));
        map.pairs.push((name, node.id.clone()));
    }
    (shape, map)
}

/* Changes */

/// A change the person made, in the designer's terms. The same change is a list of server operations
/// ([`operations_for`]) or a call of the local rewrite, whichever the host and the server allow.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Set { owner: String, key: String, value: WireValue, gesture: Option<u64> },
    SetMany { owner: String, values: Vec<(String, WireValue)>, label: String },
    /// Several properties of several components as one step (aligning a selection).
    SetEach { edits: Vec<(String, Vec<(String, WireValue)>)>, label: String },
    Clear { owner: String, key: String },
    Rename { from: String, to: String },
    Add { kind: String, name: String, parent: Option<String>, index: Option<usize>, properties: Vec<(String, WireValue)> },
    Delete { names: Vec<String> },
    Move { name: String, parent: Option<String>, index: usize },
    SetStyle { owner: String, style: Option<String> },
}

impl Change {
    /// What the history calls it.
    pub fn label(&self) -> String {
        match self {
            Self::Set { owner, key, .. } => format!("{key} of {owner}"),
            Self::SetMany { label, .. } | Self::SetEach { label, .. } => label.clone(),
            Self::Clear { owner, key } => format!("clear {key} of {owner}"),
            Self::Rename { from, to } => format!("rename {from} to {to}"),
            Self::Add { name, .. } => format!("add {name}"),
            Self::Delete { names } if names.len() == 1 => format!("delete {}", names[0]),
            Self::Delete { names } => format!("delete {} components", names.len()),
            Self::Move { name, .. } => format!("move {name}"),
            Self::SetStyle { owner, style } => match style {
                Some(style) => format!("style of {owner}: {style}"),
                None => format!("no style for {owner}"),
            },
        }
    }
}

fn id_path(id: &str) -> Vec<usize> {
    id.split('.').filter_map(|part| part.parse().ok()).collect()
}

fn is_inside_id(inner: &str, outer: &str) -> bool {
    inner.len() > outer.len() && inner.starts_with(outer) && inner.as_bytes()[outer.len()] == b'.'
}

/// The operations of the server that make a change, or why the server can't.
pub fn operations_for(change: &Change, tree: &LayoutTree, ids: &IdMap) -> Result<Vec<WireOp>, String> {
    fn node_in<'a>(tree: &'a LayoutTree, ids: &IdMap, name: &str) -> Result<&'a WireNode, String> {
        let id = ids.id_of(name).ok_or_else(|| format!("the server has no component {name}"))?;
        tree.find(id).ok_or_else(|| format!("the server has no component {name}"))
    }
    let node_of = |name: &str| node_in(tree, ids, name);
    let parent_id = |parent: &Option<String>| -> Result<String, String> {
        match parent {
            Some(name) => node_in(tree, ids, name).map(|node| node.id.clone()),
            None => Ok(tree.nodes.first().map_or_else(String::new, |root| root.id.clone())),
        }
    };
    Ok(match change {
        Change::Set { owner, key, value, .. } => {
            let node = node_of(owner)?;
            if let Some(property) = node.property(key) {
                if !property.is_field() {
                    return Err(format!("{key} is a {} of the layout, not a value", property.kind));
                }
            }
            vec![WireOp::SetProperty { node: node.id.clone(), name: key.clone(), value: value.clone() }]
        }
        Change::SetMany { owner, values, .. } => {
            let node = node_of(owner)?;
            values
                .iter()
                .map(|(key, value)| WireOp::SetProperty { node: node.id.clone(), name: key.clone(), value: value.clone() })
                .collect()
        }
        Change::SetEach { edits, .. } => {
            let mut operations = Vec::new();
            for (owner, values) in edits {
                let node = node_of(owner)?;
                for (key, value) in values {
                    operations.push(WireOp::SetProperty { node: node.id.clone(), name: key.clone(), value: value.clone() });
                }
            }
            operations
        }
        Change::Clear { owner, key } => {
            let node = node_of(owner)?;
            if node.property(key).is_none() {
                return Err(format!("{key} isn't written on {owner}"));
            }
            vec![WireOp::RemoveProperty { node: node.id.clone(), name: key.clone() }]
        }
        Change::Rename { from, to } => vec![WireOp::RenameComponent { node: node_of(from)?.id.clone(), name: Some(to.clone()) }],
        Change::Add { kind, name, parent, index, properties } => vec![WireOp::InsertComponent {
            parent: parent_id(parent)?,
            index: *index,
            kind: kind.clone(),
            name: Some(name.clone()),
            style: None,
            properties: properties.clone(),
        }],
        Change::Delete { names } => {
            let mut nodes: Vec<&WireNode> = names.iter().map(|name| node_of(name)).collect::<Result<_, _>>()?;
            // What is inside of another that goes is gone with it
            let ids_going: Vec<String> = nodes.iter().map(|node| node.id.clone()).collect();
            nodes.retain(|node| !ids_going.iter().any(|other| is_inside_id(&node.id, other)));
            // Later ones first, so the ids of the earlier ones are still right when their turn comes
            nodes.sort_by_key(|node| std::cmp::Reverse(id_path(&node.id)));
            nodes.dedup_by_key(|node| node.id.clone());
            nodes.into_iter().map(|node| WireOp::RemoveComponent { node: node.id.clone() }).collect()
        }
        Change::Move { name, parent, index } => {
            let node = node_of(name)?;
            vec![WireOp::MoveComponent { node: node.id.clone(), parent: parent_id(parent)?, index: Some(*index) }]
        }
        Change::SetStyle { owner, style } => vec![WireOp::SetStyle { node: node_of(owner)?.id.clone(), style: style.clone() }],
    })
}

/* What is kept */

/// An edit sent and not answered.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingEdit {
    pub token: u64,
    pub change: Change,
    /// The session's revision when it was sent: an answer for older text is not applied.
    pub revision: u64,
}

/// What the designer keeps of the server.
#[derive(Debug, Default)]
pub struct ServiceModel {
    capabilities: Option<Capabilities>,
    tree: Option<LayoutTree>,
    tree_revision: Option<u64>,
    ids: IdMap,
    preview: Option<(u64, PreviewTree)>,
    swatches: Option<Swatches>,
    available: bool,
    outbox: Vec<ServiceRequest>,
    pending: Option<PendingEdit>,
    next_token: u64,
    asked_capabilities: bool,
    asked_context: Option<u64>,
    last_node_at: Option<WirePosition>,
}

impl ServiceModel {
    /// Whether a server is there to ask for this document. The host says so each time it knows.
    pub fn set_available(&mut self, available: bool) {
        if self.available && !available {
            // What was in the air is lost with the server
            self.outbox.clear();
            self.asked_capabilities = false;
            self.asked_context = None;
        }
        self.available = available;
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    pub fn capabilities(&self) -> Option<&Capabilities> {
        self.capabilities.as_ref()
    }

    pub fn tree(&self) -> Option<&LayoutTree> {
        self.tree.as_ref()
    }

    pub fn preview(&self) -> Option<&PreviewTree> {
        self.preview.as_ref().map(|(_, preview)| preview)
    }

    pub fn swatches(&self) -> Option<&Swatches> {
        self.swatches.as_ref()
    }

    pub fn ids(&self) -> &IdMap {
        &self.ids
    }

    pub fn pending(&self) -> Option<&PendingEdit> {
        self.pending.as_ref()
    }

    /// Whether the tree is about the text the session has now.
    pub fn tree_is_current(&self, revision: u64) -> bool {
        self.tree.is_some() && self.tree_revision == Some(revision)
    }

    /// Takes a tree of the document as it is at `revision`, and the mapping of its components to the designer's.
    pub fn accept_tree(&mut self, tree: LayoutTree, revision: u64, shape: &LayoutShape, source: ModelSource) {
        self.ids = match source {
            ModelSource::Service => shape_from_tree(&tree).1,
            ModelSource::Local => map_local(shape, &tree),
        };
        self.tree = Some(tree);
        self.tree_revision = Some(revision);
    }

    pub fn accept_preview(&mut self, preview: PreviewTree, revision: u64) {
        self.preview = Some((revision, preview));
    }

    pub fn accept_swatches(&mut self, swatches: Swatches) {
        self.swatches = Some(swatches);
    }

    pub fn accept_capabilities(&mut self, capabilities: Capabilities) {
        self.capabilities = Some(capabilities);
    }

    /// The server's node of a component the designer calls `name`.
    pub fn node(&self, name: &str) -> Option<&WireNode> {
        let id = self.ids.id_of(name)?;
        self.tree.as_ref()?.find(id)
    }

    /// The preview of the same component, when the preview is of the text the session has now.
    pub fn preview_node(&self, name: &str, revision: u64) -> Option<&WirePreviewNode> {
        let (at, preview) = self.preview.as_ref()?;
        if *at != revision {
            return None;
        }
        preview.find(self.ids.id_of(name)?)
    }

    /// The component the server says a place of the code is in, as the designer's name for it.
    pub fn name_at(&self, at: WirePosition) -> Option<String> {
        let tree = self.tree.as_ref()?;
        let node = tree.innermost_at(at)?;
        self.ids.name_of(&node.id).map(str::to_owned)
    }

    /// Where the server has a component's declaration, as a 0-based line and a column in UTF-16 units.
    pub fn position_of(&self, name: &str) -> Option<WirePosition> {
        self.node(name)?.range.map(|range| range.start)
    }

    /* Requests */

    fn queue(&mut self, request: ServiceRequest) {
        if !self.outbox.contains(&request) {
            self.outbox.push(request);
        }
    }

    /// Asks for what the designer reads out of the server: what it can do (once), the tree, and with the tree the
    /// swatches and the preview. Call it when the layout has rested.
    pub fn ask_context(&mut self, revision: u64) {
        if !self.available {
            return;
        }
        if !self.asked_capabilities {
            self.asked_capabilities = true;
            self.queue(ServiceRequest::Capabilities);
        }
        if self.asked_context == Some(revision) {
            return;
        }
        self.asked_context = Some(revision);
        let known = |method: &str| self.capabilities.as_ref().is_none_or(|capabilities| capabilities.has_method(method));
        let (tree, preview, swatches) = (
            known(wire::LAYOUT_TREE_REQUEST),
            known(wire::PREVIEW_REQUEST),
            known(wire::SWATCHES_REQUEST),
        );
        if tree {
            self.queue(ServiceRequest::LayoutTree { at: None });
        }
        if preview {
            self.queue(ServiceRequest::Preview);
        }
        if swatches {
            self.queue(ServiceRequest::Swatches);
        }
    }

    /// Notes that the tree of this revision is already in hand, so the same revision isn't asked for again (taking a
    /// tree for code the designer couldn't read changes the revision).
    pub fn mark_asked(&mut self, revision: u64) {
        self.asked_context = Some(revision);
    }

    /// Moves what is known of the text at revision `from` to the revision `to` it became with no change of the code
    /// (the designer notes a save as a new revision).
    pub fn retarget(&mut self, from: u64, to: u64) {
        if self.tree_revision == Some(from) {
            self.tree_revision = Some(to);
        }
        if self.asked_context == Some(from) {
            self.asked_context = Some(to);
        }
        if let Some((at, _)) = &mut self.preview {
            if *at == from {
                *at = to;
            }
        }
    }

    /// Asks which component a place of the code is in, once for each place.
    pub fn ask_node_at(&mut self, at: WirePosition) {
        if self.available && self.last_node_at != Some(at) {
            self.last_node_at = Some(at);
            self.queue(ServiceRequest::NodeAt { at });
        }
    }

    pub fn ask_asset(&mut self, path: &str, inline: bool) {
        if self.available {
            self.queue(ServiceRequest::AssetThumbnail { path: path.to_owned(), inline });
        }
    }

    pub fn take_requests(&mut self) -> Vec<ServiceRequest> {
        std::mem::take(&mut self.outbox)
    }

    /// Whether a change can go to the server now: it is there, it can edit, its tree is of this text, and no other
    /// edit is waiting for an answer.
    pub fn can_edit(&self, revision: u64) -> bool {
        self.available
            && self.pending.is_none()
            && self.tree_is_current(revision)
            && self.capabilities.as_ref().is_none_or(|capabilities| {
                capabilities.is_understood() && capabilities.has_method(wire::DESIGNER_EDIT_REQUEST)
            })
    }

    /// Queues an edit of the server for a change. The operations are checked against what the server can do.
    pub fn begin_edit(&mut self, change: Change, operations: Vec<WireOp>, revision: u64) -> Result<u64, String> {
        if let Some(capabilities) = &self.capabilities {
            if operations.len() > capabilities.max_operations {
                return Err("that is more at once than the server takes".to_owned());
            }
            for operation in &operations {
                let name = match operation {
                    WireOp::SetProperty { .. } => "setProperty",
                    WireOp::RemoveProperty { .. } => "removeProperty",
                    WireOp::InsertComponent { .. } => "insertComponent",
                    WireOp::RemoveComponent { .. } => "removeComponent",
                    WireOp::MoveComponent { .. } => "moveComponent",
                    WireOp::RenameComponent { .. } => "renameComponent",
                    WireOp::SetStyle { .. } => "setStyle",
                };
                if !capabilities.operations.is_empty() && !capabilities.has_operation(name) {
                    return Err(format!("the server doesn't do {name}"));
                }
            }
        }
        self.next_token += 1;
        let token = self.next_token;
        self.pending = Some(PendingEdit { token, change, revision });
        self.queue(ServiceRequest::Edit { token, operations });
        Ok(token)
    }

    /// The edit that was waiting for this answer.
    pub fn finish_edit(&mut self, token: u64) -> Option<PendingEdit> {
        if self.pending.as_ref().is_some_and(|pending| pending.token == token) {
            self.pending.take()
        } else {
            None
        }
    }

    /// Lets go of an edit that will never be answered (the server went away).
    pub fn drop_pending(&mut self) -> Option<PendingEdit> {
        self.pending.take()
    }

    /// Forgets the tree and what came with it (the code changed, so ids are no good any more).
    pub fn forget_tree(&mut self) {
        self.tree = None;
        self.tree_revision = None;
        self.ids = IdMap::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree() -> LayoutTree {
        LayoutTree::from_json(&json!({
            "uri": "file:///a.hor", "version": 3, "isLayout": true, "hasErrors": false, "truncated": false,
            "nodes": [{
                "id": "0", "kind": "stack", "name": "menu",
                "properties": { "spacing": "8" },
                "propertyList": [{ "name": "spacing", "kind": "field", "value": { "type": "int", "value": 8 }, "source": "8" }],
                "children": [
                    { "id": "0.0", "kind": "label", "name": "title", "propertyList": [] },
                    { "id": "0.1", "kind": "button", "propertyList": [] },
                    { "id": "0.2", "kind": "button", "name": "quit", "propertyList": [] }
                ]
            }],
            "styles": [], "selected": null
        }))
        .unwrap()
    }

    #[test]
    fn a_tree_makes_a_shape_with_names_and_parents() {
        let (shape, ids) = shape_from_tree(&tree());
        assert_eq!(shape.parts.len(), 4);
        assert_eq!(shape.find("title").and_then(LayoutPart::parent), Some("menu"));
        assert_eq!(ids.id_of("quit"), Some("0.2"));
        assert_eq!(ids.name_of("0.1"), Some("button_0_1"));
        assert_eq!(shape.find("menu").and_then(|part| part.value("spacing")), Some("8"));
    }

    #[test]
    fn deleting_goes_back_to_front_so_ids_hold() {
        let tree = tree();
        let (_, ids) = shape_from_tree(&tree);
        let ops = operations_for(
            &Change::Delete { names: vec!["title".to_owned(), "quit".to_owned()] },
            &tree,
            &ids,
        )
        .unwrap();
        assert_eq!(
            ops,
            vec![
                WireOp::RemoveComponent { node: "0.2".to_owned() },
                WireOp::RemoveComponent { node: "0.0".to_owned() },
            ]
        );
    }

    #[test]
    fn a_change_is_one_operation_on_the_id() {
        let tree = tree();
        let (_, ids) = shape_from_tree(&tree);
        let ops = operations_for(
            &Change::Set { owner: "menu".to_owned(), key: "spacing".to_owned(), value: WireValue::Int(12), gesture: None },
            &tree,
            &ids,
        )
        .unwrap();
        assert_eq!(
            ops,
            vec![WireOp::SetProperty { node: "0".to_owned(), name: "spacing".to_owned(), value: WireValue::Int(12) }]
        );
        assert!(operations_for(&Change::Clear { owner: "menu".to_owned(), key: "padding".to_owned() }, &tree, &ids).is_err());
    }

    #[test]
    fn edits_wait_for_the_tree_and_one_at_a_time() {
        let mut model = ServiceModel::default();
        model.set_available(true);
        assert!(!model.can_edit(1));
        let (shape, _) = shape_from_tree(&tree());
        model.accept_tree(tree(), 1, &shape, ModelSource::Service);
        assert!(model.can_edit(1));
        assert!(!model.can_edit(2));
        let change = Change::Delete { names: vec!["quit".to_owned()] };
        let ops = operations_for(&change, model.tree().unwrap(), model.ids()).unwrap();
        let token = model.begin_edit(change, ops, 1).unwrap();
        assert!(!model.can_edit(1));
        assert!(model.finish_edit(token).is_some());
        assert!(model.can_edit(1));
    }

    #[test]
    fn context_is_asked_once_per_revision() {
        let mut model = ServiceModel::default();
        model.ask_context(1);
        assert!(model.take_requests().is_empty());
        model.set_available(true);
        model.ask_context(1);
        let first = model.take_requests();
        assert!(first.contains(&ServiceRequest::Capabilities));
        assert!(first.contains(&ServiceRequest::LayoutTree { at: None }));
        model.ask_context(1);
        assert!(model.take_requests().is_empty());
        model.ask_context(2);
        assert!(!model.take_requests().contains(&ServiceRequest::Capabilities));
    }

    #[test]
    fn methods_are_told_back_to_kinds() {
        for kind in [ServiceKind::Preview, ServiceKind::Edit, ServiceKind::NodeAt] {
            assert_eq!(ServiceKind::of_method(kind.method()), Some(kind));
        }
        assert_eq!(ServiceKind::of_method("hidl/migrate"), None);
    }
}
