//! Minimal lossless XML reader for MSBuild `.csproj`/`.fsproj`/`.vbproj`,
//! `Directory.Packages.props`, and `.slnx` solution files.
//! Ported from `Hex.Core.Projects.ProjectXml`.

#[derive(Debug, Clone)]
pub(crate) struct XmlAttribute {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub(crate) struct XmlElement {
    pub name: String,
    pub tag_end: usize,
    pub close_start: usize,
    pub self_closing: bool,
    pub attributes: Vec<XmlAttribute>,
    pub children: Vec<XmlElement>,
}

impl XmlElement {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| a.value.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&XmlElement> {
        self.children
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn inner_text(&self, source: &str) -> String {
        if self.self_closing || self.tag_end > self.close_start || self.close_start > source.len() {
            String::new()
        } else {
            unescape(&source[self.tag_end..self.close_start])
        }
    }
}

pub(crate) fn parse_root(text: &str) -> Option<XmlElement> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut stack: Vec<XmlElement> = vec![XmlElement {
        name: "#document".to_string(),
        tag_end: 0,
        close_start: 0,
        self_closing: false,
        attributes: Vec::new(),
        children: Vec::new(),
    }];

    let mut at = 0usize;
    while at < text.len() {
        let Some(rel_lt) = text[at..].find('<') else {
            break;
        };
        let lt = at + rel_lt;
        let rest = &text[lt..];

        if rest.starts_with("<!--") {
            at = after(text, lt, "-->")?;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            at = after(text, lt, "]]>")?;
            continue;
        }
        if rest.starts_with("<?") {
            at = after(text, lt, "?>")?;
            continue;
        }
        if rest.starts_with("<!") {
            at = after_declaration(text, lt)?;
            continue;
        }
        if rest.starts_with("</") {
            let gt = after(text, lt, ">")?;
            let close_name = text[lt + 2..gt - 1].trim();
            if stack.len() <= 1 {
                return None;
            }
            let mut open = stack.pop()?;
            if !open.name.eq_ignore_ascii_case(close_name) {
                return None;
            }
            open.close_start = lt;
            stack.last_mut()?.children.push(open);
            at = gt;
            continue;
        }

        let (element, next_at) = parse_start_tag(text, lt)?;
        at = next_at;
        if element.self_closing {
            stack.last_mut()?.children.push(element);
        } else {
            stack.push(element);
        }
    }

    if stack.len() != 1 {
        return None;
    }

    let doc = stack.pop()?;
    doc.children.into_iter().find(|c| !c.name.is_empty())
}

fn after(text: &str, from: usize, marker: &str) -> Option<usize> {
    let idx = text[from..].find(marker)?;
    Some(from + idx + marker.len())
}

fn after_declaration(text: &str, lt: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = lt + 2;
    let mut quote: Option<u8> = None;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
        } else if bracket_depth > 0 && text[i..].starts_with("<!--") {
            i = after(text, i, "-->")?;
        } else if b == b'[' {
            bracket_depth += 1;
            i += 1;
        } else if b == b']' && bracket_depth > 0 {
            bracket_depth -= 1;
            i += 1;
        } else if b == b'>' && bracket_depth == 0 {
            return Some(i + 1);
        } else {
            i += 1;
        }
    }
    None
}

fn parse_start_tag(text: &str, lt: usize) -> Option<(XmlElement, usize)> {
    let mut at = lt + 1;
    let name_start = at;
    while at < text.len() {
        let ch = text[at..].chars().next()?;
        if ch.is_whitespace() || ch == '>' || ch == '/' {
            break;
        }
        at += ch.len_utf8();
    }
    let name = text[name_start..at].to_string();
    let mut attributes = Vec::new();

    loop {
        while at < text.len() {
            let ch = text[at..].chars().next()?;
            if !ch.is_whitespace() {
                break;
            }
            at += ch.len_utf8();
        }
        if at >= text.len() {
            return None;
        }

        if text[at..].starts_with('>') {
            let tag_end = at + 1;
            return Some((
                XmlElement {
                    name,
                    tag_end,
                    close_start: tag_end,
                    self_closing: false,
                    attributes,
                    children: Vec::new(),
                },
                tag_end,
            ));
        }

        if text[at..].starts_with("/>") {
            let tag_end = at + 2;
            return Some((
                XmlElement {
                    name,
                    tag_end,
                    close_start: tag_end,
                    self_closing: true,
                    attributes,
                    children: Vec::new(),
                },
                tag_end,
            ));
        }

        let attr_start = at;
        while at < text.len() {
            let ch = text[at..].chars().next()?;
            if ch == '=' || ch.is_whitespace() || ch == '>' || ch == '/' {
                break;
            }
            at += ch.len_utf8();
        }
        let attr_name = text[attr_start..at].to_string();

        while at < text.len() {
            let ch = text[at..].chars().next()?;
            if !ch.is_whitespace() {
                break;
            }
            at += ch.len_utf8();
        }
        if !text[at..].starts_with('=') {
            return None;
        }
        at += 1;
        while at < text.len() {
            let ch = text[at..].chars().next()?;
            if !ch.is_whitespace() {
                break;
            }
            at += ch.len_utf8();
        }
        let quote = text[at..].chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        at += 1;
        let val_start = at;
        let rel_end = text[val_start..].find(quote)?;
        let val_end = val_start + rel_end;
        attributes.push(XmlAttribute {
            name: attr_name,
            value: unescape(&text[val_start..val_end]),
        });
        at = val_end + 1;
    }
}

pub(crate) fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[allow(dead_code)]
pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
