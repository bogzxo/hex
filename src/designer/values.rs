//! The values of properties as the designer reads and writes them. A value is text in the layout file; here it is read
//! back as a plain literal (a number, a text, `vec(...)`, a list, an object, a name) without running anything. Whatever
//! is more than a literal (a call, a function, an expression) is [`Literal::Code`], which the designer shows as the code
//! it is and never evaluates, so reading a layout never executes it.

use horizon_hidl::{SyntaxToken, TokenKind, lex_lenient};

/// A value read from its text.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// `vec(a, b, ...)` of plain numbers.
    Vector(Vec<f64>),
    List(Vec<Literal>),
    Object(Vec<(String, Literal)>),
    /// A variable by name, such as the `panel` of `parent: panel`.
    Name(String),
    /// Anything that is more than a literal.
    Code,
}

impl Literal {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Number(n) => Some(*n as f32),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&str> {
        match self {
            Self::Name(name) => Some(name),
            _ => None,
        }
    }

    /// A vector of two numbers, or a single number for both.
    pub fn as_pair(&self) -> Option<(f32, f32)> {
        match self {
            Self::Vector(v) if v.len() >= 2 => Some((v[0] as f32, v[1] as f32)),
            Self::Number(n) => Some((*n as f32, *n as f32)),
            _ => None,
        }
    }

    /// Padding the way a layout writes it: one number for all four sides or `vec(left, top, right, bottom)`.
    pub fn as_insets(&self) -> Option<[f32; 4]> {
        match self {
            Self::Number(n) => Some([*n as f32; 4]),
            Self::Vector(v) if v.len() == 2 => Some([v[0] as f32, v[1] as f32, v[0] as f32, v[1] as f32]),
            Self::Vector(v) if v.len() == 4 => Some([v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32]),
            _ => None,
        }
    }

    /// A colour: `vec(r, g, b)` or `vec(r, g, b, a)` of 0 to 1, or a text such as `"#ff8800"`.
    pub fn as_color(&self) -> Option<[f32; 4]> {
        match self {
            Self::Vector(v) if v.len() == 3 => Some([v[0] as f32, v[1] as f32, v[2] as f32, 1.0]),
            Self::Vector(v) if v.len() == 4 => Some([v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32]),
            Self::Text(text) => horizon_core::Color::from_hex(text)
                .ok()
                .map(|color| [color.r, color.g, color.b, color.a]),
            _ => None,
        }
    }

    pub fn is_code(&self) -> bool {
        matches!(self, Self::Code)
    }
}

/// Reads a value from its text. A value that is not a plain literal is [`Literal::Code`].
pub fn parse_literal(text: &str) -> Literal {
    if let Some(found) = parse_hidl_forms(text) {
        return found;
    }
    let tokens: Vec<SyntaxToken> = lex_lenient(text)
        .into_iter()
        .filter(|token| !matches!(token.kind, TokenKind::Comment | TokenKind::EndOfFile))
        .collect();
    if tokens.is_empty() {
        return Literal::Code;
    }

    let mut at = 0;
    match literal(&tokens, &mut at, 0) {
        Some(value) if at == tokens.len() => value,
        _ => Literal::Code,
    }
}

/// The values the HIDL server's language writes that the layout scripts don't: `1600x900`, `(8, 4)`, `50px` and
/// `0xff8800`. Read as the numbers and colours they are, so a layout in that language places and paints like any.
fn parse_hidl_forms(text: &str) -> Option<Literal> {
    let text = text.trim();
    if text.is_empty() || text.len() > 96 {
        return None;
    }
    if text.starts_with("0x") || text.starts_with("0X") {
        return super::wire::parse_color_literal(text)
            .map(|rgba| Literal::Vector(rgba.iter().map(|component| f64::from(*component)).collect()));
    }
    if let Some((width, height)) = text.split_once('x') {
        if let (Ok(width), Ok(height)) = (width.parse::<u32>(), height.parse::<u32>()) {
            return Some(Literal::Vector(vec![f64::from(width), f64::from(height)]));
        }
    }
    if text.starts_with("0x") || text.starts_with("0X") {
        return super::wire::parse_color_literal(text)
            .map(|rgba| Literal::Vector(rgba.iter().map(|component| f64::from(*component)).collect()));
    }
    if let Some(number) = measure_number(text) {
        return Some(Literal::Number(number));
    }
    if text.starts_with('(') && text.ends_with(')') && text.len() >= 2 {
        let numbers: Option<Vec<f64>> = super::wire::split_arguments(&text[1..text.len() - 1])
            .iter()
            .map(|item| item.parse::<f64>().ok().or_else(|| measure_number(item)))
            .collect();
        return numbers.filter(|numbers| !numbers.is_empty()).map(Literal::Vector);
    }
    None
}

/// `50px`, `0.5s`, `90deg`: the number of a number with a unit.
fn measure_number(text: &str) -> Option<f64> {
    const UNITS: &[&str] = &["deg", "px", "em", "pt", "fr", "ms", "s", "%"];
    for unit in UNITS {
        if let Some(number) = text.strip_suffix(unit) {
            if number.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.') {
                if let Ok(value) = number.parse::<f64>() {
                    if value.is_finite() {
                        return Some(value);
                    }
                }
            }
        }
    }
    None
}

const MAX_DEPTH: usize = 24;

fn literal(tokens: &[SyntaxToken], at: &mut usize, depth: usize) -> Option<Literal> {
    if depth > MAX_DEPTH {
        return None;
    }
    let token = tokens.get(*at)?;
    match token.kind {
        TokenKind::Number => {
            *at += 1;
            Some(Literal::Number(token.number))
        }
        TokenKind::BinaryOperation if token.text == "-" || token.text == "+" => {
            let next = tokens.get(*at + 1)?;
            if next.kind != TokenKind::Number {
                return None;
            }
            *at += 2;
            Some(Literal::Number(if token.text == "-" { -next.number } else { next.number }))
        }
        TokenKind::TextLiteral => {
            *at += 1;
            Some(Literal::Text(token.text.clone()))
        }
        TokenKind::Boolean => {
            *at += 1;
            Some(Literal::Bool(token.text == "true"))
        }
        TokenKind::Null => {
            *at += 1;
            Some(Literal::Null)
        }
        TokenKind::Identifier => {
            // A name on its own, not the start of a call, a member or an expression
            let follows = tokens.get(*at + 1).map(|next| next.kind);
            if matches!(
                follows,
                Some(
                    TokenKind::OpenParenthesis
                        | TokenKind::Dot
                        | TokenKind::QuestionDot
                        | TokenKind::OpenSquare
                        | TokenKind::BinaryOperation
                        | TokenKind::Question
                        | TokenKind::Equals
                        | TokenKind::Arrow
                )
            ) {
                return None;
            }
            *at += 1;
            Some(Literal::Name(token.text.clone()))
        }
        TokenKind::Vector => {
            if tokens.get(*at + 1)?.kind != TokenKind::OpenParenthesis {
                return None;
            }
            *at += 2;
            let mut numbers = Vec::new();
            loop {
                let next = tokens.get(*at)?;
                match next.kind {
                    TokenKind::CloseParenthesis => {
                        *at += 1;
                        break;
                    }
                    TokenKind::Comma => *at += 1,
                    _ => match literal(tokens, at, depth + 1)? {
                        Literal::Number(n) => numbers.push(n),
                        _ => return None,
                    },
                }
            }
            Some(Literal::Vector(numbers))
        }
        TokenKind::OpenSquare => {
            *at += 1;
            let mut items = Vec::new();
            loop {
                let next = tokens.get(*at)?;
                match next.kind {
                    TokenKind::CloseSquare => {
                        *at += 1;
                        break;
                    }
                    TokenKind::Comma => *at += 1,
                    _ => items.push(literal(tokens, at, depth + 1)?),
                }
            }
            Some(Literal::List(items))
        }
        TokenKind::OpenCurly => {
            *at += 1;
            let mut entries = Vec::new();
            loop {
                let next = tokens.get(*at)?;
                match next.kind {
                    TokenKind::CloseCurly => {
                        *at += 1;
                        break;
                    }
                    TokenKind::Comma => *at += 1,
                    _ => {
                        if tokens.get(*at + 1)?.kind != TokenKind::Colon {
                            return None;
                        }
                        let key = next.text.clone();
                        *at += 2;
                        entries.push((key, literal(tokens, at, depth + 1)?));
                    }
                }
            }
            Some(Literal::Object(entries))
        }
        _ => None,
    }
}

/* Writing values the way the files of a game are written by hand */

/// A number with no more digits than it needs: `26.8`, not `26.800000`.
pub fn write_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let mut written = format!("{value:.4}");
    if written.contains('.') {
        written = written.trim_end_matches('0').trim_end_matches('.').to_owned();
    }
    if written == "-0" || written.is_empty() {
        written = "0".to_owned();
    }
    written
}

/// `vec(a, b, ...)`.
pub fn write_vector(values: &[f64]) -> String {
    let parts: Vec<String> = values.iter().map(|value| write_number(*value)).collect();
    format!("vec({})", parts.join(", "))
}

/// A text with quotes round it and what needs it escaped.
pub fn write_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Reads what somebody typed into a field as the value to write, by what kind of field it is. A number field takes a
/// number, a vector field numbers separated by commas or spaces, a text field anything, a choice one of its words.
pub fn from_field(field: Field, typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    match field {
        Field::Number => typed
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(write_number)
            .ok_or_else(|| format!("'{typed}' isn't a number")),
        Field::Vector(count) => {
            let inner = typed
                .strip_prefix("vec(")
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap_or(typed);
            let numbers: Vec<f64> = inner
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|part| !part.is_empty())
                .map(|part| part.parse::<f64>().ok().filter(|n| n.is_finite()))
                .collect::<Option<_>>()
                .ok_or_else(|| format!("'{typed}' isn't a list of numbers"))?;
            if numbers.len() == count {
                Ok(write_vector(&numbers))
            } else if numbers.len() == 1 && count > 1 {
                Ok(write_vector(&vec![numbers[0]; count]))
            } else {
                Err(format!("this takes {count} numbers, there are {}", numbers.len()))
            }
        }
        Field::Text => Ok(write_text(typed)),
        Field::TextAsTyped => Ok(write_text(
            &typed.replace("\\n", "\n"),
        )),
        Field::Bool => match typed.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Ok("true".to_owned()),
            "false" | "no" | "off" | "0" => Ok("false".to_owned()),
            _ => Err(format!("'{typed}' isn't true or false")),
        },
        Field::Word => {
            if typed.is_empty() {
                Err("a word is needed".to_owned())
            } else {
                Ok(write_text(typed))
            }
        }
        Field::Name => {
            if super::shape::is_valid_name(typed) {
                Ok(typed.to_owned())
            } else {
                Err(format!("'{typed}' can't be the name of a component"))
            }
        }
        Field::Code => {
            if typed.is_empty() {
                Err("write the value, or clear the property".to_owned())
            } else if horizon_hidl::check_syntax(&format!("let probe = {typed};")).is_ok() {
                Ok(typed.to_owned())
            } else {
                Err("that isn't code the layout can read".to_owned())
            }
        }
    }
}

/// How a property is typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Number,
    /// `vec(...)` of this many numbers.
    Vector(usize),
    Text,
    /// A text written with `\n` for a line break.
    TextAsTyped,
    Bool,
    /// One of a few words, written as a text.
    Word,
    /// A name of another component.
    Name,
    /// Anything that parses, written as typed.
    Code,
}
