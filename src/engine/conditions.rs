//! The conditions of `@when(…)`, which say whether the inspector shows a parameter: names of the other parameters,
//! `==`, `!=`, `!`, `&&`, `||` and brackets. What the check of the language refuses has no answer here.

use super::document::{as_document, measure, unquote};

/// What a parameter has now, as a document writes it, and the cases of its enum.
pub(super) type Now<'a> = (&'a str, Option<&'a [String]>);

/// Whether `condition` is so with the values that `value` has for the names. `None` where that can't be told, as with a
/// name or a word that isn't there, or a value nobody has given yet.
pub(super) fn holds<'a>(condition: &str, value: &dyn Fn(&str) -> Option<Now<'a>>) -> Option<bool> {
    let mut reader = Reader { rest: condition, value };
    let result = reader.either()?;
    reader.rest.trim().is_empty().then_some(result)
}

struct Reader<'c, 'v, 'a> {
    rest: &'c str,
    value: &'v dyn Fn(&str) -> Option<Now<'a>>,
}

impl<'c> Reader<'c, '_, '_> {
    fn takes(&mut self, sign: &str) -> bool {
        let rest = self.rest.trim_start().strip_prefix(sign);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// A name, a number or a text in its quotes.
    fn word(&mut self) -> Option<&'c str> {
        let rest = self.rest.trim_start();
        let end = if rest.starts_with('"') {
            let mut escaped = false;
            let closes = |(_, ch): &(usize, char)| {
                let closes = *ch == '"' && !escaped;
                escaped = *ch == '\\' && !escaped;
                closes
            };
            rest.char_indices().skip(1).find(closes)?.0 + 1
        } else {
            let sign = usize::from(rest.starts_with('-'));
            let more = |ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '.' | '%'));
            rest[sign..].find(more).map_or(rest.len(), |at| sign + at)
        };
        let word = &rest[..end];
        self.rest = &rest[end..];
        (!word.is_empty()).then_some(word)
    }

    /// Both sides are read even if the first decides, since one that can't be told makes all of it unknown.
    fn either(&mut self) -> Option<bool> {
        let mut result = self.both()?;
        while self.takes("||") {
            result |= self.both()?;
        }
        Some(result)
    }

    fn both(&mut self) -> Option<bool> {
        let mut result = self.one()?;
        while self.takes("&&") {
            result &= self.one()?;
        }
        Some(result)
    }

    fn one(&mut self) -> Option<bool> {
        let mut turned = false;
        while self.takes("!") {
            turned = !turned;
        }
        if self.takes("(") {
            let result = self.either()?;
            return self.takes(")").then_some(result != turned);
        }
        let name = self.word()?;
        let now = (self.value)(name)?;
        let equal = if turned { None } else { ["==", "!="].into_iter().find(|sign| self.takes(sign)) };
        let Some(sign) = equal else {
            return Some(is_true(now.0)? != turned);
        };
        Some(is_same(now, self.word()?)? == (sign == "=="))
    }
}

fn is_true(value: &str) -> Option<bool> {
    value.trim().parse().ok()
}

fn is_same((now, words): Now<'_>, wanted: &str) -> Option<bool> {
    let now = now.trim();
    if let Some(words) = words {
        // A scene may have a case in quotes.
        return words.iter().any(|word| word == wanted).then(|| as_document(&unquote(now)) == wanted);
    }
    if wanted.starts_with('"') {
        return now.starts_with('"').then(|| unquote(now) == unquote(wanted));
    }
    if let (Some(now), Some(wanted)) = (is_true(now), is_true(wanted)) {
        return Some(now == wanted);
    }
    // A duration is written in seconds or in thousandths of one.
    let in_ms = |(number, unit)| if unit == "s" { (number * 1000.0, "ms") } else { (number, unit) };
    let ((now, unit), (wanted, other)) = (in_ms(measure(now)?), in_ms(measure(wanted)?));
    (unit == other).then_some((now - wanted).abs() <= f32::EPSILON * now.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list is shared with the check of the language, so that both read a condition in the same way.
    #[test]
    fn a_condition_is_worked_out_as_the_language_does() {
        let list = include_str!("../../../hidl/rust/crates/hidl-compiler/tests/conditions.tsv");
        let rows = list.lines().filter(|line| !line.is_empty() && !line.starts_with('#'));
        let rows: Vec<Vec<&str>> = rows.map(|line| line.split('\t').collect()).collect();
        let cases = |kind: &str| -> Option<Vec<String>> {
            let (_, cases) = kind.strip_suffix('}')?.split_once('{')?;
            Some(cases.split(',').map(|case| case.trim().to_owned()).collect())
        };
        let mut values = vec![("wait", None, "0.3s")];
        let mut conditions = 0;
        for row in &rows {
            match row[..] {
                ["value", name, kind, now] => values.push((name, cases(kind), now)),
                [condition, wanted] => {
                    let wanted = match wanted {
                        "yes" => Some(true),
                        "no" => Some(false),
                        "wrong" => None,
                        _ => panic!("{wanted:?} is no answer to {condition}"),
                    };
                    assert_eq!(holds(condition, &|name| value(&values, name)), wanted, "{condition}");
                    conditions += 1;
                }
                _ => panic!("a row of another form: {row:?}"),
            }
        }
        assert!(conditions > 0 && values.iter().any(|(_, cases, _)| cases.is_some()), "the list has all of it");

        // The list has no durations, and an empty condition would be no row.
        for (condition, wanted) in [
            ("wait == 300ms && wait != 301ms", Some(true)),
            ("wait == 0.3s", Some(true)),
            ("wait == 0.3", None),
            ("", None),
        ] {
            assert_eq!(holds(condition, &|name| value(&values, name)), wanted, "{condition}");
        }
    }

    fn value<'a>(values: &'a [(&str, Option<Vec<String>>, &'a str)], name: &str) -> Option<Now<'a>> {
        values.iter().find(|(known, ..)| *known == name).map(|(_, cases, now)| (*now, cases.as_deref()))
    }
}
