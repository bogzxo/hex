//! What the AI edit (`Ctrl+I`) and the edit predictions ask a model, without the window: the model
//! that answers, the prompt, the request to each kind of server and the reading of the answer.
//!
//! Every function here blocks, so the host runs them on a thread (`src/app/ai_edit.rs`).

use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::driver;
use super::providers::LocalSetup;

/// The model that does the edits, as the settings name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditModel {
    /// The llama.cpp server of Hex's own setup.
    LlamaCpp(LocalSetup),
    Ollama {
        url: String,
        model: String,
    },
    /// An OpenAI compatible server.
    OpenAi {
        url: String,
        model: String,
        key: Option<String>,
    },
}

impl EditModel {
    /// `Model: ...` as the box says it.
    pub fn label(&self) -> String {
        match self {
            Self::LlamaCpp(setup) => {
                let name = std::path::Path::new(setup.model.trim())
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|n| !n.is_empty());
                match name {
                    Some(name) => format!("{name} (llama.cpp)"),
                    None => "llama.cpp".to_owned(),
                }
            }
            Self::Ollama { model, .. } => format!("{model} (Ollama)"),
            Self::OpenAi { model, .. } => model.clone(),
        }
    }
}

/// One instruction to a model that follows them.
#[derive(Debug, Clone)]
pub struct ChatAsk {
    pub system: String,
    pub user: String,
    pub temperature: f32,
    pub max_tokens: u32,
    /// `low`, `medium`, `high` or empty.
    pub effort: String,
}

/// Asks a chat model and gives its words. `notice` hears of a server being started.
pub fn complete_chat(
    model: &EditModel,
    ask: &ChatAsk,
    notice: &dyn Fn(String),
    cancel: &AtomicBool,
) -> Result<String, String> {
    match model {
        EditModel::LlamaCpp(setup) => driver::local_complete(
            setup,
            &ask.system,
            &ask.user,
            ask.temperature,
            ask.max_tokens,
            &ask.effort,
            notice,
            cancel,
        ),
        EditModel::Ollama { url, model } => {
            let body = json!({
                "model": model,
                "stream": false,
                "messages": [
                    { "role": "system", "content": ask.system },
                    { "role": "user", "content": ask.user },
                ],
                "options": { "temperature": ask.temperature, "num_predict": ask.max_tokens },
            });
            let raw = driver::post_json_url(url, "/api/chat", &body.to_string(), None, cancel)
                .map_err(|why| ollama_words(&why, model))?;
            let value: Value = serde_json::from_str(&raw).map_err(|_| bad_answer(&raw))?;
            value
                .pointer("/message/content")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| bad_answer(&raw))
        }
        EditModel::OpenAi { url, model, key } => {
            let body = json!({
                "model": model,
                "stream": false,
                "temperature": ask.temperature,
                "max_tokens": ask.max_tokens,
                "messages": [
                    { "role": "system", "content": ask.system },
                    { "role": "user", "content": ask.user },
                ],
            });
            let path = endpoint_path(url, "/chat/completions", "/v1/chat/completions");
            let raw = driver::post_json_url(url, path, &body.to_string(), key.as_deref(), cancel)?;
            driver::chat_completion_text(&raw).ok_or_else(|| bad_answer(&raw))
        }
    }
}

/// A server's address is its endpoint already when it ends in the path of one, else the usual path
/// goes after it.
fn endpoint_path(url: &str, ends_with: &str, usual: &'static str) -> &'static str {
    if url.trim_end_matches('/').ends_with(ends_with) {
        ""
    } else {
        usual
    }
}

fn ollama_words(why: &str, model: &str) -> String {
    if why.contains("404") {
        format!("Ollama has no model called {model}. Pull it with ollama pull {model}.")
    } else {
        why.to_owned()
    }
}

fn bad_answer(raw: &str) -> String {
    let mut text: String = raw.chars().take(120).collect();
    if raw.chars().count() > 120 {
        text.push('…');
    }
    format!("the server's answer made no sense: {text}")
}

/// Code before and after the caret, for a model that fills in the middle.
#[derive(Debug, Clone)]
pub struct Infill {
    pub prefix: String,
    pub suffix: String,
    pub max_tokens: u32,
    pub temperature: f32,
}

/// What the model would put at the caret. `Ok("")` when it has nothing to add.
pub fn complete_infill(
    model: &EditModel,
    infill: &Infill,
    notice: &dyn Fn(String),
    cancel: &AtomicBool,
) -> Result<String, String> {
    match model {
        EditModel::LlamaCpp(setup) => {
            let port = driver::ensure_local(setup, notice, cancel)?;
            let body = json!({
                "input_prefix": infill.prefix,
                "input_suffix": infill.suffix,
                "n_predict": infill.max_tokens,
                "temperature": infill.temperature,
                "cache_prompt": true,
            });
            let raw = driver::post_json_url(
                &format!("http://127.0.0.1:{port}"),
                "/infill",
                &body.to_string(),
                None,
                cancel,
            )
            .map_err(|why| format!("Llama.cpp stopped: {why}"))?;
            let value: Value = serde_json::from_str(&raw).map_err(|_| bad_answer(&raw))?;
            Ok(value
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned())
        }
        EditModel::Ollama { url, model } => {
            let body = json!({
                "model": model,
                "prompt": infill.prefix,
                "suffix": infill.suffix,
                "stream": false,
                "options": { "temperature": infill.temperature, "num_predict": infill.max_tokens },
            });
            let raw = driver::post_json_url(url, "/api/generate", &body.to_string(), None, cancel)
                .map_err(|why| ollama_words(&why, model))?;
            let value: Value = serde_json::from_str(&raw).map_err(|_| bad_answer(&raw))?;
            Ok(value
                .get("response")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned())
        }
        EditModel::OpenAi { url, model, key } => {
            let body = json!({
                "model": model,
                "prompt": infill.prefix,
                "suffix": infill.suffix,
                "max_tokens": infill.max_tokens,
                "temperature": infill.temperature,
                "stream": false,
            });
            let path = endpoint_path(url, "/completions", "/v1/completions");
            let raw = driver::post_json_url(url, path, &body.to_string(), key.as_deref(), cancel)?;
            let value: Value = serde_json::from_str(&raw).map_err(|_| bad_answer(&raw))?;
            Ok(value
                .pointer("/choices/0/text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned())
        }
    }
}

/// The quick actions of the AI menu (C# `HexAiEditGlue.QuickActions`) and what each asks.
pub const QUICK_ACTIONS: [&str; 5] = ["fix", "document", "simplify", "errors", "faster"];

/// The instruction a quick action stands for.
pub fn quick_instruction(action: &str) -> Option<&'static str> {
    Some(match action {
        "fix" => "Fix the problems in this code.",
        "document" => {
            "Add documentation comments to this code, in the style the file already uses."
        }
        "simplify" => "Simplify this code without changing what it does.",
        "errors" => "Add error handling to this code where it can fail.",
        "faster" => "Make this code faster without changing what it does.",
        _ => return None,
    })
}

/// The words of the system and the user turn for an edit. `before` and `after` are the code around
/// the target, for context only.
pub fn edit_prompt(
    file: &str,
    before: &str,
    target: &str,
    after: &str,
    instruction: &str,
    earlier: &[(String, String)],
) -> (String, String) {
    let system = "You rewrite a piece of code for a programmer. You are given the code before it, the code to rewrite, the code after it and an instruction. Answer with the rewritten code only, in one fenced code block, with no commentary. Keep the indentation and the style of the file. Never repeat the code before or after.";
    let mut user = String::new();
    user.push_str(&format!("File: {file}\n\n"));
    if !before.trim().is_empty() {
        user.push_str(&format!(
            "Code before (context, do not repeat):\n```\n{before}\n```\n\n"
        ));
    }
    user.push_str(&format!("Code to rewrite:\n```\n{target}\n```\n\n"));
    if !after.trim().is_empty() {
        user.push_str(&format!(
            "Code after (context, do not repeat):\n```\n{after}\n```\n\n"
        ));
    }
    for (asked, answered) in earlier {
        user.push_str(&format!(
            "Earlier instruction: {asked}\nWhat you answered:\n```\n{answered}\n```\n\n"
        ));
    }
    user.push_str(&format!("Instruction: {instruction}"));
    (system.to_owned(), user)
}

/// The code of a model's answer: the first fenced block, or the whole answer when it has no fence.
/// `None` when it has no code at all.
pub fn extract_code(answer: &str) -> Option<String> {
    let text = answer.replace("\r\n", "\n");
    let code = match text.find("```") {
        Some(open) => {
            let after = &text[open + 3..];
            // the rest of the opening line is the language
            let body = after.split_once('\n').map_or("", |(_, rest)| rest);
            match body.find("```") {
                Some(close) => body[..close].trim_end_matches('\n').to_owned(),
                // an answer cut short inside its block still has the code so far
                None => body.trim_end_matches('\n').to_owned(),
            }
        }
        None => text.trim_matches('\n').to_owned(),
    };
    (!code.trim().is_empty()).then_some(code)
}

/// The words in front of a prediction that repeat what is already before the caret are cut, and a
/// prediction that only repeats what follows is dropped.
pub fn tidy_prediction(prediction: &str, line_before: &str, rest_of_line: &str) -> Option<String> {
    let mut text = prediction.replace("\r\n", "\n");
    if text.trim().is_empty() {
        return None;
    }
    // some servers give back the prefix's last line
    if !line_before.trim().is_empty()
        && let Some(stripped) = text.strip_prefix(line_before)
    {
        text = stripped.to_owned();
    }
    if !rest_of_line.trim().is_empty() && text.trim() == rest_of_line.trim() {
        return None;
    }
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_is_the_first_fenced_block() {
        let answer = "Here you go:\n```rust\nfn a() {}\n```\nDone.";
        assert_eq!(extract_code(answer).as_deref(), Some("fn a() {}"));
    }

    #[test]
    fn an_answer_without_fences_is_taken_whole() {
        assert_eq!(extract_code("let x = 1;\n").as_deref(), Some("let x = 1;"));
        assert_eq!(extract_code("  \n"), None);
    }

    #[test]
    fn a_block_cut_short_still_gives_its_code() {
        assert_eq!(extract_code("```\nfn a() {\n").as_deref(), Some("fn a() {"));
    }

    #[test]
    fn a_prediction_that_repeats_the_line_is_cut() {
        assert_eq!(
            tidy_prediction("let x = 1;", "let x", "").as_deref(),
            Some(" = 1;")
        );
        assert_eq!(tidy_prediction("let x", "let x", "").as_deref(), None);
        assert_eq!(tidy_prediction(")", "f(", ")").as_deref(), None);
    }

    #[test]
    fn urls_are_split() {
        assert_eq!(
            driver::split_url("http://localhost:11434/").unwrap(),
            ("localhost".to_owned(), 11434, String::new())
        );
        assert_eq!(
            driver::split_url("http://10.0.0.2:8080/api").unwrap(),
            ("10.0.0.2".to_owned(), 8080, "/api".to_owned())
        );
        assert!(driver::split_url("https://x.example").is_err());
    }

    #[test]
    fn the_prompt_names_the_file_and_the_instruction() {
        let (system, user) = edit_prompt("a.rs", "fn a() {", "x", "}", "Rename x", &[]);
        assert!(system.contains("one fenced code block"));
        assert!(user.contains("File: a.rs") && user.ends_with("Instruction: Rename x"));
    }
}
