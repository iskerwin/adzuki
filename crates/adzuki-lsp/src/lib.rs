//! `adzuki lsp`: the language server (docs/editor.md). [`Server::handle`] takes one message and returns what to send,
//! so the tests drive it in process; [`run`] is the stdio loop around it.

pub mod position;
pub mod uri;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use adzuki_diag::{Diagnostic, Lang, diagnose};
use adzuki_edit::{Style, format_edits};
use adzuki_engine::{Db, FileSource, Parsed, Stage};
use lsp_server::{Message, Notification, Request, Response};
use lsp_types as lsp;
use serde_json::{Value, json};

use position::{Encoding, Lines};

/// The server: the ledger in a `Db` (the editor's buffers set over the files), and what it last published.
pub struct Server<S> {
    source: Option<S>,
    db: Option<Db<S>>,
    encoding: Encoding,
    lang: Lang,
    /// The files diagnostics were last published for, so a file whose errors are gone is cleared.
    published: BTreeSet<String>,
    shutdown: bool,
}

/// Where a diagnostic shows: its file and bytes.
struct Shown<'a> {
    file: String,
    bytes: std::ops::Range<usize>,
    d: &'a Diagnostic,
}

impl<S: FileSource> Server<S> {
    pub fn new(source: S) -> Self {
        Self {
            source: Some(source),
            db: None,
            encoding: Encoding::Utf16,
            lang: Lang::En,
            published: BTreeSet::new(),
            shutdown: false,
        }
    }

    /// Whether `exit` came: the loop stops.
    pub fn exited(&self) -> bool {
        self.shutdown
    }

    /// One message in, the messages to send back out.
    pub fn handle(&mut self, msg: Message) -> Vec<Message> {
        match msg {
            Message::Request(r) => self.request(r),
            Message::Notification(n) => self.notification(n),
            Message::Response(_) => Vec::new(),
        }
    }

    fn request(&mut self, r: Request) -> Vec<Message> {
        let id = r.id.clone();
        let result = match r.method.as_str() {
            "initialize" => self.initialize(r.params),
            "shutdown" => Ok(Value::Null),
            "textDocument/formatting" => self.formatting(r.params),
            "textDocument/codeAction" => self.code_actions(r.params),
            m => Err((
                lsp_server::ErrorCode::MethodNotFound,
                format!("no method {m}"),
            )),
        };
        vec![Message::Response(match result {
            Ok(v) => Response::new_ok(id, v),
            Err((code, message)) => Response::new_err(id, code as i32, message),
        })]
    }

    fn notification(&mut self, n: Notification) -> Vec<Message> {
        let text_doc = |p: &Value| {
            p.pointer("/textDocument/uri")
                .and_then(Value::as_str)
                .and_then(|u| u.parse::<lsp::Uri>().ok())
                .and_then(|u| uri::to_path(&u))
        };
        match n.method.as_str() {
            "exit" => {
                self.shutdown = true;
                Vec::new()
            }
            "textDocument/didOpen" => {
                let (Some(path), Some(text)) = (
                    text_doc(&n.params),
                    n.params
                        .pointer("/textDocument/text")
                        .and_then(Value::as_str),
                ) else {
                    return Vec::new();
                };
                self.db_for(&path).set_file(&path, text);
                self.publish()
            }
            "textDocument/didChange" => {
                // full sync: the last change is the whole text
                let text = n.params["contentChanges"]
                    .as_array()
                    .and_then(|c| c.last())
                    .and_then(|c| c["text"].as_str());
                let (Some(path), Some(text), Some(db)) =
                    (text_doc(&n.params), text, self.db.as_mut())
                else {
                    return Vec::new();
                };
                db.set_file(&path, text);
                self.publish()
            }
            "textDocument/didClose" => {
                let (Some(path), Some(db)) = (text_doc(&n.params), self.db.as_mut()) else {
                    return Vec::new();
                };
                db.unset_file(&path);
                self.publish()
            }
            "workspace/didChangeWatchedFiles" => {
                let Some(db) = self.db.as_mut() else {
                    return Vec::new();
                };
                for c in n.params["changes"].as_array().into_iter().flatten() {
                    if let Some(p) = c["uri"]
                        .as_str()
                        .and_then(|u| u.parse::<lsp::Uri>().ok())
                        .and_then(|u| uri::to_path(&u))
                    {
                        db.refresh(&p);
                    }
                }
                self.publish()
            }
            _ => Vec::new(),
        }
    }

    /// The Db, made on the first file opened when the client named no ledger: that file is the root.
    fn db_for(&mut self, path: &str) -> &mut Db<S> {
        if self.db.is_none() {
            let source = self.source.take().expect("the source is used once");
            self.db = Some(Db::new(path, source));
        }
        self.db.as_mut().expect("made above")
    }

    fn initialize(&mut self, params: Value) -> Result<Value, (lsp_server::ErrorCode, String)> {
        let encodings = params
            .pointer("/capabilities/general/positionEncodings")
            .and_then(Value::as_array);
        if encodings.is_some_and(|e| e.iter().any(|x| x == "utf-8")) {
            self.encoding = Encoding::Utf8;
        }
        if params["locale"]
            .as_str()
            .is_some_and(|l| l.starts_with("zh"))
        {
            self.lang = Lang::Zh;
        }
        if let Some(ledger) = params
            .pointer("/initializationOptions/ledger")
            .and_then(Value::as_str)
        {
            let path = adzuki_core::path::normalize(ledger);
            self.db_for(&path);
        }
        Ok(json!({
            "capabilities": {
                "positionEncoding": if self.encoding == Encoding::Utf8 { "utf-8" } else { "utf-16" },
                "textDocumentSync": {"openClose": true, "change": 1},
                "documentFormattingProvider": true,
                "codeActionProvider": {"codeActionKinds": ["quickfix"]},
            },
            "serverInfo": {"name": "adzuki", "version": env!("CARGO_PKG_VERSION")},
        }))
    }

    /// The ledger as it reads now, loaded fully.
    fn load(&mut self) -> Option<Parsed> {
        Some(self.db.as_mut()?.load(Stage::Full).ledger)
    }

    fn text(&self, path: &str) -> String {
        self.db
            .as_ref()
            .and_then(|db| db.text(path))
            .unwrap_or_default()
    }

    /// Each diagnostic with the file and bytes it shows at: its exact place, else its line; a file or include that
    /// couldn't be read, at the `include` that names it; any other error of the load, at the root's first line.
    fn shown<'a>(&self, ledger: &Parsed, ds: &'a [Diagnostic]) -> Vec<Shown<'a>> {
        let root = self
            .db
            .as_ref()
            .map(|db| db.root().to_owned())
            .unwrap_or_default();
        let includes = includes(ledger, |p| self.text(p));
        ds.iter()
            .map(|d| {
                if let Some(p) = &d.place {
                    return Shown {
                        file: p.file.clone(),
                        bytes: p.range.clone(),
                        d,
                    };
                }
                if d.error.file == "<load>" {
                    // the include of an unread file whose name (as written, or as a path) the message quotes
                    let found = includes.iter().find(|(_, _, name, target)| {
                        ledger.unread.contains(target)
                            && (d.error.message.contains(&format!("\"{name}\""))
                                || d.error.message.contains(&format!("\"{target}\"")))
                    });
                    if let Some((file, bytes, _, _)) = found {
                        return Shown {
                            file: file.clone(),
                            bytes: bytes.clone(),
                            d,
                        };
                    }
                    let text = self.text(&root);
                    return Shown {
                        file: root.clone(),
                        bytes: Lines::new(&text).line(0),
                        d,
                    };
                }
                let text = self.text(&d.error.file);
                let line = (d.error.line as usize).saturating_sub(1);
                Shown {
                    file: d.error.file.clone(),
                    bytes: Lines::new(&text).line(line),
                    d,
                }
            })
            .collect()
    }

    fn lsp_diagnostic(&self, s: &Shown, lines: &Lines) -> lsp::Diagnostic {
        let message = match self.lang {
            Lang::En => s.d.message.en.clone(),
            Lang::Zh => s.d.message.zh.clone(),
        };
        lsp::Diagnostic {
            range: lines.range(s.bytes.clone(), self.encoding),
            severity: Some(lsp::DiagnosticSeverity::ERROR),
            code: Some(lsp::NumberOrString::String(s.d.code.to_owned())),
            source: Some("adzuki".to_owned()),
            message,
            ..Default::default()
        }
    }

    /// `publishDiagnostics` for every file with errors, and an empty one for each that had them before.
    fn publish(&mut self) -> Vec<Message> {
        let Some(ledger) = self.load() else {
            return Vec::new();
        };
        let ds = diagnose(&ledger);
        let shown = self.shown(&ledger, &ds);
        let texts: HashMap<&str, String> = shown
            .iter()
            .map(|s| (s.file.as_str(), self.text(&s.file)))
            .collect();
        let mut by_file: BTreeMap<String, Vec<lsp::Diagnostic>> = BTreeMap::new();
        for s in &shown {
            let lines = Lines::new(&texts[s.file.as_str()]);
            by_file
                .entry(s.file.clone())
                .or_default()
                .push(self.lsp_diagnostic(s, &lines));
        }
        let mut out = Vec::new();
        for gone in self.published.iter().filter(|f| !by_file.contains_key(*f)) {
            out.push(publish(gone, Vec::new()));
        }
        for (file, list) in &by_file {
            out.push(publish(file, list.clone()));
        }
        self.published = by_file.into_keys().collect();
        out
    }

    fn formatting(&mut self, params: Value) -> Result<Value, (lsp_server::ErrorCode, String)> {
        let p: lsp::DocumentFormattingParams = from(params)?;
        let path = uri::to_path(&p.text_document.uri).ok_or_else(not_a_file)?;
        let text = self.text(&path);
        let lines = Lines::new(&text);
        let edits: Vec<lsp::TextEdit> = format_edits(&text, Style::default())
            .into_iter()
            .map(|e| lsp::TextEdit::new(lines.range(e.range, self.encoding), e.text))
            .collect();
        Ok(serde_json::to_value(edits).expect("edits serialize"))
    }

    /// Each fix of a diagnostic shown in the range, as a quick fix with its edits.
    fn code_actions(&mut self, params: Value) -> Result<Value, (lsp_server::ErrorCode, String)> {
        let p: lsp::CodeActionParams = from(params)?;
        let path = uri::to_path(&p.text_document.uri).ok_or_else(not_a_file)?;
        let Some(ledger) = self.load() else {
            return Ok(json!([]));
        };
        let ds = diagnose(&ledger);
        let text = self.text(&path);
        let lines = Lines::new(&text);
        let (from_b, to_b) = (
            lines.offset(p.range.start, self.encoding),
            lines.offset(p.range.end, self.encoding),
        );
        let mut actions = Vec::new();
        for s in self.shown(&ledger, &ds) {
            if s.file != path || s.bytes.end < from_b || s.bytes.start > to_b {
                continue;
            }
            let diagnostic = self.lsp_diagnostic(&s, &lines);
            for f in &s.d.fixes {
                let mut changes: HashMap<lsp::Uri, Vec<lsp::TextEdit>> = HashMap::new();
                for (file, e) in &f.edits {
                    let t = self.text(file);
                    let l = Lines::new(&t);
                    changes
                        .entry(uri::from_path(file))
                        .or_default()
                        .push(lsp::TextEdit::new(
                            l.range(e.range.clone(), self.encoding),
                            e.text.clone(),
                        ));
                }
                actions.push(lsp::CodeAction {
                    title: match self.lang {
                        Lang::En => f.title.en.clone(),
                        Lang::Zh => f.title.zh.clone(),
                    },
                    kind: Some(lsp::CodeActionKind::QUICKFIX),
                    diagnostics: Some(vec![diagnostic.clone()]),
                    edit: Some(lsp::WorkspaceEdit {
                        changes: Some(changes),
                        ..Default::default()
                    }),
                    is_preferred: Some(f.safe),
                    ..Default::default()
                });
            }
        }
        Ok(serde_json::to_value(actions).expect("actions serialize"))
    }
}

fn from<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, (lsp_server::ErrorCode, String)> {
    serde_json::from_value(v).map_err(|e| (lsp_server::ErrorCode::InvalidParams, e.to_string()))
}

fn not_a_file() -> (lsp_server::ErrorCode, String) {
    (
        lsp_server::ErrorCode::InvalidParams,
        "not a file: URI".to_owned(),
    )
}

fn publish(file: &str, diagnostics: Vec<lsp::Diagnostic>) -> Message {
    Message::Notification(Notification::new(
        "textDocument/publishDiagnostics".to_owned(),
        lsp::PublishDiagnosticsParams::new(uri::from_path(file), diagnostics, None),
    ))
}

/// Every `include` line of the loaded files: its file, its bytes, the name as written, and the path it names.
fn includes(
    ledger: &Parsed,
    text: impl Fn(&str) -> String,
) -> Vec<(String, std::ops::Range<usize>, String, String)> {
    let mut out = Vec::new();
    for f in &ledger.files {
        let t = text(&f.path);
        let lines = Lines::new(&t);
        let dir = adzuki_core::path::dirname(&f.path);
        for (n, line) in t.lines().enumerate() {
            let Some(rest) = line.strip_prefix("include") else {
                continue;
            };
            let Some(name) = rest
                .trim_start()
                .strip_prefix('"')
                .and_then(|r| r.split('"').next())
            else {
                continue;
            };
            let target = adzuki_core::path::normalize(&adzuki_core::path::join(dir, name));
            out.push((f.path.clone(), lines.line(n), name.to_owned(), target));
        }
    }
    out
}

/// Serves on stdin and stdout until the client says `exit`.
pub fn run<S: FileSource>(source: S) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (connection, io) = lsp_server::Connection::stdio();
    let mut server = Server::new(source);
    for msg in &connection.receiver {
        for out in server.handle(msg) {
            connection.sender.send(out)?;
        }
        if server.exited() {
            break;
        }
    }
    drop(connection);
    io.join()?;
    Ok(())
}
