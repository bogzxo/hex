//! A layout as what the designer works on: every component in the order it is written, each with its name, its kind and
//! the properties written in it. Values stay text, as they are written. [`shape_from_tree`](super::service::shape_from_tree)
//! makes it out of the tree of the HIDL server.


/// The property that says what a component is inside of.
pub const PARENT: &str = "parent";

/// One component of a layout as the designer sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutPart {
    /// Its name in the code, or one made from its place when it has none.
    pub name: String,
    /// What it is, such as `label`.
    pub kind: String,
    /// Each property by name with its value as written, over lines and all, at no indentation.
    pub properties: Vec<(String, String)>,
}

impl LayoutPart {
    pub fn new(name: impl Into<String>, kind: impl Into<String>, properties: Vec<(String, String)>) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            properties,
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

}

/// A layout as its parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutShape {
    /// Every component in the order the code declares them, the parents before what is in them.
    pub parts: Vec<LayoutPart>,
}

impl LayoutShape {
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

    /// The first name `base`, `base_2`, `base_3` and so on that no component is called.
    pub fn unique_name(&self, base: &str) -> String {
        let base = sanitize_name(base);
        let taken = |name: &str| self.find(name).is_some();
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

/// A name the language can use for a component, from whatever somebody typed.
pub fn sanitize_name(name: &str) -> String {
    let mut out: String = name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if horizon_hidl::is_keyword(&out) {
        out.push('_');
    }
    out
}

/// Whether a name is one a component can have as it stands.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty() && sanitize_name(name) == name
}
