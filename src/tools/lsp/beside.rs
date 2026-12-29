//! More than one language server for a document.
//!
//! One server has a document. Others can be there beside it, such as the one of Tailwind CSS, which knows the classes in a file of
//! React, or the one of TypeScript for the script in a component of Vue. All of them get its text. What is asked about a place goes to
//! all that are ready, and the answers are put together. What is about the whole file, such as formatting, stays with the first one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use horizon_tooling::{Answer, CodeDiagnostic, LanguageServer, PendingRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Edited, InFlightRequest, LspManager, LspRequestKind, RequestId, doc_key};
use crate::tools::catalog::LanguageServerSpec;

/// The longest that an answer waits for those of the other servers.
const LONGEST: Duration = Duration::from_secs(1);
const MARK: &str = "hexServer";

/// A server that asks another one through Hex, as the one of Vue asks the one of TypeScript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forwards {
    /// The notification with the questions. Each is a number, a command and its arguments.
    pub asks: String,
    /// The notification that takes the answers back, each with the number.
    pub answers: String,
    /// The server that is asked, by its name in the catalog.
    pub to: String,
    /// Its command that takes a command and its arguments.
    pub command: String,
}

/// A question on its way.
pub(super) struct Forwarded {
    from: String,
    number: Value,
    answers: String,
    pending: PendingRequest,
}

/// The same question at another server.
pub(super) struct Rest {
    key: String,
    pending: PendingRequest,
    answer: Option<Answer>,
}

/// The problems of a file by the server that found them.
pub(super) struct Problems {
    pub(super) path: PathBuf,
    by: Vec<(String, Vec<CodeDiagnostic>)>,
    pub(super) all: Vec<CodeDiagnostic>,
}

impl Problems {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, by: Vec::new(), all: Vec::new() }
    }

    /// Takes what a server says now in place of what it said before. `false` when nothing is left.
    pub(super) fn put(&mut self, key: &str, found: Vec<CodeDiagnostic>) -> bool {
        match self.by.iter_mut().find(|(by, _)| by == key) {
            Some((_, before)) => *before = found,
            None => self.by.push((key.to_owned(), found)),
        }
        self.all = self.by.iter().flat_map(|(_, found)| found).cloned().collect();
        !self.all.is_empty()
    }
}

impl InFlightRequest {
    /// The answer, once all servers have given theirs or have taken too long.
    pub(super) fn take_answer(&mut self) -> Option<Answer> {
        if self.answer.is_none() {
            self.answer = self.pending.try_take();
        }
        for rest in &mut self.rest {
            if rest.answer.is_none() {
                rest.answer = rest.pending.try_take();
            }
        }
        if self.asked.elapsed() <= LONGEST && self.rest.iter().any(|rest| rest.answer.is_none()) {
            return None;
        }
        let first = self.answer.take()?;
        Some(self.rest.drain(..).fold(first, |all, rest| match rest.answer {
            Some(more) => together(all, more, &rest.key),
            None => {
                rest.pending.discard();
                all
            }
        }))
    }
}

/// Whether an answer says nothing.
fn is_empty(answer: &Answer) -> bool {
    match answer {
        Answer::Failed(_) | Answer::Completions(None) | Answer::Hover(None) | Answer::Signature(None) | Answer::PrepareRename(None) | Answer::Rename(None) => true,
        Answer::Completions(Some(found)) => found.items.is_empty(),
        Answer::Places(places) => places.is_empty(),
        _ => false,
    }
}

/// Puts what the server `key` says to what others said.
fn together(all: Answer, more: Answer, key: &str) -> Answer {
    match (all, more) {
        (Answer::Cancelled, _) => Answer::Cancelled,
        (all, Answer::Completions(Some(mut more))) => {
            for item in &mut more.items {
                // It is asked for the rest of the item, which the others don't know.
                item.resolve_item = item.resolve_item.take().map(|item| json!({ MARK: key, "item": item }));
            }
            let Answer::Completions(Some(mut all)) = all else { return Answer::Completions(Some(more)) };
            all.items.append(&mut more.items);
            all.incomplete |= more.incomplete;
            Answer::Completions(Some(all))
        }
        (Answer::Hover(Some(all)), Answer::Hover(Some(more))) => Answer::Hover(Some(format!("{all}\n\n---\n\n{more}"))),
        (Answer::Places(mut all), Answer::Places(more)) => {
            for place in more {
                if !all.contains(&place) {
                    all.push(place);
                }
            }
            Answer::Places(all)
        }
        (all, more) if is_empty(&all) && (!is_empty(&more) || !matches!(more, Answer::Failed(_))) => more,
        (all, _) => all,
    }
}

/// The server that offered an item of the list and the item as it came from there. `None` for one of the first server.
pub(super) fn from_beside(item: &Value) -> Option<(&str, &Value)> {
    Some((item.get(MARK)?.as_str()?, item.get("item")?))
}

impl LspManager {
    /// Opens a document that has a server in one more, which runs in `root`. `lines` is its text now.
    pub fn join_with_spec(&mut self, spec: &LanguageServerSpec, command: &str, root: &Path, path: &Path, lines: &[String]) {
        if !self.documents.contains_key(&doc_key(path)) {
            return;
        }
        let key = self.start_server(spec, command, root, None);
        let Some(document) = self.documents.get_mut(&doc_key(path)).filter(|document| !document.is_in(&key)) else { return };
        if let Some(managed) = self.servers.get(&key) {
            managed.server.open_lines(&document.path.to_string_lossy(), lines.to_vec());
            document.beside.push(key);
        }
    }

    /// The servers of a document beside the first one, with the path by which they know it.
    pub(super) fn servers_beside(&self, path: &Path) -> Vec<(String, Arc<LanguageServer>)> {
        let keys = self.documents.get(&doc_key(path)).into_iter().flat_map(|document| &document.beside);
        keys.filter_map(|key| Some((key.clone(), Arc::clone(&self.servers.get(key)?.server)))).collect()
    }

    /// Sends an edit to the servers beside the first one. `false` when one of them needs the whole text.
    pub(super) fn send_beside(&self, path: &Path, edited: &Edited) -> bool {
        let name = path.to_string_lossy();
        let mut fits = true;
        for (_, server) in self.servers_beside(path) {
            match edited {
                Edited::Whole(lines) => server.change_lines(&name, lines.clone()),
                Edited::Lines(splices) => fits &= server.splice_lines(&name, splices.clone()),
            }
        }
        fits
    }

    /// Asks all servers of a document the same. One that counts columns in another way than the first one isn't asked, nor one that
    /// still starts.
    pub(super) fn ask_all(&mut self, path: &Path, kind: LspRequestKind, ask: impl Fn(&LanguageServer, &str) -> Option<PendingRequest>) -> Option<RequestId> {
        self.flush_document(path);
        let name = path.to_string_lossy();
        let (key, first) = self.server_for_cloned(path)?;
        let encoding = first.position_encoding();
        let beside = self.servers_beside(path).into_iter().filter(|(_, server)| server.is_ready() && server.position_encoding() == encoding);
        let mut asked = [(key, first)].into_iter().chain(beside).filter_map(|(key, server)| Some((key, ask(&server, &name)?)));
        let (key, pending) = asked.next()?;
        let rest = asked.map(|(key, pending)| Rest { key, pending, answer: None }).collect();
        let id = self.track(key, Some(path.to_path_buf()), kind, pending);
        if let Some(request) = self.in_flight.last_mut() {
            request.rest = rest;
        }
        Some(id)
    }

    /// Takes what servers ask others through Hex, and brings back the answers.
    pub(super) fn forward(&mut self) {
        let mut told = Vec::new();
        for (key, managed) in &self.servers {
            let Some(forwards) = &managed.spec.forwards else { continue };
            while let Some((method, params)) = managed.server.take_told() {
                if method == forwards.asks {
                    told.push((key.clone(), managed.root.clone(), forwards.clone(), params));
                }
            }
        }
        for (from, root, forwards, params) in told {
            let to = self.servers.values().find(|managed| managed.spec.name == forwards.to && managed.root == root).map(|managed| Arc::clone(&managed.server));
            for question in params.as_array().into_iter().flatten().filter_map(Value::as_array) {
                let [number, command, rest @ ..] = question.as_slice() else { continue };
                let arguments = json!([command, rest.first(), { "isAsync": true, "lowPriority": true }]);
                let asks = |server: Arc<LanguageServer>| server.custom_request("workspace/executeCommand", json!({ "command": forwards.command, "arguments": arguments }));
                match to.clone().and_then(asks) {
                    Some(pending) => self.forwarded.push(Forwarded { from: from.clone(), number: number.clone(), answers: forwards.answers.clone(), pending }),
                    // Without an answer it would wait for ever.
                    None => self.bring_back(&from, &forwards.answers, number, &Value::Null),
                }
            }
        }
        let mut at = 0;
        while at < self.forwarded.len() {
            let Some(answer) = self.forwarded[at].pending.try_take() else {
                at += 1;
                continue;
            };
            let question = self.forwarded.remove(at);
            let body = match answer {
                Answer::Custom(said) => said.get("body").cloned().unwrap_or_default(),
                _ => Value::Null,
            };
            self.bring_back(&question.from, &question.answers, &question.number, &body);
        }
    }

    fn bring_back(&self, to: &str, method: &str, number: &Value, body: &Value) {
        if let Some(managed) = self.servers.get(to) {
            managed.server.custom_notification(method, json!([[number, body]]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_tooling::lsp_features::{Completion, Completions, parse_completion};

    fn offers(names: &[&str]) -> Answer {
        let item = |name: &&str| Completion { resolve_item: Some(json!({ "label": name })), ..parse_completion(&json!({ "label": name }), 0, 0, 0).expect("an item") };
        Answer::Completions(Some(Completions { items: names.iter().map(item).collect(), incomplete: false }))
    }

    #[test]
    fn the_answers_of_several_servers_are_put_together() {
        let all = together(offers(&["className"]), offers(&["flex"]), "tailwind|/shop").completions().expect("a list");
        assert_eq!(all.items.iter().map(|item| item.text.as_str()).collect::<Vec<_>>(), ["className", "flex"]);
        let resolves = |at: usize| all.items[at].resolve_item.clone().expect("an item");
        assert_eq!(from_beside(&resolves(0)), None, "one of the first server");
        assert_eq!(from_beside(&resolves(1)), Some(("tailwind|/shop", &json!({ "label": "flex" }))));

        let hover = |text: Option<&str>| Answer::Hover(text.map(str::to_owned));
        assert_eq!(together(hover(None), hover(Some("a class")), "").hover().as_deref(), Some("a class"));
        assert_eq!(together(hover(Some("a class")), hover(None), "").hover().as_deref(), Some("a class"));
        assert_eq!(together(hover(Some("a")), hover(Some("b")), "").hover().as_deref(), Some("a\n\n---\n\nb"));
        assert!(matches!(together(Answer::Cancelled, offers(&["flex"]), ""), Answer::Cancelled));
    }

    #[test]
    fn a_document_is_in_two_servers() {
        let path = PathBuf::from("first/page.txt");
        let mut lsp = LspManager::default();
        let first = lsp.open_over_pipes(&path, vec!["one".to_owned()]);
        let second = lsp.open_over_pipes(&PathBuf::from("second/other.txt"), vec!["other".to_owned()]);
        let key = lsp.server_key_of_document(Path::new("second/other.txt")).expect("a server");
        let (spec, root) = (lsp.servers[&key].spec.clone(), lsp.servers[&key].root.clone());
        assert_eq!((first.text().as_str(), second.text().as_str()), ("one", "other"));
        lsp.join_with_spec(&spec, "", &root, &path, &["one".to_owned()]);
        lsp.join_with_spec(&spec, "", &root, &path, &["one".to_owned()]);
        assert_eq!((second.text().as_str(), second.heard()), ("one", None), "it is opened once");
        lsp.mark_document_edited(&path, vec!["two".to_owned()], 0);
        lsp.flush_document(&path);
        assert_eq!((first.text().as_str(), second.text().as_str()), ("two", "two"));

        lsp.stop_server(&key);
        assert!(lsp.server_key_of_document(&path).is_some(), "the first one goes on");
        assert!(lsp.servers_beside(&path).is_empty());
    }

    #[test]
    fn the_problems_of_several_servers_stand_side_by_side() {
        let problem = |message: &str| CodeDiagnostic {
            line: 0,
            column: 0,
            length: 1,
            message: message.to_owned(),
            warning: false,
            hint: false,
            deprecated: false,
            related: Vec::new(),
            documentation_url: None,
            source: String::new(),
        };
        let mut problems = Problems::new(PathBuf::from("App.vue"));
        assert!(problems.put("vue", vec![problem("no such element")]));
        assert!(problems.put("vtsls", vec![problem("no such name")]));
        assert_eq!(problems.all.len(), 2);
        assert!(problems.put("vue", Vec::new()));
        assert_eq!(problems.all[0].message, "no such name");
        assert!(!problems.put("vtsls", Vec::new()));
    }
}
