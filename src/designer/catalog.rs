//! What the designer offers: the kinds of components that can be added, what each is for, the words a property can be,
//! the properties each kind takes, and how each is typed into. The kinds and their properties come from the layout
//! language itself (`horizon_ui::layout_script`), so the designer can not fall behind what a layout can say.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use horizon_ui::layout_script::{self, EVENT_PROPERTIES};
use horizon_ui::look::{Family, Icon};

use super::values::{Field, Literal};

/// What can be added, game-first: core HUD and menu containers, controls and displays first, the editor's own widgets
/// at the end. "stack" stays first.
pub const PALETTE: &[&str] = &[
    "stack", "panel", "button", "label", "progress_bar", "image", "tabs", "grid", "scroll", "symbol", "toggle",
    "slider", "selector", "dropdown", "textbox", "number_box", "list", "color_picker", "readout", "meter", "graph",
    "segments", "collapsible", "include", "divider", "spacer", "window", "dock_workspace", "tab_strip",
    "breadcrumbs", "status_bar", "menu_bar", "table", "tree_view",
];

/// The same in groups, as the Layout menu's Add has them.
pub const PALETTE_GROUPS: &[(&str, &[&str])] = &[
    (
        "Containers",
        &["stack", "panel", "grid", "scroll", "tabs", "collapsible", "include", "window", "dock_workspace"],
    ),
    (
        "Controls",
        &["button", "toggle", "slider", "selector", "dropdown", "textbox", "number_box", "list", "color_picker"],
    ),
    (
        "Display",
        &[
            "label", "progress_bar", "image", "symbol", "readout", "meter", "graph", "segments", "divider", "spacer",
            "tab_strip", "breadcrumbs", "status_bar", "menu_bar", "table", "tree_view",
        ],
    ),
];

const ORIGINS: &[&str] = &[
    "center", "top_left", "top", "top_right", "left", "right", "bottom_left", "bottom", "bottom_right",
];

/// The properties that are one of a few words, and the words.
pub fn choices(property: &str) -> Option<&'static [&'static str]> {
    Some(match property {
        "anchor" | "pivot" | "align" => ORIGINS,
        "fill" => &["none", "horizontal", "vertical", "both"],
        "header_align" => &["left", "center", "right"],
        "direction" => &["vertical", "horizontal"],
        "intro" => &["none", "pop", "fade", "slide"],
        "hover" => &["none", "grow", "shrink", "lift", "nudge", "pulse", "glow"],
        _ => return None,
    })
}

/// The numbers that have a slider next to them, and what its ends are.
pub fn range(property: &str) -> Option<(f32, f32)> {
    Some(match property {
        "progress" | "opacity" => (0.0, 1.0),
        "radius" => (0.0, 32.0),
        "spacing" => (0.0, 48.0),
        "text_scale" | "lbl_scale" => (0.08, 0.5),
        "hover_amount" => (0.0, 0.25),
        "intro_time" | "intro_delay" => (0.0, 2.0),
        "stagger" | "hover_time" | "collapse_time" => (0.0, 0.5),
        _ => return None,
    })
}

/// What a kind of component is for, the line the palette shows when the pointer rests on its button.
pub fn describe_kind(kind: &str) -> &'static str {
    match kind {
        "stack" => "Arranges children in a row or column",
        "grid" => "Arranges children in a grid with a fixed column count",
        "collapsible" => "Collapsible section with a header",
        "panel" => "Container with an optional background",
        "include" => "Embeds another layout file, its components are accessible by name",
        "scroll" => "Scrollable container",
        "label" => "Static text, optionally wrapped",
        "button" => "Button, activated by pointer, keyboard or gamepad",
        "toggle" => "Check box",
        "textbox" => "Single-line text input",
        "number_box" => "Numeric input, by dragging or typing",
        "selector" => "Selects one option with previous and next arrows",
        "dropdown" => "Drop-down list",
        "list" => "List box with single selection",
        "slider" => "Slider with a minimum and a maximum",
        "color_picker" => "Color picker with hue, saturation, value and alpha",
        "progress_bar" => "Progress bar, such as a health bar",
        "image" => "Image from a skin sprite or a file",
        "tabs" => "Tab control",
        "window" => "Floating window with title bar, close button and resize grip",
        "dock_workspace" => "Dockable panes with tabs and splitters",
        "menu_bar" => "Menu bar",
        "table" => "Table of values",
        "tree_view" => "Tree view with icons",
        "divider" => "Separator line",
        "spacer" => "Empty space of a fixed size",
        "readout" => "Live value with a unit",
        "meter" => "Thin progress line",
        "graph" => "Bar chart of recent samples",
        "segments" => "Stacked bar of shares",
        "symbol" => "Icon from the skin",
        "status_bar" => "Status bar with left and right items",
        "tab_strip" => "Document tabs with close buttons",
        "breadcrumbs" => "Breadcrumb path",
        "group" => "Group without visuals, for moving or hiding children together",
        "form" => "Form with labels on the left and fields on the right",
        "title_bar" => "Window title bar",
        "badge" => "Badge with a short text or number",
        "notifications" => "Toast notifications",
        "sparks" => "Sparkline of recent values",
        "code" => "Read-only code with syntax highlighting",
        "code_editor" => "Code editor with line numbers and syntax highlighting",
        "text_area" => "Multiline text field",
        "drawing" => "Canvas for custom drawing",
        _ => "",
    }
}

/// The icon of a kind of component and what it belongs to, which gives the icon its color.
pub fn kind_look(kind: &str) -> (Icon, Family) {
    match kind {
        "image" | "symbol" => (Icon::SPRITE, Family::Other),
        "label" | "readout" | "badge" | "code" | "code_editor" | "text_area" => (Icon::SCRIPT, Family::Scene),
        _ if is_container(kind) && kind != "button" => (Icon::GROUP, Family::Model),
        _ => (Icon::MESH, Family::Script),
    }
}

/// Nominal size in layout units a kind of component has before it is given one.
pub fn default_size(kind: &str) -> (f32, f32) {
    match kind {
        "panel" | "scroll" => (240.0, 160.0),
        "stack" | "grid" => (240.0, 140.0),
        "collapsible" => (260.0, 120.0),
        "tabs" => (480.0, 300.0),
        "window" => (380.0, 260.0),
        "dock_workspace" => (520.0, 340.0),
        "include" => (260.0, 120.0),
        "button" => (180.0, 44.0),
        "toggle" => (160.0, 32.0),
        "textbox" | "dropdown" | "selector" => (220.0, 34.0),
        "number_box" => (120.0, 32.0),
        "slider" => (220.0, 28.0),
        "list" | "table" | "tree_view" => (240.0, 180.0),
        "color_picker" => (220.0, 140.0),
        "label" => (140.0, 28.0),
        "progress_bar" => (320.0, 32.0),
        "image" => (128.0, 128.0),
        "symbol" => (32.0, 32.0),
        "readout" => (120.0, 36.0),
        "meter" => (180.0, 14.0),
        "graph" => (240.0, 96.0),
        "segments" => (280.0, 16.0),
        "divider" => (240.0, 4.0),
        "spacer" => (24.0, 24.0),
        "tab_strip" | "breadcrumbs" | "status_bar" | "menu_bar" => (360.0, 28.0),
        _ => (160.0, 40.0),
    }
}

/// Whether a kind of component holds others, so a new one can go inside of it.
pub fn is_container(kind: &str) -> bool {
    matches!(
        kind,
        "stack"
            | "panel"
            | "grid"
            | "scroll"
            | "tabs"
            | "collapsible"
            | "window"
            | "group"
            | "title_bar"
            | "button"
            | "dock_workspace"
            | "form"
    )
}

/// Whether a component that is added or pasted goes into a selected one of this kind. A button can hold others, but
/// somebody who adds a part while a button is selected wants it beside the button. Into it goes what is dragged there.
pub fn takes_new_parts(kind: &str) -> bool {
    kind != "button" && is_container(kind)
}

/// Whether the layout language makes this kind itself.
pub fn is_known_kind(kind: &str) -> bool {
    layout_script::KINDS.contains(&kind)
}

thread_local! {
    static PROPERTIES: RefCell<HashMap<String, Rc<Vec<String>>>> = RefCell::new(HashMap::new());
}

/// The properties a kind of component takes, read once from the layout language and kept. Empty for a kind it does
/// not make.
pub fn kind_properties(kind: &str) -> Rc<Vec<String>> {
    PROPERTIES.with(|cache| {
        if let Some(found) = cache.borrow().get(kind) {
            return Rc::clone(found);
        }
        let properties = Rc::new(layout_script::kind_properties(kind).unwrap_or_default());
        cache.borrow_mut().insert(kind.to_owned(), Rc::clone(&properties));
        properties
    })
}

/// Whether a kind of component takes a property.
pub fn accepts(kind: &str, property: &str) -> bool {
    property == "parent"
        || property.starts_with("on_") && EVENT_PROPERTIES.contains(&property)
        || kind_properties(kind).iter().any(|name| name == property)
}

/// What a property does, in a sentence or two.
pub fn describe_property(kind: &str, property: &str) -> &'static str {
    layout_script::describe_property(Some(kind), property)
}

/// The properties of a kind the inspector offers, those that are not handlers, in the order a person looks for them:
/// where it is and how big, then what it says, then the rest by name.
pub fn inspector_properties(kind: &str) -> Vec<String> {
    let mut properties = inspector_order(&kind_properties(kind));
    properties.retain(|name| name.as_str() != "parent" && !name.starts_with("on_"));
    properties
}

fn inspector_order(properties: &[String]) -> Vec<String> {
    const FIRST: &[&str] = &[
        "anchor", "pivot", "pos", "size", "fill", "padding", "text", "label", "value", "min", "max", "color", "visible",
        "enabled",
    ];
    let mut properties = properties.to_vec();
    properties.sort_by_key(|name| {
        FIRST
            .iter()
            .position(|first| *first == name.as_str())
            .map_or((1, name.clone()), |at| (0, format!("{at:03}")))
    });
    properties
}

/// How a property is typed into, from what its name says it is and what it is now.
pub fn field_for(property: &str, current: Option<&Literal>) -> Field {
    if choices(property).is_some() {
        return Field::Word;
    }
    match property {
        "pos" | "size" | "min_size" | "max_size" | "pivot_offset" | "intro_offset" => return Field::Vector(2),
        "padding" => {
            return match current {
                Some(Literal::Vector(v)) if v.len() == 2 => Field::Vector(2),
                Some(Literal::Number(_)) => Field::Number,
                _ => Field::Vector(4),
            };
        }
        "visible" | "enabled" | "clip" | "dim" | "wrap" | "bold" | "italic" | "preserve_focus" => return Field::Bool,
        "parent" => return Field::Name,
        "text" | "label" | "tooltip" | "placeholder" | "title" | "layer" | "icon" | "style" | "file" | "name" => {
            return Field::TextAsTyped;
        }
        _ => {}
    }
    match current {
        Some(Literal::Number(_)) => Field::Number,
        Some(Literal::Bool(_)) => Field::Bool,
        Some(Literal::Text(_)) => Field::TextAsTyped,
        Some(Literal::Vector(v)) => Field::Vector(v.len().max(1)),
        Some(Literal::Name(_)) | Some(Literal::Null) | None => {
            if property.contains("color") || property == "outline" {
                Field::Vector(4)
            } else if range(property).is_some() || matches!(property, "radius" | "lift" | "glass" | "z" | "scale") {
                Field::Number
            } else {
                Field::Code
            }
        }
        _ => Field::Code,
    }
}

/// The properties a component of a kind starts with when the designer adds one, kept to what the kind takes.
pub fn starting_properties(kind: &str) -> Vec<(String, String)> {
    let (width, height) = default_size(kind);
    let wanted: Vec<(&str, String)> = match kind {
        "label" => vec![("text", super::values::write_text("Label"))],
        "button" => vec![
            ("label", super::values::write_text("Button")),
            ("size", super::values::write_vector(&[f64::from(width), f64::from(height)])),
        ],
        "toggle" => vec![("label", super::values::write_text("Toggle"))],
        "progress_bar" => vec![
            ("value", "0.5".to_owned()),
            ("size", super::values::write_vector(&[f64::from(width), f64::from(height)])),
        ],
        "panel" | "scroll" | "stack" | "grid" | "window" | "tabs" | "collapsible" | "dock_workspace" | "image"
        | "list" | "table" | "tree_view" | "color_picker" | "textbox" | "dropdown" | "selector" | "number_box"
        | "slider" | "readout" | "meter" | "graph" | "segments" | "symbol" | "spacer" | "divider" | "tab_strip"
        | "breadcrumbs" | "status_bar" | "menu_bar" | "include" => {
            vec![("size", super::values::write_vector(&[f64::from(width), f64::from(height)]))]
        }
        _ => Vec::new(),
    };
    wanted
        .into_iter()
        .filter(|(key, _)| accepts(kind, key))
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

/// The table of the layout language that the suggestions of the language server go by. It is made here, from the code
/// that reads a layout, so that it says what really works.
#[cfg(test)]
mod table_tests {
    use super::*;
    use horizon_ui::{Ui, layout_script::ScriptedLayout};
    use std::path::Path;

    const TABLE: &str = "../hidl/rust/crates/hidl-syntax/src/layouts.txt";

    /// What the layout language answers to `compositor.kind({ property: value })`.
    fn refusal(kind: &str, property: &str, value: &str) -> Option<String> {
        let source = format!("let probe = compositor.{kind}({{ {property}: {value} }});");
        ScriptedLayout::load(&mut Ui::new(), &source, "probe", Default::default())
            .err()
            .map(|err| err.to_string())
    }

    /// The words of `must be one of: none, flat or carded (got 'x')`.
    fn words(message: &str) -> Vec<String> {
        let said = [
            "one of:",
            "must be",
            "has to be",
            "` is ",
            "is one of",
            "` names ",
        ]
        .iter()
        .find_map(|start| message.split_once(start))
        .map_or("", |(_, rest)| rest);
        let said = said
            .trim_start_matches(" one of:")
            .trim_start_matches(" one of");
        let said = said
            .split(['(', '\n'])
            .next()
            .unwrap_or("")
            .split(", not ")
            .next()
            .unwrap_or("");
        let said = said
            .trim()
            .trim_end_matches('.')
            .replace(" or ", ", ")
            .replace(" and ", ", ");
        let words: Vec<_> = said
            .split(',')
            .map(|word| word.trim().trim_matches(['`', '\'', '"']).to_owned())
            .collect();
        let word = |word: &String| {
            !word.is_empty()
                && word.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        };
        words.into_iter().filter(word).collect()
    }

    /// The type of a property, by what the language says about values that can't be right, and its words.
    fn shape(kind: &str, property: &str) -> (&'static str, Vec<String>) {
        if property == "parent" {
            return ("widget", vec![]);
        }
        if let Some(words) = choices(property) {
            // One that takes the word for sure, or else it is another property of the same name.
            if refusal(kind, property, &format!("\"{}\"", words[1])).is_none() {
                return (
                    "text",
                    words.iter().map(|word| (*word).to_owned()).collect(),
                );
            }
        }
        if property == "ink_role" {
            // Any text is taken, and the help has the ones that mean something.
            let help = describe_property(kind, property);
            let list = help
                .split_once(':')
                .or_else(|| help.split_once('('))
                .map_or("", |(_, rest)| rest);
            return (
                "text",
                words(&format!("must be {}", list.replace(')', "("))),
            );
        }
        let odd = refusal(kind, property, "{ nothing: 1 }").unwrap_or_default();
        let wrong = refusal(kind, property, "\"zzz\"").unwrap_or_default();
        if matches!(property, "label" | "error") && wrong.contains("has no property") {
            return ("text", vec![]);
        }
        // What the look of a part is made of says more about a text than about an object.
        let said = if wrong.contains(" takes ") {
            &wrong
        } else {
            &odd
        };
        let ty = [
            ("true or false", "bool"),
            ("r, g, b", "color"),
            ("r,g,b", "color"),
            ("left, top, right, bottom", "insets"),
            ("expects a number", "number"),
            ("takes a number", "number"),
            ("pair", "vec2"),
        ];
        match words(&wrong) {
            words if words == ["true", "false"] => return ("bool", vec![]),
            words if words.len() > 1 => return ("text", words),
            _ => {}
        }
        if wrong.contains("true, false") {
            return ("bool", vec![]);
        }
        if let Some((_, ty)) = ty.iter().find(|(part, _)| said.contains(part)) {
            return (ty, vec![]);
        }
        if wrong.contains("not an easing") {
            let known = [
                "linear",
                "out_quad",
                "out_cubic",
                "in_out_cubic",
                "out_back",
                "out_elastic",
                "out_bounce",
            ];
            let known = known
                .iter()
                .filter(|name| refusal(kind, property, &format!("\"{name}\"")).is_none());
            return ("text", known.map(|name| (*name).to_owned()).collect());
        }
        if wrong.is_empty() && !odd.is_empty() {
            return ("text", vec![]);
        }
        let rest = [
            ("vec(x, y)", "vec2"),
            ("a number", "number"),
            ("list", "list"),
            ("string", "text"),
        ];
        (
            rest.iter()
                .find(|(part, _)| odd.contains(part))
                .map_or("", |(_, ty)| ty),
            vec![],
        )
    }

    #[test]
    fn a_layout_takes_every_word_that_is_offered() {
        let mut refused = Vec::new();
        for &kind in layout_script::KINDS {
            for property in kind_properties(kind).iter() {
                for word in shape(kind, property).1 {
                    if let Some(why) = refusal(kind, property, &format!("\"{word}\"")) {
                        refused.push(why);
                    }
                }
            }
        }
        assert!(refused.is_empty(), "{refused:#?}");
    }

    fn table() -> String {
        let mut out = vec![
            "# Every part of a layout with its properties: name, type, words it can be, what it does.".to_owned(),
            "# Made by Hex from the layout language itself: HEX_WRITE_TABLES=1 cargo test layout_table".to_owned(),
        ];
        let row = |kind: &str, property: &str| {
            let (ty, words) = shape(kind, property);
            format!(
                "  {property}|{ty}|{}|{}",
                words.join(" "),
                describe_property(kind, property)
            )
        };
        let all: Vec<(&str, Vec<String>)> = layout_script::KINDS
            .iter()
            .map(|&kind| {
                (
                    kind,
                    inspector_order(&kind_properties(kind))
                        .iter()
                        .map(|name| row(kind, name))
                        .collect(),
                )
            })
            .collect();
        // What nearly all of them have stands there once, and those without it say so.
        let shared: Vec<_> = all[0]
            .1
            .iter()
            .filter(|row| {
                all.iter().filter(|(_, own)| own.contains(row)).count() * 3 > all.len() * 2
            })
            .cloned()
            .collect();
        out.push("*".to_owned());
        out.extend(shared.iter().cloned());
        for (kind, own) in &all {
            let holds = if is_container(kind) { "+" } else { "" };
            out.push(format!("{kind}{holds}|{}", describe_kind(kind)));
            out.extend(own.iter().filter(|row| !shared.contains(row)).cloned());
            let name = |row: &String| row.trim_start().split('|').next().unwrap_or("").to_owned();
            let without = shared.iter().filter(|row| !own.contains(row)).map(name);
            out.extend(without.map(|name| format!("  -{name}")));
        }
        out.push("on".to_owned());
        for event in EVENT_PROPERTIES {
            out.push(format!(
                "  {event}|func||{}",
                layout_script::describe_property(None, event)
            ));
        }
        out.join("\n") + "\n"
    }

    #[test]
    fn the_layout_table_of_the_language_server_is_what_the_layout_language_reads() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(TABLE);
        let table = table();
        if std::env::var_os("HEX_WRITE_TABLES").is_some() {
            std::fs::write(&path, &table).unwrap();
        }
        let kept = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        let differs = table
            .lines()
            .zip(kept.lines())
            .find(|(now, then)| now != then);
        assert!(
            table == kept,
            "{TABLE} is behind the layout language, write it anew with HEX_WRITE_TABLES=1. First difference: {differs:?}"
        );
    }
}
