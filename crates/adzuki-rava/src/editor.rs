//! The source editor's questions, answered by the language server in this process (docs/editor.md). Each request brings
//! the text it is about and leaves nothing behind, so two tabs never see each other's.

use std::sync::Mutex;

use adzuki_diag::Lang;
use adzuki_edit::TextEdit;
use adzuki_engine::FsSource;
use adzuki_lsp::position::{Encoding, Lines};
use adzuki_lsp::{Server, uri};
use lsp_server::{Message, Notification, Request, RequestId};
use lsp_types::Position;
use serde_json::{Value, json};

use crate::book::{Book, lock};
use crate::edit::{mark, short, source};

/// The server, for the version of the ledger and the language it was started with.
#[derive(Default)]
pub struct Editor(Mutex<Option<(usize, Lang, Server<FsSource>)>>);

fn request(server: &mut Server<FsSource>, method: &str, params: Value) -> Value {
    let r = Request::new(RequestId::from(1), method.to_owned(), params);
    let out = server.handle(Message::Request(r)).into_iter();
    let answer = out.filter_map(|m| match m {
        Message::Response(r) => r.response_result.ok(),
        _ => None,
    });
    answer.into_iter().next_back().unwrap_or(Value::Null)
}

fn tell(server: &mut Server<FsSource>, method: &str, params: Value) {
    server.handle(Message::Notification(Notification::new(
        method.to_owned(),
        params,
    )));
}

impl Editor {
    pub fn ask(
        &self,
        book: &Book,
        root: &str,
        version: usize,
        lang: Lang,
        v: &Value,
    ) -> Option<Value> {
        let file = v["file"].as_str()?;
        source(book, file)?;
        let mut kept = lock(&self.0);
        if !matches!(&*kept, Some((n, l, _)) if *n == version && *l == lang) {
            let mut server = Server::new(FsSource);
            let locale = if lang == Lang::Zh { "zh" } else { "en" };
            let params = json!({"locale": locale, "initializationOptions": {"ledger": root}});
            request(&mut server, "initialize", params);
            *kept = Some((version, lang, server));
        }
        // taken out while it works: one that fails half way isn't asked again
        let (n, l, mut server) = kept.take()?;
        let address = uri::from_path(file);
        let doc = json!({"uri": address.as_str()});
        let open = json!({"uri": address.as_str(), "languageId": "beancount", "version": 1, "text": v["text"]});
        tell(
            &mut server,
            "textDocument/didOpen",
            json!({"textDocument": open}),
        );
        let at = json!({"textDocument": doc, "position": v["position"]});
        let answer = match v["what"].as_str()? {
            "complete" => {
                // the names are the last load's: the first request has to make one
                server.idle();
                match request(&mut server, "textDocument/completion", at) {
                    Value::Object(mut list) => list.remove("items").unwrap_or_default(),
                    all => all,
                }
            }
            "define" => {
                let mut found = request(&mut server, "textDocument/definition", at);
                let to = found["uri"].as_str().and_then(|u| u.parse().ok());
                match to.and_then(|u| uri::to_path(&u)) {
                    Some(p) => json!({"file": p, "line": found["range"]["start"]["line"].take()}),
                    None => Value::Null,
                }
            }
            "format" => {
                let params =
                    json!({"textDocument": doc, "options": {"tabSize": 2, "insertSpaces": true}});
                request(&mut server, "textDocument/formatting", params)
            }
            "check" => check(&mut server, book, file, &doc),
            _ => Value::Null,
        };
        tell(
            &mut server,
            "textDocument/didClose",
            json!({"textDocument": doc}),
        );
        *kept = Some((n, l, server));
        Some(answer)
    }
}

/// The file's errors with their fixes, and how many the other files have.
fn check(server: &mut Server<FsSource>, book: &Book, file: &str, doc: &Value) -> Value {
    let (mut here, mut elsewhere) = (Value::Null, 0);
    for m in server.idle() {
        let Message::Notification(mut n) = m else {
            continue;
        };
        let of = n.params["uri"].as_str().and_then(|u| u.parse().ok());
        let errors = n.params["diagnostics"].take();
        if of.and_then(|u| uri::to_path(&u)).as_deref() == Some(file) {
            here = errors;
        } else {
            elsewhere += errors.as_array().map_or(0, Vec::len);
        }
    }
    let all =
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 9_999_999, "character": 0}});
    let params = json!({"textDocument": doc, "range": all, "context": {"diagnostics": []}});
    let mut actions = request(server, "textDocument/codeAction", params);
    let mut fixes = Vec::new();
    for a in actions.as_array_mut().into_iter().flatten() {
        let (mut mine, mut others) = (json!([]), Vec::new());
        for (u, edits) in a["edit"]["changes"].as_object_mut().into_iter().flatten() {
            let Some(p) = u.parse().ok().and_then(|u| uri::to_path(&u)) else {
                continue;
            };
            if p == file {
                mine = edits.take();
            } else if let Some(src) = source(book, &p) {
                let name = short(book, &p);
                others.push(
                    json!({"file": p, "name": name, "was": mark(src), "edits": edits.take()}),
                );
            }
        }
        let at = a["diagnostics"][0]["range"].take();
        fixes.push(
            json!({"title": a["title"].take(), "range": at, "edits": mine, "others": others}),
        );
    }
    json!({"errors": here, "elsewhere": elsewhere, "fixes": fixes})
}

/// The protocol's edits (lines and UTF-16 columns) as edits of `src`.
pub fn edits_of(src: &str, edits: &Value) -> Option<Vec<TextEdit>> {
    let lines = Lines::new(src);
    let at = |p: &Value| {
        let position = Position::new(
            u32::try_from(p["line"].as_u64()?).ok()?,
            u32::try_from(p["character"].as_u64()?).ok()?,
        );
        Some(lines.offset(position, Encoding::Utf16))
    };
    let one = |e: &Value| {
        let (a, b) = (at(&e["range"]["start"])?, at(&e["range"]["end"])?);
        let text = adzuki_edit::text::in_endings_of(src, e["newText"].as_str()?);
        (a <= b).then(|| TextEdit::replace(a..b, text))
    };
    let mut all = edits
        .as_array()?
        .iter()
        .map(one)
        .collect::<Option<Vec<_>>>()?;
    all.sort_by_key(|e| e.range.start);
    let apart = all.windows(2).all(|p| p[0].range.end <= p[1].range.start);
    apart.then_some(all)
}
