//! `adzuki lsp`: the language server (docs/editor.md). [`Server::handle`] takes one message and returns what to send,
//! so the tests drive it in process; [`run`] is the stdio loop around it.

pub mod balance;
pub mod index;
pub mod position;
pub mod text;
pub mod uri;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use adzuki_diag::{Diagnostic, Lang, diagnose};
use adzuki_edit::{Style, format_edits};
use adzuki_engine::{Db, FileSource, Parsed, Stage};
use lsp_server::{Message, Notification, Request, Response};
use lsp_types as lsp;
use serde_json::{Value, json};

use adzuki_core::data::Kind;
use adzuki_report::inventory::Totals;
use adzuki_syntax::TokenKind;
use index::{Context, Index, abbreviates};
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
    /// The text changed since the last load.
    stale: bool,
    /// The editor's open documents: their text and line starts, kept as they change.
    docs: HashMap<String, (String, Vec<usize>)>,
    /// The last load (every change loads), what it knows by name, and its running balances once asked for.
    ledger: Option<Parsed>,
    index: Index,
    running: Option<HashMap<(String, usize), Totals>>,
}

type Answer = Result<Value, (lsp_server::ErrorCode, String)>;

/// The most names one completion offers.
const MOST: usize = 200;

/// What a completion offers: the names, the text typed, their kind, and each name as it is inserted.
type Choice<'a> = (
    &'a [String],
    String,
    lsp::CompletionItemKind,
    fn(&str) -> String,
);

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
            stale: false,
            docs: HashMap::new(),
            ledger: None,
            index: Index::default(),
            running: None,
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

    /// What a pause in the client's messages is for: the ledger loaded again if it changed, and its diagnostics
    /// published. The stdio loop calls it when no message is waiting, so a burst of typing loads once.
    pub fn idle(&mut self) -> Vec<Message> {
        if self.stale {
            self.publish()
        } else {
            Vec::new()
        }
    }

    fn request(&mut self, r: Request) -> Vec<Message> {
        let id = r.id.clone();
        // completion answers from the text as it is and the last load's names; formatting, the outline and a
        // rename's check read the text; the rest read the ledger, loaded first if it changed
        let mut out = match r.method.as_str() {
            "textDocument/completion"
            | "textDocument/formatting"
            | "textDocument/documentSymbol"
            | "textDocument/prepareRename"
            | "initialize"
            | "shutdown" => Vec::new(),
            _ => self.idle(),
        };
        let result = match r.method.as_str() {
            "initialize" => self.initialize(r.params),
            "shutdown" => Ok(Value::Null),
            "textDocument/formatting" => self.formatting(r.params),
            "textDocument/codeAction" => self.code_actions(r.params),
            "textDocument/completion" => self.completion(r.params),
            "textDocument/hover" => self.hover(r.params),
            "textDocument/definition" => self.definition(r.params),
            "textDocument/prepareRename" => self.prepare_rename(r.params),
            "textDocument/rename" => self.rename(r.params),
            "textDocument/inlayHint" => self.inlay_hints(r.params),
            "textDocument/foldingRange" => self.folding(r.params),
            "textDocument/documentSymbol" => self.symbols(r.params),
            m => Err((
                lsp_server::ErrorCode::MethodNotFound,
                format!("no method {m}"),
            )),
        };
        out.push(Message::Response(match result {
            Ok(v) => Response::new_ok(id, v),
            Err((code, message)) => Response::new_err(id, code as i32, message),
        }));
        out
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
                self.keep(&path, text);
                self.stale = true;
                Vec::new()
            }
            "textDocument/didChange" => {
                let Some(path) = text_doc(&n.params) else {
                    return Vec::new();
                };
                let changes = n.params["contentChanges"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                for c in changes {
                    self.change(&path, &c);
                }
                if let (Some(db), Some((text, _))) = (self.db.as_mut(), self.docs.get(&path)) {
                    db.set_file(&path, text.as_str());
                }
                self.stale = true;
                Vec::new()
            }
            "textDocument/didClose" => {
                let (Some(path), Some(db)) = (text_doc(&n.params), self.db.as_mut()) else {
                    return Vec::new();
                };
                db.unset_file(&path);
                self.docs.remove(&path);
                self.stale = true;
                Vec::new()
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
                self.stale = true;
                Vec::new()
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
                "textDocumentSync": {"openClose": true, "change": 2},
                "documentFormattingProvider": true,
                "codeActionProvider": {"codeActionKinds": ["quickfix"]},
                "completionProvider": {"triggerCharacters": [":", "#", "^", "\""]},
                "hoverProvider": true,
                "definitionProvider": true,
                "renameProvider": {"prepareProvider": true},
                "inlayHintProvider": true,
                "foldingRangeProvider": true,
                "documentSymbolProvider": true,
            },
            "serverInfo": {"name": "adzuki", "version": env!("CARGO_PKG_VERSION")},
        }))
    }

    /// Loads the ledger as it reads now, fully, and keeps it with its index.
    fn load(&mut self) -> Option<&Parsed> {
        let ledger = self.db.as_mut()?.load(Stage::Full).ledger;
        self.index = Index::new(&ledger);
        self.running = None;
        self.stale = false;
        self.ledger = Some(ledger);
        self.ledger.as_ref()
    }

    fn text(&self, path: &str) -> String {
        self.db
            .as_ref()
            .and_then(|db| db.text(path))
            .unwrap_or_default()
    }

    /// Each diagnostic with the file and bytes it shows at: its place, else (an error of no file it loaded) the
    /// root's first line.
    fn shown<'a>(&self, ds: &'a [Diagnostic]) -> Vec<Shown<'a>> {
        let root = self
            .db
            .as_ref()
            .map(|db| db.root().to_owned())
            .unwrap_or_default();
        let first = Lines::new(&self.text(&root)).line(0);
        ds.iter()
            .map(|d| match &d.place {
                Some(p) => Shown {
                    file: p.file.clone(),
                    bytes: p.range.clone(),
                    d,
                },
                None => Shown {
                    file: root.clone(),
                    bytes: first.clone(),
                    d,
                },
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
        if self.load().is_none() {
            return Vec::new();
        }
        let ds = diagnose(self.ledger.as_ref().expect("loaded"));
        let shown = self.shown(&ds);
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
    #[expect(
        clippy::mutable_key_type,
        reason = "lsp_types::WorkspaceEdit keys its changes by Uri, whose inner cell doesn't change its hash"
    )]
    fn code_actions(&mut self, params: Value) -> Result<Value, (lsp_server::ErrorCode, String)> {
        let p: lsp::CodeActionParams = from(params)?;
        let path = uri::to_path(&p.text_document.uri).ok_or_else(not_a_file)?;
        let Some(ledger) = &self.ledger else {
            return Ok(json!([]));
        };
        let ds = diagnose(ledger);
        let text = self.text(&path);
        let lines = Lines::new(&text);
        let (from_b, to_b) = (
            lines.offset(p.range.start, self.encoding),
            lines.offset(p.range.end, self.encoding),
        );
        let mut actions = Vec::new();
        for s in self.shown(&ds) {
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

impl<S: FileSource> Server<S> {
    /// One change of `didChange`, after those before it, to the open document: a range's new text (incremental
    /// sync), or the whole text. The Db gets the result once all are applied.
    fn change(&mut self, path: &str, c: &Value) {
        let Some(new) = c["text"].as_str() else {
            return;
        };
        let range = c
            .get("range")
            .and_then(|r| serde_json::from_value::<lsp::Range>(r.clone()).ok());
        let (Some(range), Some((text, starts))) = (range, self.docs.get_mut(path)) else {
            self.keep(path, new);
            return;
        };
        let lines = Lines::with_starts(text, starts);
        let bytes =
            lines.offset(range.start, self.encoding)..lines.offset(range.end, self.encoding);
        text.replace_range(bytes.clone(), new);
        position::splice_starts(starts, bytes, new);
    }

    fn keep(&mut self, path: &str, text: &str) {
        self.docs.insert(
            path.to_owned(),
            (text.to_owned(), position::line_starts(text)),
        );
    }

    /// The file of a request's `textDocument`, and the byte offset of its `position`, read from the open document
    /// (else the file).
    fn at(&self, params: &Value) -> Option<(String, std::borrow::Cow<'_, str>, usize)> {
        let p: lsp::TextDocumentPositionParams = serde_json::from_value(params.clone()).ok()?;
        let path = uri::to_path(&p.text_document.uri)?;
        if let Some((text, starts)) = self.docs.get(&path) {
            let offset = Lines::with_starts(text, starts).offset(p.position, self.encoding);
            return Some((path, text.as_str().into(), offset));
        }
        let text = self.text(&path);
        let offset = Lines::new(&text).offset(p.position, self.encoding);
        Some((path, text.into(), offset))
    }

    /// A range of `path`'s bytes, by its open document's line starts when it has one.
    fn range_in(&self, path: &str, text: &str, bytes: Range<usize>) -> lsp::Range {
        match self.docs.get(path) {
            Some((t, starts)) if std::ptr::eq(t.as_str(), text) => {
                Lines::with_starts(t, starts).range(bytes, self.encoding)
            }
            _ => Lines::new(text).range(bytes, self.encoding),
        }
    }

    fn range(&self, text: &str, bytes: Range<usize>) -> lsp::Range {
        Lines::new(text).range(bytes, self.encoding)
    }

    fn say(&self, en: String, zh: String) -> String {
        match self.lang {
            Lang::En => en,
            Lang::Zh => zh,
        }
    }

    /// The date of the entry in `path` that holds `offset`.
    fn entry_date(&self, path: &str, offset: usize) -> Option<adzuki_core::Date> {
        self.ledger.as_ref()?.directives.iter().find_map(|d| {
            let r = d.span.range();
            (*d.meta.file == *path && r.start <= offset && offset <= r.end).then_some(d.date)
        })
    }

    /// Accounts, payees, currencies, tags or links, by what the text before the cursor is completing.
    fn completion(&mut self, params: Value) -> Answer {
        let Some((path, text, offset)) = self.at(&params) else {
            return Ok(json!([]));
        };
        let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let Some((context, start)) = index::context(&text[line_start..offset]) else {
            return Ok(json!([]));
        };
        let mut end = offset;
        let i = &self.index;
        let (names, typed, kind, wrap): Choice = match context {
            Context::Account(t) => (&i.accounts, t, lsp::CompletionItemKind::FIELD, |n| {
                n.to_owned()
            }),
            Context::Currency(t) => (&i.currencies, t, lsp::CompletionItemKind::UNIT, |n| {
                n.to_owned()
            }),
            Context::Tag(t) => (&i.tags, t, lsp::CompletionItemKind::KEYWORD, |n| {
                format!("#{n}")
            }),
            Context::Link(t) => (&i.links, t, lsp::CompletionItemKind::REFERENCE, |n| {
                format!("^{n}")
            }),
            Context::Payee(t) => {
                // the editor may have closed the quote already
                if text[offset..].starts_with('"') {
                    end += 1;
                }
                (&i.payees, t, lsp::CompletionItemKind::TEXT, |n| {
                    format!("\"{}\"", n.replace('\\', "\\\\").replace('"', "\\\""))
                })
            }
        };
        let range = self.range_in(&path, &text, line_start + start..end);
        let mut found = names
            .iter()
            .filter(|n| abbreviates(&typed, n) && !i.only_typed(n, &typed));
        let items: Vec<Value> = found
            .by_ref()
            .take(MOST)
            .enumerate()
            .map(|(rank, n)| {
                json!({
                    "label": n,
                    "kind": kind,
                    "sortText": format!("{rank:06}"),
                    "filterText": wrap(n),
                    "textEdit": {"range": range, "newText": wrap(n)},
                })
            })
            .collect();
        // more than that: the editor asks again as the text typed grows
        let more = found.next().is_some();
        Ok(json!({"isIncomplete": more, "items": items}))
    }

    /// An account's own balance at the end of the day of the entry under the cursor (else the ledger's last day).
    fn hover(&mut self, params: Value) -> Answer {
        let Some((path, text, offset)) = self.at(&params) else {
            return Ok(Value::Null);
        };
        let Some((TokenKind::Account, r)) = text::token_at(&text, offset) else {
            return Ok(Value::Null);
        };
        let Some(ledger) = &self.ledger else {
            return Ok(Value::Null);
        };
        let account = &text[r.clone()];
        let value = if ledger.unread.is_empty() {
            let Some(day) = self
                .entry_date(&path, offset)
                .or_else(|| ledger.directives.last().map(|d| d.date))
            else {
                return Ok(Value::Null);
            };
            let shown = balance::show(&balance::on(ledger, account, day));
            self.say(
                format!("**{account}** at the end of {day}: {shown}"),
                format!("**{account}** {day} 日终余额：{shown}"),
            )
        } else {
            let n = ledger.unread.len();
            self.say(
                format!("The ledger wasn't read in full ({n} not read), so no balance is shown."),
                format!("账本没有读全（{n} 个文件没读到），所以不显示余额。"),
            )
        };
        Ok(json!({
            "contents": {"kind": "markdown", "value": value},
            "range": self.range_in(&path, &text, r),
        }))
    }

    /// An account's `open`, a currency's `commodity`.
    fn definition(&mut self, params: Value) -> Answer {
        let Some((_, text, offset)) = self.at(&params) else {
            return Ok(Value::Null);
        };
        let found = match text::token_at(&text, offset) {
            Some((TokenKind::Account, r)) => self.index.opens.get(&text[r]),
            Some((TokenKind::Currency, r)) => self.index.commodities.get(&text[r]),
            _ => None,
        };
        let Some((file, bytes)) = found else {
            return Ok(Value::Null);
        };
        let t = self.text(file);
        Ok(
            json!({"uri": uri::from_path(file).as_str(), "range": self.range(&t, bytes.start..bytes.start)}),
        )
    }

    fn prepare_rename(&mut self, params: Value) -> Answer {
        let Some((path, text, offset)) = self.at(&params) else {
            return Ok(Value::Null);
        };
        Ok(match text::token_at(&text, offset) {
            Some((TokenKind::Account, r)) => {
                json!({"range": self.range_in(&path, &text, r.clone()), "placeholder": &text[r]})
            }
            _ => Value::Null,
        })
    }

    /// The account under the cursor, and every account under it, renamed in every file the ledger loads: each
    /// account's bytes and no other.
    fn rename(&mut self, params: Value) -> Answer {
        let Some((_, text, offset)) = self.at(&params) else {
            return Ok(Value::Null);
        };
        let new = params["newName"].as_str().unwrap_or("");
        let Some((TokenKind::Account, r)) = text::token_at(&text, offset) else {
            return Err((
                lsp_server::ErrorCode::InvalidParams,
                "not on an account".into(),
            ));
        };
        if !text::is_account(new) {
            return Err((
                lsp_server::ErrorCode::InvalidParams,
                format!("{new:?} is not an account name"),
            ));
        }
        let old = &text[r];
        let files: Vec<String> = self
            .ledger
            .as_ref()
            .map(|l| l.files.iter().map(|f| f.path.clone()).collect())
            .unwrap_or_default();
        let mut changes = serde_json::Map::new();
        for f in files {
            let t = self.text(&f);
            let edits: Vec<Value> = text::rename_account(&t, old, new)
                .into_iter()
                .map(|(r, n)| json!({"range": self.range(&t, r), "newText": n}))
                .collect();
            if !edits.is_empty() {
                changes.insert(uri::from_path(&f).as_str().to_owned(), Value::Array(edits));
            }
        }
        Ok(json!({"changes": changes}))
    }

    /// Each posting's running balance (its account and those under it, at units) at the end of its line.
    fn inlay_hints(&mut self, params: Value) -> Answer {
        let p: lsp::InlayHintParams = from(params)?;
        let path = uri::to_path(&p.text_document.uri).ok_or_else(not_a_file)?;
        let Some(ledger) = &self.ledger else {
            return Ok(json!([]));
        };
        if !ledger.unread.is_empty() {
            return Ok(json!([]));
        }
        let running = self.running.get_or_insert_with(|| balance::running(ledger));
        let text = self
            .db
            .as_ref()
            .and_then(|db| db.text(&path))
            .unwrap_or_default();
        let lines = Lines::new(&text);
        let (from_b, to_b) = (
            lines.offset(p.range.start, self.encoding),
            lines.offset(p.range.end, self.encoding),
        );
        let mut hints = Vec::new();
        for d in &ledger.directives {
            let Kind::Transaction { flag, postings, .. } = &d.kind else {
                continue;
            };
            if *d.meta.file != *path
                || *flag == 'P'
                || d.span.range().end < from_b
                || d.span.range().start > to_b
            {
                continue;
            }
            for posting in postings {
                let start = posting.span.range().start;
                let Some(t) = running.get(&(path.clone(), start)) else {
                    continue;
                };
                let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
                hints.push(json!({
                    "position": lines.position(end, self.encoding),
                    "label": format!("= {}", balance::show(t)),
                    "paddingLeft": true,
                }));
            }
        }
        Ok(Value::Array(hints))
    }

    /// Org-style sections, and each entry that spans lines.
    fn folding(&mut self, params: Value) -> Answer {
        let p: lsp::FoldingRangeParams = from(params)?;
        let path = uri::to_path(&p.text_document.uri).ok_or_else(not_a_file)?;
        let text = self.text(&path);
        let lines = Lines::new(&text);
        let line_of = |b: usize| lines.position(b, Encoding::Utf8).line as usize;
        let mut out: Vec<Value> = text::headings(&text)
            .into_iter()
            .filter(|h| h.lines.end > h.lines.start)
            .map(|h| json!({"startLine": h.lines.start, "endLine": h.lines.end, "kind": "region"}))
            .collect();
        if let Some(l) = &self.ledger {
            for d in l.directives.iter().filter(|d| *d.meta.file == *path) {
                let r = d.span.range();
                let (a, b) = (
                    line_of(r.start),
                    line_of(r.end.saturating_sub(1).max(r.start)),
                );
                if b > a {
                    out.push(json!({"startLine": a, "endLine": b}));
                }
            }
        }
        Ok(Value::Array(out))
    }

    /// The outline: org-style sections, nested by level.
    fn symbols(&mut self, params: Value) -> Answer {
        let p: lsp::DocumentSymbolParams = from(params)?;
        let path = uri::to_path(&p.text_document.uri).ok_or_else(not_a_file)?;
        let text = self.text(&path);
        let lines = Lines::new(&text);
        let mut stack: Vec<(usize, Value)> = Vec::new();
        let mut top: Vec<Value> = Vec::new();
        let close = |stack: &mut Vec<(usize, Value)>, top: &mut Vec<Value>| {
            let (_, done) = stack.pop().expect("one open");
            match stack.last_mut() {
                Some((_, parent)) => parent["children"]
                    .as_array_mut()
                    .expect("children")
                    .push(done),
                None => top.push(done),
            }
        };
        for h in text::headings(&text) {
            while stack.last().is_some_and(|(level, _)| *level >= h.level) {
                close(&mut stack, &mut top);
            }
            let first = lines.line(h.lines.start);
            let whole = first.start..lines.line(h.lines.end).end;
            stack.push((
                h.level,
                json!({
                    "name": if h.title.is_empty() { "*".to_owned() } else { h.title.clone() },
                    "kind": 3,
                    "range": lines.range(whole, self.encoding),
                    "selectionRange": lines.range(first, self.encoding),
                    "children": [],
                }),
            ));
        }
        while !stack.is_empty() {
            close(&mut stack, &mut top);
        }
        Ok(Value::Array(top))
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

/// How long the client is quiet before the server loads what changed.
const QUIET: std::time::Duration = std::time::Duration::from_millis(50);

/// Serves on stdin and stdout until the client says `exit`.
pub fn run<S: FileSource>(source: S) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (connection, io) = lsp_server::Connection::stdio();
    let mut server = Server::new(source);
    loop {
        let msg = match connection.receiver.try_recv() {
            Ok(m) => m,
            Err(crossbeam_channel::TryRecvError::Empty) => {
                // nothing waiting: after a moment's quiet (a keystroke's request comes right after its change),
                // load and publish what changed, then wait
                match connection.receiver.recv_timeout(QUIET) {
                    Ok(m) => m,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                        for out in server.idle() {
                            connection.sender.send(out)?;
                        }
                        match connection.receiver.recv() {
                            Ok(m) => m,
                            Err(_) => break,
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => break,
        };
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
