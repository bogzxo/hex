//! JSON text that changes only where its value does. What nobody touched keeps its bytes: the order of the keys, the
//! indent, the line ends, escapes that weren't needed and numbers that no `f64` holds. `serde_json` reads and writes
//! the values, this finds where they stand in the text.

use std::collections::HashMap;
use std::io;
use std::ops::Range;

use serde::Serialize;
use serde_json::Value;
use serde_json::ser::{Formatter, PrettyFormatter};

/// How a text writes its JSON, read off the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// One step of indent, `None` for everything on one line.
    step: Option<String>,
    line_end: &'static str,
    colon: &'static str,
    /// Between two entries on one line.
    comma: &'static str,
    /// Letters outside of ASCII are escapes.
    ascii: bool,
}

impl Default for Form {
    /// As Jupyter writes a notebook.
    fn default() -> Self {
        Self { step: Some(" ".to_owned()), line_end: "\n", colon: ": ", comma: ", ", ascii: false }
    }
}

impl Form {
    /// The form of `object`, a whole file from its first brace on.
    #[must_use]
    pub fn of(object: &str) -> Self {
        let members = members(object);
        let Some(first) = members.first() else {
            return Self::default();
        };
        let lead = &object[1..first.whole.start];
        let after_key = &object[first.key_end..first.value.start];
        let between = members.get(1).map(|second| &object[first.value.end..second.whole.start]);
        let tight = between.map_or(!after_key.ends_with(' '), |between| between == ",");
        Self {
            step: lead.rfind('\n').map(|at| lead[at + 1..].to_owned()),
            line_end: if lead.contains("\r\n") { "\r\n" } else { "\n" },
            colon: if after_key.ends_with(' ') { ": " } else { ":" },
            comma: if tight { "," } else { ", " },
            ascii: object.is_ascii() && has_escaped_letters(object),
        }
    }

    /// `value` as this form writes it, on a line that begins with `indent`. The keys are in order, as Jupyter has them.
    #[must_use]
    pub fn write(&self, value: &Value, indent: &str) -> String {
        let value = sorted(value.clone());
        let mut bytes = Vec::new();
        let written = match &self.step {
            Some(step) => {
                value.serialize(&mut serde_json::Serializer::with_formatter(&mut bytes, PrettyFormatter::with_indent(step.as_bytes())))
            }
            None => {
                let line = OnOneLine { colon: self.colon, comma: self.comma };
                value.serialize(&mut serde_json::Serializer::with_formatter(&mut bytes, line))
            }
        };
        // Writing a value into memory doesn't fail, and serde_json writes only UTF-8.
        let mut text = written.ok().and_then(|()| String::from_utf8(bytes).ok()).unwrap_or_default();
        // A line break inside of a string is an escape, so each one here is between two entries.
        if self.step.is_some() && (!indent.is_empty() || self.line_end != "\n") {
            text = text.replace('\n', &format!("{}{indent}", self.line_end));
        }
        if self.ascii && !text.is_ascii() {
            let mut escaped = String::with_capacity(text.len() + text.len() / 4);
            for letter in text.chars() {
                if letter.is_ascii() {
                    escaped.push(letter);
                } else {
                    for unit in letter.encode_utf16(&mut [0; 2]) {
                        escaped.push_str(&format!("\\u{unit:04x}"));
                    }
                }
            }
            text = escaped;
        }
        text
    }

    /// An entry of an object whose lines begin with `indent`.
    #[must_use]
    pub fn entry(&self, key: &str, value: &Value, indent: &str) -> String {
        format!("{}{}{}", self.write(&Value::String(key.to_owned()), ""), self.colon, self.write(value, indent))
    }

    /// What stands before the first entry of a list or an object that had none, on a line that begins with `indent`.
    fn lead(&self, indent: &str) -> String {
        self.step.as_ref().map_or_else(String::new, |step| format!("{}{indent}{step}", self.line_end))
    }
}

/// `value` with the keys of each object in order, whatever order the maps of `serde_json` keep.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(key, value)| (key, sorted(value))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// Whether a letter outside of ASCII is written as an escape somewhere.
fn has_escaped_letters(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(found) = bytes[at..].iter().position(|byte| *byte == b'\\') {
        at += found;
        if bytes.get(at + 1) == Some(&b'u')
            && text.get(at + 2..at + 6).and_then(|code| u32::from_str_radix(code, 16).ok()).is_some_and(|code| code >= 0x80)
        {
            return true;
        }
        at = (at + 2).min(bytes.len());
    }
    false
}

struct OnOneLine {
    colon: &'static str,
    comma: &'static str,
}

impl OnOneLine {
    fn next(&self, to: &mut (impl io::Write + ?Sized), first: bool) -> io::Result<()> {
        if first { Ok(()) } else { to.write_all(self.comma.as_bytes()) }
    }
}

impl Formatter for OnOneLine {
    fn begin_array_value<W: ?Sized + io::Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        self.next(to, first)
    }

    fn begin_object_key<W: ?Sized + io::Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        self.next(to, first)
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, to: &mut W) -> io::Result<()> {
        to.write_all(self.colon.as_bytes())
    }
}

/// An entry of an object: where all of it, its key and its value stand in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub key: String,
    key_end: usize,
    pub value: Range<usize>,
    pub whole: Range<usize>,
}

/// The entries of `object`, the text of one from brace to brace. The text has to be JSON.
#[must_use]
pub fn members(object: &str) -> Vec<Member> {
    let bytes = object.as_bytes();
    let mut members = Vec::new();
    let mut at = after_space(bytes, 1);
    while bytes.get(at) == Some(&b'"') {
        let key_end = end_of_value(bytes, at);
        let start = after_space(bytes, after_space(bytes, key_end) + 1);
        let end = end_of_value(bytes, start);
        members.push(Member {
            key: serde_json::from_str(&object[at..key_end]).unwrap_or_default(),
            key_end,
            value: start..end,
            whole: at..end,
        });
        at = after_space(bytes, after_space(bytes, end) + 1);
    }
    members
}

/// Where the entries of `list` stand, the text of one from bracket to bracket. The text has to be JSON.
#[must_use]
pub fn elements(list: &str) -> Vec<Range<usize>> {
    let bytes = list.as_bytes();
    let mut elements = Vec::new();
    let mut at = after_space(bytes, 1);
    while at < bytes.len() && bytes[at] != b']' {
        let end = end_of_value(bytes, at);
        elements.push(at..end);
        at = after_space(bytes, after_space(bytes, end) + 1);
    }
    elements
}

/// The first place from `at` on that isn't white space.
#[must_use]
pub fn after_space(bytes: &[u8], at: usize) -> usize {
    let rest = bytes.get(at..).unwrap_or_default();
    at + rest.iter().position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r')).unwrap_or(rest.len())
}

/// Where the value ends that begins at `at`.
fn end_of_value(bytes: &[u8], mut at: usize) -> usize {
    let mut open = 0_usize;
    while let Some(byte) = bytes.get(at) {
        match byte {
            b'"' => {
                at += 1;
                while let Some(found) = bytes[at..].iter().position(|byte| matches!(byte, b'"' | b'\\')) {
                    at += found;
                    if bytes[at] == b'"' {
                        break;
                    }
                    at = (at + 2).min(bytes.len());
                }
                at += 1;
                if open == 0 {
                    break;
                }
            }
            b'{' | b'[' => {
                open += 1;
                at += 1;
            }
            // The end of what a number, `true` or `null` stands in.
            b'}' | b']' if open == 0 => break,
            b'}' | b']' => {
                open -= 1;
                at += 1;
                if open == 0 {
                    break;
                }
            }
            b',' | b' ' | b'\t' | b'\n' | b'\r' if open == 0 => break,
            _ => at += 1,
        }
    }
    at.min(bytes.len())
}

/// An entry of a list or an object as it will stand in the text, and which one of the text it was.
pub struct Entry {
    pub was: Option<usize>,
    pub text: String,
}

/// `outer`, the text of a list or an object, with other `entries`. Those of the text stand at `spots`. What was between
/// two entries stays there as long as they are neighbours. `indent` is what the line of the last bracket begins with.
#[must_use]
pub fn with_entries(outer: &str, spots: &[Range<usize>], entries: &[Entry], indent: &str, form: &Form) -> String {
    let (open, close) = (&outer[..1], &outer[outer.len() - 1..]);
    if entries.is_empty() {
        return format!("{open}{close}");
    }
    let (lead, usual, tail) = if let (Some(first), Some(last)) = (spots.first(), spots.last()) {
        let lead = &outer[1..first.start];
        let usual = match spots.get(1) {
            Some(second) => outer[first.end..second.start].to_owned(),
            None if lead.contains('\n') => format!(",{lead}"),
            None => form.comma.to_owned(),
        };
        (lead.to_owned(), usual, outer[last.end..outer.len() - 1].to_owned())
    } else {
        let lead = form.lead(indent);
        let usual = if lead.is_empty() { form.comma.to_owned() } else { format!(",{lead}") };
        let tail = if lead.is_empty() { String::new() } else { format!("{}{indent}", form.line_end) };
        (lead, usual, tail)
    };
    let mut text = String::with_capacity(outer.len());
    text.push_str(open);
    text.push_str(&lead);
    for (at, entry) in entries.iter().enumerate() {
        if at > 0 {
            match (entries[at - 1].was, entry.was) {
                (Some(before), Some(this)) if before + 1 == this => text.push_str(&outer[spots[before].end..spots[this].start]),
                _ => text.push_str(&usual),
            }
        }
        text.push_str(&entry.text);
    }
    text.push_str(&tail);
    text.push_str(close);
    text
}

/// What the lines of the entries of `outer` begin with. Entries on the line of their bracket have its `indent`.
#[must_use]
pub fn inner_indent<'a>(outer: &'a str, first: Option<usize>, indent: &str, form: &Form) -> std::borrow::Cow<'a, str> {
    match first {
        Some(first) => match outer[1..first].rfind('\n') {
            Some(at) => outer[at + 2..first].into(),
            None => indent.to_owned().into(),
        },
        None => format!("{indent}{}", form.step.as_deref().unwrap_or_default()).into(),
    }
}

/// `text`, which holds the value `was`, with the value `now`.
#[must_use]
pub fn changed(text: &str, was: &Value, now: &Value, indent: &str, form: &Form) -> String {
    match (was, now) {
        _ if was == now => text.to_owned(),
        (Value::Object(was), Value::Object(now)) if text.starts_with('{') => {
            let members = members(text);
            let inner = inner_indent(text, members.first().map(|first| first.whole.start), indent, form);
            let mut entries: Vec<Entry> = Vec::with_capacity(now.len());
            for (at, member) in members.iter().enumerate() {
                if let (Some(was), Some(now)) = (was.get(&member.key), now.get(&member.key)) {
                    let value = changed(&text[member.value.clone()], was, now, &inner, form);
                    entries.push(Entry { was: Some(at), text: format!("{}{value}", &text[member.whole.start..member.value.start]) });
                }
            }
            let in_order = members.is_sorted_by(|a, b| a.key <= b.key);
            for (key, value) in now.iter().filter(|(key, _)| !was.contains_key(*key)) {
                let entry = Entry { was: None, text: form.entry(key, value, &inner) };
                // Among keys in order a new one stands in its place, else at the end.
                let after = |entry: &Entry| entry.was.is_some_and(|at| members[at].key > *key);
                let at = entries.iter().position(after).filter(|_| in_order).unwrap_or(entries.len());
                entries.insert(at, entry);
            }
            let spots: Vec<Range<usize>> = members.into_iter().map(|member| member.whole).collect();
            with_entries(text, &spots, &entries, indent, form)
        }
        (Value::Array(was), Value::Array(now)) if text.starts_with('[') => {
            let spots = elements(text);
            let inner = inner_indent(text, spots.first().map(|first| first.start), indent, form);
            let as_it_was = |at: usize| Entry { was: Some(at), text: text[spots[at].clone()].to_owned() };
            let least = was.len().min(now.len());
            let front = (0..least).take_while(|&at| was[at] == now[at]).count();
            let back = (1..=least - front).take_while(|&at| was[was.len() - at] == now[now.len() - at]).count();
            let mut entries: Vec<Entry> = (0..front).map(as_it_was).collect();
            let (old, new) = (front..was.len() - back, front..now.len() - back);
            // Lines of a source are found again by what they say.
            let known: HashMap<&str, usize> = old.clone().filter_map(|at| Some((was[at].as_str()?, at))).collect();
            for at in new.clone() {
                let same = now[at].as_str().and_then(|line| known.get(line));
                entries.push(match same {
                    Some(&same) => as_it_was(same),
                    None if old.len() == new.len() => {
                        Entry { was: Some(at), text: changed(&text[spots[at].clone()], &was[at], &now[at], &inner, form) }
                    }
                    None => Entry { was: None, text: form.write(&now[at], &inner) },
                });
            }
            entries.extend((was.len() - back..was.len()).map(as_it_was));
            with_entries(text, &spots, &entries, indent, form)
        }
        _ => form.write(now, indent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edited(text: &str, now: &Value) -> String {
        let was: Value = serde_json::from_str(text).expect("is JSON");
        let after = changed(text, &was, now, "", &Form::of(text));
        assert_eq!(serde_json::from_str::<Value>(&after).expect("stays JSON"), *now, "{after}");
        after
    }

    #[test]
    fn values_are_found_in_the_text() {
        let text = r#"{ "a" : [1 ,{"b":"}\"]"} , null],"c\n":-1.5e3 , "d":{}, "e":""}"#;
        let found: Vec<(String, &str)> = members(text).into_iter().map(|member| (member.key, &text[member.value])).collect();
        let wanted = [("a", r#"[1 ,{"b":"}\"]"} , null]"#), ("c\n", "-1.5e3"), ("d", "{}"), ("e", r#""""#)];
        assert_eq!(found, wanted.map(|(key, value)| (key.to_owned(), value)));
        let list = found[0].1;
        let entries: Vec<&str> = elements(list).into_iter().map(|at| &list[at]).collect();
        assert_eq!(entries, ["1", r#"{"b":"}\"]"}"#, "null"]);
        assert!(members("{ }").is_empty() && elements("[\n]").is_empty());
    }

    #[test]
    fn one_value_changes_and_the_rest_keeps_its_bytes() {
        let text = "{\"z\" :1.0,\t\"a\":[ 1, 2.50 ,3 ],\n \"k\": \"\\u0041\"}";
        assert_eq!(edited(text, &json!({"z": 1.0, "a": [1, 2.5, 4], "k": "A"})), text.replace("3 ]", "4 ]"));
        assert_eq!(edited(text, &json!({"z": 1.0, "a": [1, 2.5, 3], "k": "B"})), text.replace("\\u0041", "B"));
        assert_eq!(edited(text, &json!({"a": [1, 2.5, 3], "k": "A"})), "{\"a\":[ 1, 2.50 ,3 ],\n \"k\": \"\\u0041\"}");
        assert_eq!(edited(text, &json!({"z": 1.0, "k": "A"})), "{\"z\" :1.0,\t\"k\": \"\\u0041\"}");
    }

    #[test]
    fn what_is_new_takes_the_form_of_the_text() {
        let text = "{\n\t\"a\": 1,\n\t\"c\": {}\n}";
        assert_eq!(edited(text, &json!({"a": 1, "b": 2, "c": {}})), "{\n\t\"a\": 1,\n\t\"b\": 2,\n\t\"c\": {}\n}");
        assert_eq!(edited(text, &json!({"a": 1, "c": {"d": [1]}})), "{\n\t\"a\": 1,\n\t\"c\": {\n\t\t\"d\": [\n\t\t\t1\n\t\t]\n\t}\n}");
        assert_eq!(edited("{\"b\": 1, \"a\": 2}", &json!({"b": 1, "a": 2, "aa": [1, 2]})), "{\"b\": 1, \"a\": 2, \"aa\": [1, 2]}");
        assert_eq!(edited("{\"b\":1,\"c\":[]}", &json!({"b": 1, "c": [1, {"d": 2}]})), "{\"b\":1,\"c\":[1,{\"d\":2}]}");
        assert_eq!(edited("{\"a\": \"\\u00e4\"}", &json!({"a": "ö𝄞\u{7f}"})), "{\"a\": \"\\u00f6\\ud834\\udd1e\u{7f}\"}");
        assert_eq!(edited("{\"a\": \"\\\\u00e4\"}", &json!({"a": "ö"})), "{\"a\": \"ö\"}", "that was no escape");
    }

    #[test]
    fn a_line_between_others_leaves_them_as_they_are() {
        let text = "{\n  \"s\": [\n    \"\\u003ca\\n\",\n    \"b\\n\",\n    \"\\u003cc\"\n  ]\n}";
        let after = edited(text, &json!({"s": ["<a\n", "new\n", "b\n", "<c\n", "d"]}));
        let wanted = "{\n  \"s\": [\n    \"\\u003ca\\n\",\n    \"new\\n\",\n    \"b\\n\",\n    \"<c\\n\",\n    \"d\"\n  ]\n}";
        assert_eq!(after, wanted);
        assert_eq!(edited(text, &json!({"s": []})), "{\n  \"s\": []\n}");
    }
}
