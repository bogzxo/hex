//! The seam between the designer and the HIDL language server.
//!
//! The server owns `hidl/layoutTree` (the components of a layout as it reads them), `hidl/migrate` and
//! `hidl/updateKnowledge`. The designer does not depend on it: it reads the layout from the text itself
//! ([`LayoutShape`]) and makes every edit itself, verified, so it works with no server and with an old one.
//! What the server may add is display metadata, so the seam is one trait, [`LayoutTreeProvider`], and a tolerant
//! reader for the reply. A host with a client implements the trait over its request and hands the nodes to
//! [`DesignerView::set_service_nodes`](super::view::DesignerView::set_service_nodes); the designer shows where the
//! server and the local reading disagree and otherwise leaves the server alone. Edits never go through it.

use serde_json::{Value, json};

use super::shape::LayoutShape;

pub const LANGUAGE_ID: &str = "hidl";
pub const LAYOUT_TREE_REQUEST: &str = "hidl/layoutTree";
pub const MIGRATE_REQUEST: &str = "hidl/migrate";
pub const UPDATE_KNOWLEDGE_REQUEST: &str = "hidl/updateKnowledge";

/// A component as the server reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceNode {
    pub name: String,
    pub kind: String,
    pub parent: Option<String>,
    /// 0-based, where the server says the declaration is.
    pub line: Option<usize>,
}

/// Whatever answers `hidl/layoutTree` for a document: the language client of the host.
pub trait LayoutTreeProvider {
    /// The components of the layout at `uri`, or `None` when there is no server, it is not ready, or it failed.
    fn layout_tree(&mut self, uri: &str) -> Option<Vec<ServiceNode>>;
}

/// The parameters of a `hidl/layoutTree` request.
pub fn layout_tree_params(uri: &str) -> Value {
    json!({ "textDocument": { "uri": uri } })
}

/// Reads the reply of `hidl/layoutTree`: `{ "nodes": [...] }` or the bare array, each node with a name (`name` or
/// `id`), a kind (`kind` or `type`), maybe a `parent`, maybe a `range`/`line`, maybe nested `children`. What it
/// does not understand is skipped, never an error.
pub fn nodes_from_json(reply: &Value) -> Vec<ServiceNode> {
    let list = reply.get("nodes").unwrap_or(reply);
    let mut out = Vec::new();
    if let Some(items) = list.as_array() {
        for item in items {
            read_node(item, None, &mut out, 0);
        }
    }
    out
}

fn read_node(item: &Value, inherited: Option<&str>, out: &mut Vec<ServiceNode>, depth: usize) {
    if depth > 64 {
        return;
    }
    let text = |keys: &[&str]| keys.iter().find_map(|key| item.get(*key).and_then(Value::as_str)).map(str::to_owned);
    let Some(name) = text(&["name", "id"]).filter(|name| !name.is_empty()) else {
        return;
    };
    let parent = text(&["parent"]).or_else(|| inherited.map(str::to_owned));
    let line = item
        .get("line")
        .and_then(Value::as_u64)
        .or_else(|| item.pointer("/range/start/line").and_then(Value::as_u64))
        .map(|line| line as usize);
    out.push(ServiceNode {
        name: name.clone(),
        kind: text(&["kind", "type"]).unwrap_or_default(),
        parent,
        line,
    });
    if let Some(children) = item.get("children").and_then(Value::as_array) {
        for child in children {
            read_node(child, Some(name.as_str()), out, depth + 1);
        }
    }
}

/// A kind with the case and underscores taken out, so the server's `ProgressBar` is the designer's `progress_bar`.
fn squash_kind(kind: &str) -> String {
    kind.chars().filter(|c| *c != '_').map(|c| c.to_ascii_lowercase()).collect()
}

/// The components as the designer reads them, in the form the server reports them.
pub fn local_nodes(shape: &LayoutShape) -> Vec<ServiceNode> {
    shape
        .parts
        .iter()
        .map(|part| ServiceNode {
            name: part.name.clone(),
            kind: part.kind.clone(),
            parent: part.parent().map(str::to_owned),
            line: None,
        })
        .collect()
}

/// Where the server and the designer read the layout differently, one line each. Empty when they agree on every
/// name, kind and parent (a node the server gives no kind for is not compared on it).
pub fn disagreements(shape: &LayoutShape, service: &[ServiceNode]) -> Vec<String> {
    let mut out = Vec::new();
    for node in service {
        match shape.find(&node.name) {
            None => out.push(format!("{} is in the server's tree, not in the text the designer read", node.name)),
            Some(part) => {
                if !node.kind.is_empty() && squash_kind(&node.kind) != squash_kind(&part.kind) {
                    out.push(format!("{} is a {} to the server, a {} here", node.name, node.kind, part.kind));
                }
                if node.parent.as_deref() != part.parent() && (node.parent.is_some() || part.parent().is_some()) {
                    out.push(format!("{} is inside of different components for the server and here", node.name));
                }
            }
        }
    }
    for part in &shape.parts {
        if !service.iter().any(|node| node.name == part.name) {
            out.push(format!("{} is in the designer's reading, not in the server's tree", part.name));
        }
    }
    out
}

/* The typed tree as a rich one */

/// The server's typed tree (`HidlLayoutNode`, which only keeps what the older designer needed) read as the rich
/// [`LayoutTree`](super::wire::LayoutTree) of WP-3.9, for a host that has no raw `hidl/layoutTree` answer. Ids are the
/// index paths the server uses (`0`, `0.1`, `0.1.2`) worked out from the order of the nodes, property values are typed
/// from how they are written, and what the older node doesn't carry (annotations, handlers, styles, slots) is empty.
/// A raw answer, when the host has one, gives the same tree with all of it.
pub fn tree_from_hidl_nodes(nodes: &[crate::tools::HidlLayoutNode], version: Option<i64>) -> super::wire::LayoutTree {
    use super::wire::{LayoutTree, WireNode, WirePosition, WireProperty, WireRange, WireValue};

    fn range_of(range: &horizon_tooling::LspRange) -> WireRange {
        WireRange {
            start: WirePosition {
                line: range.start.line,
                character: range.start.character,
            },
            end: WirePosition {
                line: range.end.line,
                character: range.end.character,
            },
        }
    }

    fn convert(node: &crate::tools::HidlLayoutNode, id: String, depth: usize) -> WireNode {
        let properties = node
            .properties
            .iter()
            .map(|(name, source)| {
                let value = super::inspector::wire_from_typed(source, None, name)
                    .unwrap_or_else(|_| WireValue::Expression(source.clone()));
                WireProperty {
                    name: name.clone(),
                    kind: "field".to_owned(),
                    value,
                    source: source.clone(),
                    range: None,
                    value_range: None,
                }
            })
            .collect();
        let children = if depth >= 64 {
            Vec::new()
        } else {
            node.children
                .iter()
                .enumerate()
                .map(|(index, child)| convert(child, format!("{id}.{index}"), depth + 1))
                .collect()
        };
        WireNode {
            id,
            kind: node.kind.clone(),
            name: node.name.clone().filter(|name| !name.is_empty()),
            style: node.style.clone(),
            range: Some(range_of(&node.range)),
            properties,
            children,
            ..WireNode::default()
        }
    }

    LayoutTree {
        version,
        is_layout: true,
        nodes: nodes.iter().enumerate().map(|(index, node)| convert(node, index.to_string(), 0)).collect(),
        ..LayoutTree::default()
    }
}

#[cfg(test)]
mod rich_tree_tests {
    use super::*;
    use crate::designer::wire::WireValue;

    fn nodes() -> Vec<crate::tools::HidlLayoutNode> {
        let place = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 1, "character": 0 } });
        serde_json::from_value(json!([{
            "kind": "panel",
            "name": "root",
            "range": place,
            "properties": { "color": "0xff8800", "text": "\"Hi\"", "size": "200x100", "visible": "true" },
            "children": [
                { "kind": "label", "range": place, "properties": {} },
                { "kind": "stack", "name": "row", "range": place, "properties": {}, "children": [
                    { "kind": "button", "name": "ok", "range": place, "properties": {} }
                ] }
            ]
        }]))
        .expect("a layout tree")
    }

    #[test]
    fn ids_are_index_paths() {
        let tree = tree_from_hidl_nodes(&nodes(), Some(3));
        assert_eq!(tree.version, Some(3));
        assert_eq!(tree.find("0").map(|node| node.kind.as_str()), Some("panel"));
        assert_eq!(tree.find("0.0").map(|node| node.kind.as_str()), Some("label"));
        assert_eq!(tree.find("0.1.0").and_then(|node| node.name.as_deref()), Some("ok"));
    }

    #[test]
    fn values_are_typed_from_how_they_are_written() {
        let tree = tree_from_hidl_nodes(&nodes(), None);
        let root = tree.find("0").expect("the root");
        assert!(matches!(root.property("color").map(|p| &p.value), Some(WireValue::Color { .. })));
        assert_eq!(root.property("text").map(|p| &p.value), Some(&WireValue::Text("Hi".to_owned())));
        assert_eq!(root.property("size").map(|p| &p.value), Some(&WireValue::Size { width: 200, height: 100 }));
        assert_eq!(root.property("visible").map(|p| &p.value), Some(&WireValue::Bool(true)));
    }
}
