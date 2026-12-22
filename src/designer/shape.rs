//! A layout as what the designer can change in it: every component in the order they are declared, each with its name,
//! its kind and the properties written in it, plus the two calls that are not components (the screen it is made for
//! and the layers it starts with hidden). Two of them side by side are what a change to the layout was, which
//! [`rewrite`](super::rewrite) turns into edits of the code somebody wrote rather than a new copy of it.
//!
//! A shape is read out of the text with nothing run. Values stay text, as they are written.

use super::source::{self, Span, Statement};

/// The property that says what a component is inside of.
pub const PARENT: &str = "parent";

/// One component of a layout as the designer sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutPart {
    /// Its name in the code, which is the variable it is declared as.
    pub name: String,
    /// What it is, `compositor.<kind>`.
    pub kind: String,
    /// Each property by name with its value as written, over lines and all, at no indentation.
    pub properties: Vec<(String, String)>,
    /// The declaration as it goes into the code when the component is new.
    pub declaration: String,
}

impl LayoutPart {
    /// A component that is not in any code yet, with the declaration Hex writes for it.
    pub fn new(name: impl Into<String>, kind: impl Into<String>, properties: Vec<(String, String)>) -> Self {
        let name = name.into();
        let kind = kind.into();
        let declaration = write_declaration(&name, &kind, &properties);
        Self {
            name,
            kind,
            properties,
            declaration,
        }
    }

    /// What it is inside of, by name, `None` for the screen itself.
    pub fn parent(&self) -> Option<&str> {
        self.value(PARENT)
    }

    /// A property as written, `None` if it is how it starts out.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// The same component with one property set where it is, or put at the end.
    pub fn with_value(mut self, key: &str, value: &str) -> Self {
        match self.properties.iter_mut().find(|(name, _)| name == key) {
            Some((_, was)) => *was = value.to_owned(),
            None => self.properties.push((key.to_owned(), value.to_owned())),
        }
        self.declaration = write_declaration(&self.name, &self.kind, &self.properties);
        self
    }

    /// The same component without a property, how it starts out.
    pub fn without_value(mut self, key: &str) -> Self {
        self.properties.retain(|(name, _)| name != key);
        self.declaration = write_declaration(&self.name, &self.kind, &self.properties);
        self
    }
}

/// The declaration of a new component as Hex writes it: one line when it is small and plain, over lines otherwise.
pub fn write_declaration(name: &str, kind: &str, properties: &[(String, String)]) -> String {
    if properties.is_empty() {
        return format!("let {name} = compositor.{kind}({{}});");
    }

    let line = properties
        .iter()
        .map(|(key, value)| format!("{}: {}", written_key(key), value))
        .collect::<Vec<_>>()
        .join(", ");
    let one_line = format!("let {name} = compositor.{kind}({{ {line} }});");
    if !one_line.contains('\n') && one_line.len() <= 120 {
        return one_line;
    }

    let lines = properties
        .iter()
        .map(|(key, value)| format!("    {}: {}", written_key(key), source::indented(value, "    ")))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("let {name} = compositor.{kind}({{\n{lines},\n}});")
}

/// A key as it is written, as itself when it can be.
pub fn written_key(key: &str) -> String {
    let mut chars = key.chars();
    let plain = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain {
        key.to_owned()
    } else {
        format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// A layout as its parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutShape {
    /// Every component in the order the code declares them, the parents before what is in them.
    pub parts: Vec<LayoutPart>,
    /// The `compositor.design` call as it is written, `None` when there is none.
    pub design: Option<String>,
    /// The `compositor.hidden_layers` call as it is written, `None` when there is none.
    pub hidden: Option<String>,
}

impl LayoutShape {
    /// Reads the components and the two calls out of code, nothing of it run. A declaration that is not
    /// `let name = compositor.kind(...)` is not a component, it is the code's own and stays as it is.
    pub fn from_text(text: &str) -> Self {
        Self::from_statements(text, &source::statements(text))
    }

    pub fn from_statements(text: &str, statements: &[Statement]) -> Self {
        let mut shape = Self::default();
        for statement in statements {
            if let Some(call) = statement.call.as_deref() {
                let written = normal_call(statement.span().of(text));
                match call {
                    "design" if shape.design.is_none() => shape.design = Some(written),
                    "hidden_layers" if shape.hidden.is_none() => shape.hidden = Some(written),
                    _ => {}
                }
                continue;
            }

            let (Some(name), Some(kind)) = (statement.declares.as_deref(), statement.kind) else {
                continue;
            };
            if shape.find(name).is_some() {
                continue;
            }

            let properties = statement
                .entries
                .iter()
                .map(|entry| {
                    let indent = source::indent_of(text, entry.name.start);
                    (
                        entry.key.clone(),
                        source::dedented(entry.value.of(text), &indent),
                    )
                })
                .collect();
            shape.parts.push(LayoutPart {
                name: name.to_owned(),
                kind: kind.of(text).to_owned(),
                properties,
                declaration: statement.span().of(text).to_owned(),
            });
        }
        shape
    }

    pub fn find(&self, name: &str) -> Option<&LayoutPart> {
        self.parts.iter().find(|part| part.name == name)
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|part| part.name == name)
    }

    /// The components inside of one, or on the screen itself for `None`, in the order they are in.
    pub fn children_of<'a>(&'a self, parent: Option<&'a str>) -> impl Iterator<Item = &'a LayoutPart> + 'a {
        self.parts.iter().filter(move |part| part.parent() == parent)
    }

    /// A component and everything inside of it, by name, in declaration order.
    pub fn subtree(&self, name: &str) -> Vec<String> {
        let mut inside = vec![name.to_owned()];
        for part in &self.parts {
            if let Some(parent) = part.parent() {
                if inside.iter().any(|inner| inner == parent) && !inside.iter().any(|inner| *inner == part.name) {
                    inside.push(part.name.clone());
                }
            }
        }
        inside
    }

    /// Whether `inner` is `outer` or somewhere inside of it.
    pub fn is_inside(&self, inner: &str, outer: &str) -> bool {
        let mut at = Some(inner);
        let mut steps = 0;
        while let Some(name) = at {
            if name == outer {
                return true;
            }
            steps += 1;
            if steps > self.parts.len() {
                return false;
            }
            at = self.find(name).and_then(LayoutPart::parent);
        }
        false
    }

    /// How many components are above one.
    pub fn depth_of(&self, name: &str) -> usize {
        let mut depth = 0;
        let mut at = self.find(name).and_then(LayoutPart::parent);
        while let Some(parent) = at {
            depth += 1;
            if depth > self.parts.len() {
                break;
            }
            at = self.find(parent).and_then(LayoutPart::parent);
        }
        depth
    }

    /// The same layout with a component going by another name, and whatever is inside of it saying so.
    pub fn renamed(&self, from: &str, to: &str) -> Self {
        let mut shape = self.clone();
        for part in &mut shape.parts {
            if part.name == from {
                part.name = to.to_owned();
            }
            let mut changed = false;
            for (key, value) in &mut part.properties {
                if key == PARENT && value == from {
                    *value = to.to_owned();
                    changed = true;
                }
            }
            if changed || part.name == to {
                part.declaration = write_declaration(&part.name, &part.kind, &part.properties);
            }
        }
        shape
    }

    /// Whether two shapes build the same layout: the same components of the same kinds with the same properties
    /// (their order within a component is only the file's), each inside the same one in the same order, and the two
    /// calls the same. How the declarations are written does not matter.
    pub fn same_layout(&self, other: &Self) -> bool {
        if self.parts.len() != other.parts.len()
            || normal_opt(&self.design) != normal_opt(&other.design)
            || normal_opt(&self.hidden) != normal_opt(&other.hidden)
        {
            return false;
        }

        for part in &self.parts {
            let Some(there) = other.find(&part.name) else {
                return false;
            };
            if part.kind != there.kind || part.properties.len() != there.properties.len() {
                return false;
            }
            for (key, value) in &part.properties {
                match there.value(key) {
                    Some(other_value) if squash(other_value) == squash(value) => {}
                    _ => return false,
                }
            }
        }

        let mut parents: Vec<Option<&str>> = vec![None];
        parents.extend(self.parts.iter().map(|part| Some(part.name.as_str())));
        parents.into_iter().all(|parent| {
            self.children_of(parent)
                .map(|part| part.name.as_str())
                .eq(other.children_of(parent).map(|part| part.name.as_str()))
        })
    }

    /// The first name `base`, `base_2`, `base_3` and so on that nothing in the shape or the code is called.
    pub fn unique_name(&self, text: &str, base: &str) -> String {
        let base = sanitize_name(base);
        let taken = |name: &str| self.find(name).is_some() || !source::uses(text, name).is_empty();
        if !taken(&base) {
            return base;
        }
        let mut n = 2u32;
        loop {
            let name = format!("{base}_{n}");
            if !taken(&name) {
                return name;
            }
            n += 1;
        }
    }
}

/// A name the language can use as a variable, from whatever somebody typed.
pub fn sanitize_name(name: &str) -> String {
    let mut out: String = name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if horizon_hidl::is_keyword(&out) || out == "compositor" {
        out.push('_');
    }
    out
}

/// Whether a name is one the designer can write as a variable as it stands.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty() && sanitize_name(name) == name
}

fn normal_call(written: &str) -> String {
    written.trim().trim_end_matches(';').trim_end().to_owned()
}

fn normal_opt(call: &Option<String>) -> Option<String> {
    call.as_deref().map(normal_call)
}

/// A value with its white space made one space, for telling whether two writings are one value.
pub fn squash(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where in the text a component's declaration is, if it is declared on its own.
pub fn declaration_span(text: &str, name: &str) -> Option<Span> {
    source::statements(text)
        .into_iter()
        .find(|statement| statement.declares.as_deref() == Some(name))
        .map(|statement| statement.span())
}
