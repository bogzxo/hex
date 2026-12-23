//! The layout tree of the HIDL server for a host that has only the older, typed answer.

/// The server's typed tree (`HidlLayoutNode`) read as the rich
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
    use serde_json::json;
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
