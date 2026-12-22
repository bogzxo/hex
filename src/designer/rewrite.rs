//! A change made in the designer written into the code of a layout somebody wrote by hand, as edits of the places it
//! touches and the rest of the text exactly as it was: its handlers, its comments and its spacing. Writing the whole
//! layout out again would throw away whatever the designer can not write (a `func`, a statement after a declaration),
//! so a file like that is only ever edited this way, and a change that can not be is turned down rather than written
//! as something else. Text in and text out; [`DesignerSession`](super::session::DesignerSession) checks that what
//! comes out builds the layout it was asked for.
//!
//! This is the Rust form of the C# `HexLayoutEdits.Rewrite`.

use std::collections::HashMap;

use super::shape::{LayoutPart, LayoutShape};
use super::source::{self, Span, Statement};

/// What a value was written as in the file as it was opened, by component and property, with what the designer
/// writes for it, so a value put back to what it was is written the way it was.
type Originals = HashMap<(String, String), (String, String)>;

/// The code with the change from one shape of the layout to the other in it, or why not.
///
/// `renames` are the components given another name since `before`, in the order they were. `original` is the code
/// as it was opened with the shape it had then.
pub fn rewrite(
    text: &str,
    before: &LayoutShape,
    after: &LayoutShape,
    renames: &[(String, String)],
    original: Option<(&str, &LayoutShape)>,
) -> Result<String, String> {
    let mut text = text.to_owned();
    let mut before = before.clone();

    for (from, to) in renames {
        if before.find(from).is_none() {
            continue;
        }
        if !source::uses(&text, to).is_empty() {
            return Err(format!("the code has a {to} in it already"));
        }
        text = renamed(&text, from, to);
        before = before.renamed(from, to);
    }

    // Whatever is inside of something that goes, goes first
    for gone in before.parts.iter().rev() {
        if after.find(&gone.name).is_some() {
            continue;
        }
        text = without(&text, &gone.name)?;
    }

    for gone in &before.parts {
        if after.find(&gone.name).is_none() && !source::uses(&text, &gone.name).is_empty() {
            return Err(format!(
                "{} is used elsewhere in the code, take it out there first",
                gone.name
            ));
        }
    }

    text = call(&text, "design", &before.design, &after.design, true);
    text = call(&text, "hidden_layers", &before.hidden, &after.hidden, false);

    let written = original.map(|(text, shape)| originals(text, shape)).unwrap_or_default();
    for part in &after.parts {
        let Some(was) = before.find(&part.name) else {
            continue;
        };
        text = changed(&text, was, part, &written)?;
    }

    for part in &after.parts {
        if before.find(&part.name).is_some() {
            continue;
        }
        text = added(&text, after, part)?;
    }

    ordered(&text, after)
}

/* Components given another name, taken out and put in */

/// Every use of a name as a variable called something else.
fn renamed(text: &str, from: &str, to: &str) -> String {
    let mut text = text.to_owned();
    for span in source::uses(&text.clone(), from).into_iter().rev() {
        text = format!("{}{}{}", &text[..span.start], to, &text[span.end..]);
    }
    text
}

/// A component's declaration taken out, and what was said to it after it was made.
fn without(text: &str, name: &str) -> Result<String, String> {
    let statements = source::statements(text);
    if !statements.iter().any(|statement| statement.declares.as_deref() == Some(name)) {
        return Err(format!(
            "{name} isn't declared in the code on its own, so the designer can't take it out"
        ));
    }

    let mut text = text.to_owned();
    for statement in statements.iter().rev() {
        if statement.declares.as_deref() == Some(name) || statement.subject.as_deref() == Some(name) {
            text = source::cut(&text, statement);
        }
    }
    Ok(text)
}

/// A new component's declaration put after the one before it inside of the same thing, or after what it is inside of.
fn added(text: &str, after: &LayoutShape, part: &LayoutPart) -> Result<String, String> {
    let statements = source::statements(text);
    let declaration = part.declaration.trim_end_matches(['\n', '\r']);

    let mut previous: Option<&LayoutPart> = None;
    for sibling in after.children_of(part.parent()) {
        if sibling.name == part.name {
            break;
        }
        previous = Some(sibling);
    }

    let anchor = previous.map(|sibling| sibling.name.as_str()).or(part.parent());
    if let Some(anchor) = anchor {
        let Some(at) = statements
            .iter()
            .position(|statement| statement.declares.as_deref() == Some(anchor))
        else {
            return Err(format!(
                "{anchor} isn't declared in the code on its own, so the designer can't put anything next to it"
            ));
        };

        let end = source::line_end(text, statements[source::last_of(&statements, anchor, at)].end);
        return Ok(format!("{}\n\n{}{}", &text[..end], declaration, &text[end..]));
    }

    // First on the screen, before whatever else is on it, or at the end of the code when nothing is
    let next = after.children_of(None).find(|sibling| {
        sibling.name != part.name
            && statements
                .iter()
                .any(|statement| statement.declares.as_deref() == Some(sibling.name.as_str()))
    });
    if let Some(next) = next {
        if let Some(first) = statements
            .iter()
            .find(|statement| statement.declares.as_deref() == Some(next.name.as_str()))
        {
            let start = source::line_start(text, source::comments_over(text, first.start));
            return Ok(format!("{}{}\n\n{}", &text[..start], declaration, &text[start..]));
        }
    }

    Ok(format!("{}\n\n{}\n", text.trim_end_matches('\n'), declaration))
}

/* The properties of a component */

fn changed(text: &str, was: &LayoutPart, now: &LayoutPart, originals: &Originals) -> Result<String, String> {
    if was.kind == now.kind && was.properties == now.properties {
        return Ok(text.to_owned());
    }

    let mut text = text.to_owned();
    if was.kind != now.kind {
        let declared = declaration(&text, &now.name)?;
        let Some(kind) = declared.kind else {
            return Err(format!(
                "the kind of {} isn't written as compositor.kind(…) in its declaration, so the designer can't change it",
                now.name
            ));
        };
        text = source::set_value(&text, kind, &now.kind);
    }

    let mut previous: Option<&str> = None;
    for (key, value) in &now.properties {
        if was.value(key) != Some(value.as_str()) {
            let kept = originals
                .get(&(now.name.clone(), key.clone()))
                .filter(|(opened, _)| opened == value)
                .map(|(_, written)| written.as_str());
            text = set(&text, &now.name, key, value, kept, previous)?;
        }
        previous = Some(key.as_str());
    }

    for (key, _) in &was.properties {
        if now.value(key).is_some() {
            continue;
        }
        let declared = declaration(&text, &now.name)?;
        if let Some(braces) = declared.braces {
            if declared.entries.iter().any(|entry| &entry.key == key) {
                text = source::remove_key(&text, braces, &declared.entries, key);
            }
        }
    }

    Ok(text)
}

/// A key of a component's properties set, written where it is or put in after the one before it. Where it is, a value
/// put back to how it was opened is written the way it was then.
fn set(
    text: &str,
    name: &str,
    key: &str,
    value: &str,
    kept: Option<&str>,
    after: Option<&str>,
) -> Result<String, String> {
    let declared = declaration(text, name)?;

    let Some(braces) = declared.braces else {
        // compositor.label() with nothing in it gets braces
        if let Some(arguments) = declared.arguments {
            if arguments.len() == 2 {
                return Ok(format!(
                    "{}({{ {}: {} }}){}",
                    &text[..arguments.start],
                    key,
                    value,
                    &text[arguments.start + 2..]
                ));
            }
        }
        return Err(format!(
            "the properties of {name} aren't written as an object in its declaration, so the designer can't change them"
        ));
    };

    let entries = &declared.entries;
    if let Some(entry) = entries.iter().find(|entry| entry.key == key) {
        let written = match kept {
            Some(kept) => kept.to_owned(),
            None => source::indented(value, &source::indent_of(text, entry.name.start)),
        };
        return Ok(source::set_value(text, entry.value, &written));
    }

    // After the one it comes after when that one is written, at the end when not, with a comma after it when the ones
    // over lines all have one
    let behind = after.filter(|after| entries.iter().any(|other| other.key == *after));
    let last = behind.is_none()
        || entries.is_empty()
        || entries.last().is_some_and(|entry| Some(entry.key.as_str()) == behind);
    let over_lines = braces.of(text).contains('\n');
    let commas = over_lines
        && entries
            .last()
            .is_some_and(|entry| source::comma_after(text, entry.end(), braces.end - 1).is_some());
    let written = if last && commas {
        format!("{value},")
    } else {
        value.to_owned()
    };
    Ok(source::insert_key(text, braces, entries, key, &written, behind))
}

fn declaration(text: &str, name: &str) -> Result<Statement, String> {
    source::statements(text)
        .into_iter()
        .find(|statement| statement.declares.as_deref() == Some(name))
        .ok_or_else(|| {
            format!("{name} isn't declared in the code on its own, so the designer can't change it")
        })
}

/// The values of every component as they were written in the file it was opened from, by name and key, with what
/// the designer writes for each, so a value put back to what it was is written the way it was and not the way the
/// designer would.
fn originals(text: &str, shape: &LayoutShape) -> Originals {
    let mut found = Originals::new();
    for statement in source::statements(text) {
        let Some(name) = statement.declares.as_deref() else {
            continue;
        };
        let Some(part) = shape.find(name) else {
            continue;
        };
        for entry in &statement.entries {
            if let Some(value) = part.value(&entry.key) {
                found.insert(
                    (name.to_owned(), entry.key.clone()),
                    (value.to_owned(), entry.value.of(text).to_owned()),
                );
            }
        }
    }
    found
}

/* The two calls that aren't components */

/// `compositor.design` and `compositor.hidden_layers` written again, taken out or put in, the design near the top and
/// the hidden layers at the end.
fn call(text: &str, call: &str, was: &Option<String>, now: &Option<String>, top: bool) -> String {
    let normal = |call: &Option<String>| call.as_deref().map(|written| written.trim_end_matches('\n').to_owned());
    if normal(was) == normal(now) {
        return text.to_owned();
    }

    let statements = source::statements(text);
    let found = statements.iter().find(|statement| statement.call.as_deref() == Some(call));
    if let Some(found) = found {
        return match now {
            None => source::cut(text, found),
            Some(now) => format!(
                "{}{}{}",
                &text[..found.start],
                now.trim_end_matches('\n'),
                &text[found.end..]
            ),
        };
    }
    let Some(now) = now else {
        return text.to_owned();
    };

    if !top {
        return format!("{}\n\n{}\n", text.trim_end_matches('\n'), now.trim_end_matches('\n'));
    }

    match source::find_define_directive(text) {
        Some(define) => {
            let at = source::line_end(text, define);
            format!("{}\n\n{}{}", &text[..at], now.trim_end_matches('\n'), &text[at..])
        }
        None => format!("{}\n\n{}", now.trim_end_matches('\n'), text),
    }
}

/* The order things are in */

/// The declarations of whatever is inside of the same thing put in the order the designer has them in, a component
/// that is out of place moved after the one before it with everything inside of it and said to it.
fn ordered(text: &str, after: &LayoutShape) -> Result<String, String> {
    let mut text = text.to_owned();
    let mut parents: Vec<Option<&str>> = vec![None];
    parents.extend(after.parts.iter().map(|part| Some(part.name.as_str())));

    for parent in parents {
        let children: Vec<&LayoutPart> = after.children_of(parent).collect();
        // A drop into a later declaration also moves the first child after its new parent.
        let first = if parent.is_none() { 1 } else { 0 };
        for i in first..children.len() {
            let behind = if i == 0 {
                match parent {
                    Some(parent) => parent,
                    None => continue,
                }
            } else {
                children[i - 1].name.as_str()
            };

            let statements = source::statements(&text);
            let previous = statements
                .iter()
                .find(|statement| statement.declares.as_deref() == Some(behind));
            let here = statements
                .iter()
                .find(|statement| statement.declares.as_deref() == Some(children[i].name.as_str()));
            if i == 0 && (previous.is_none() || here.is_none()) {
                continue; // Keep implicit parents and unmodified generated content intact.
            }
            let (Some(previous), Some(here)) = (previous, here) else {
                let missing = if previous.is_none() { behind } else { children[i].name.as_str() };
                return Err(format!(
                    "{missing} isn't declared in the code on its own, so the designer can't move things about around it"
                ));
            };
            if here.start > previous.start {
                continue;
            }

            text = moved(&text, after, &children[i].name, behind)?;
        }
    }

    Ok(text)
}

fn moved(text: &str, after: &LayoutShape, name: &str, behind: &str) -> Result<String, String> {
    let mut inside: Vec<&str> = vec![name];
    for part in &after.parts {
        if let Some(parent) = part.parent() {
            if inside.contains(&parent) && !inside.contains(&part.name.as_str()) {
                inside.push(part.name.as_str());
            }
        }
    }

    let statements = source::statements(text);
    let moving: Vec<&Statement> = statements
        .iter()
        .filter(|statement| {
            statement.declares.as_deref().is_some_and(|declared| inside.contains(&declared))
                || statement.subject.as_deref().is_some_and(|subject| inside.contains(&subject))
        })
        .collect();
    let block = moving
        .iter()
        .map(|statement| source::block(text, statement))
        .collect::<Vec<_>>()
        .join("\n\n");

    let mut text = text.to_owned();
    for statement in moving.iter().rev() {
        text = source::cut(&text, statement);
    }

    let statements = source::statements(&text);
    let Some(anchor) = statements
        .iter()
        .position(|statement| statement.declares.as_deref() == Some(behind))
    else {
        return Err(format!(
            "{behind} isn't declared in the code on its own, so the designer can't move things about around it"
        ));
    };
    let end = source::line_end(&text, statements[source::last_of(&statements, behind, anchor)].end);
    Ok(format!("{}\n\n{}{}", &text[..end], block, &text[end..]))
}

/// Where a component's declaration is in code, for a view that wants to show it.
pub fn declaration_at(text: &str, name: &str) -> Option<Span> {
    declaration(text, name).ok().map(|statement| statement.span())
}
