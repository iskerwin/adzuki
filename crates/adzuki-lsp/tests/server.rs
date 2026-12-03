//! The server driven in process, message by message, over fictional ledgers held in memory.

use std::collections::HashMap;

use adzuki_engine::{FileSource, SourceError, WalkDir};
use adzuki_lsp::Server;
use adzuki_lsp::uri::from_path;
use lsp_server::{Message, Notification, Request, RequestId};
use serde_json::{Value, json};

/// Files in memory, as on disk.
#[derive(Clone, Default)]
struct Disk(HashMap<String, String>);

impl FileSource for Disk {
    fn read(&self, p: &str) -> Result<String, SourceError> {
        self.0.get(p).cloned().ok_or(SourceError::NotFound)
    }
    fn glob(&self, pattern: &str) -> Result<Vec<String>, SourceError> {
        Ok(self
            .0
            .contains_key(pattern)
            .then(|| pattern.to_owned())
            .into_iter()
            .collect())
    }
    fn exists(&self, p: &str) -> bool {
        self.0.contains_key(p)
    }
    fn walk(&self, _: &str) -> Result<Vec<WalkDir>, SourceError> {
        Ok(Vec::new())
    }
}

struct Client {
    server: Server<Disk>,
    next: i32,
    /// The diagnostics last published, by URI.
    diagnostics: HashMap<String, Vec<Value>>,
    /// What `initialize` answered.
    init: Value,
}

impl Client {
    fn new(files: &[(&str, &str)], params: Value) -> Self {
        let disk = Disk(
            files
                .iter()
                .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
                .collect(),
        );
        let mut c = Self {
            server: Server::new(disk),
            next: 0,
            diagnostics: HashMap::new(),
            init: Value::Null,
        };
        c.init = c.request("initialize", params);
        c.notify("initialized", json!({}));
        c
    }

    fn take(&mut self, out: Vec<Message>) -> Option<Value> {
        let mut result = None;
        for m in out {
            match m {
                Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
                    let uri = n.params["uri"].as_str().unwrap().to_owned();
                    self.diagnostics
                        .insert(uri, n.params["diagnostics"].as_array().unwrap().clone());
                }
                Message::Response(r) => {
                    result = Some(
                        r.response_result
                            .unwrap_or_else(|e| panic!("{} {}", e.code, e.message)),
                    );
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        result
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let r = Request::new(RequestId::from(self.next), method.to_owned(), params);
        let out = self.server.handle(Message::Request(r));
        self.take(out).unwrap_or(Value::Null)
    }

    fn notify(&mut self, method: &str, params: Value) {
        let out = self.server.handle(Message::Notification(Notification::new(
            method.to_owned(),
            params,
        )));
        self.take(out);
    }

    fn open(&mut self, path: &str, text: &str) {
        let uri = from_path(path);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri.as_str(), "languageId": "beancount", "version": 1, "text": text}}),
        );
    }

    fn of(&self, path: &str) -> Vec<Value> {
        self.diagnostics
            .get(from_path(path).as_str())
            .cloned()
            .unwrap_or_default()
    }
}

fn utf16() -> Value {
    json!({"capabilities": {}})
}

fn utf8() -> Value {
    json!({"capabilities": {"general": {"positionEncodings": ["utf-8", "utf-16"]}}})
}

const MAIN: &str = "2024-01-01 open Assets:Cash\n\n2024-01-02 * \"午饭 🍜\"\n  Expenses:Food  12 CNY\n  Assets:Cash\n";

#[test]
fn initialize_agrees_on_an_encoding() {
    assert_eq!(
        Client::new(&[], utf8()).init["capabilities"]["positionEncoding"],
        "utf-8"
    );
    assert_eq!(
        Client::new(&[], utf16()).init["capabilities"]["positionEncoding"],
        "utf-16"
    );
}

#[test]
fn diagnostics_point_at_the_place_in_either_encoding() {
    for (params, character) in [(utf16(), 2), (utf8(), 2)] {
        let mut c = Client::new(&[("/l/main.bean", MAIN)], params);
        c.open("/l/main.bean", MAIN);
        let ds = c.of("/l/main.bean");
        // Expenses:Food is not open: the account itself, on line 4
        let d = ds
            .iter()
            .find(|d| d["message"].as_str().unwrap().contains("Expenses:Food"))
            .expect("unknown account");
        assert_eq!(
            d["range"]["start"],
            json!({"line": 3, "character": character})
        );
        assert_eq!(
            d["range"]["end"],
            json!({"line": 3, "character": character + "Expenses:Food".len()})
        );
        assert_eq!(d["source"], "adzuki");
    }
    // a Chinese account after an emoji: the encodings count the same bytes differently
    let text = "2024-01-01 open Assets:Cash\n2024-01-02 * \"🍜\"\n  Assets:Cash  -1 CNY\n  Expenses:餐饮\n";
    let range = |params| {
        let mut c = Client::new(&[("/l/m.bean", text)], params);
        c.open("/l/m.bean", text);
        c.of("/l/m.bean")
            .into_iter()
            .find(|d| d["message"].as_str().unwrap().contains("Expenses:餐饮"))
            .unwrap()["range"]
            .clone()
    };
    let (start, end) = (
        json!({"line": 3, "character": 2}),
        |n: usize| json!({"line": 3, "character": 2 + 9 + n}),
    );
    assert_eq!(range(utf8()), json!({"start": start, "end": end(6)}));
    assert_eq!(range(utf16()), json!({"start": start, "end": end(2)}));
}

#[test]
fn the_server_reports_what_check_reports() {
    let text =
        format!("{MAIN}2024-01-03 balance Assets:Cash  5 CNY\n2024-01-04 open Assets:Cash\n");
    let mut c = Client::new(&[("/l/main.bean", &text)], utf8());
    c.open("/l/main.bean", &text);
    let disk = Disk(HashMap::from([("/l/main.bean".to_owned(), text.clone())]));
    let ledger = adzuki_engine::load("/l/main.bean", &disk, adzuki_engine::Stage::Full);
    let want: Vec<&str> = adzuki_diag::diagnose(&ledger)
        .iter()
        .map(|d| d.code)
        .collect();
    let got: Vec<String> = c
        .of("/l/main.bean")
        .iter()
        .map(|d| d["code"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(got, want);
    assert!(want.len() >= 3, "{want:?}");
}

#[test]
fn changes_and_closing_update_the_diagnostics() {
    let mut c = Client::new(&[("/l/main.bean", MAIN)], utf16());
    c.open("/l/main.bean", MAIN);
    assert_eq!(c.of("/l/main.bean").len(), 1);
    let uri = from_path("/l/main.bean");
    let fixed = format!("2024-01-01 open Expenses:Food\n{MAIN}");
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri.as_str(), "version": 2}, "contentChanges": [{"text": fixed}]}),
    );
    assert_eq!(
        c.of("/l/main.bean"),
        Vec::<Value>::new(),
        "cleared once fixed"
    );
    // closed without saving: the file on disk, still unfixed
    c.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri.as_str()}}),
    );
    assert_eq!(c.of("/l/main.bean").len(), 1);
}

#[test]
fn a_fix_comes_as_a_quick_fix_with_its_edits() {
    let mut c = Client::new(&[("/l/main.bean", MAIN)], utf16());
    c.open("/l/main.bean", MAIN);
    let d = c.of("/l/main.bean")[0].clone();
    let uri = from_path("/l/main.bean");
    let actions = c.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": uri.as_str()}, "range": d["range"], "context": {"diagnostics": [d]}}),
    );
    let a = &actions.as_array().unwrap()[0];
    assert_eq!(a["kind"], "quickfix");
    let edits = a["edit"]["changes"][uri.as_str()].as_array().unwrap();
    assert!(
        edits[0]["newText"]
            .as_str()
            .unwrap()
            .contains("open Expenses:Food"),
        "{edits:?}"
    );
}

#[test]
fn formatting_equals_adzuki_format() {
    let text = "2024-01-01 open Assets:Cash\n2024-01-01 open Expenses:Food\n2024-01-02 * \"x\"\n  Expenses:Food 12.00 CNY\n  Assets:Cash\n";
    let mut c = Client::new(&[("/l/main.bean", text)], utf16());
    c.open("/l/main.bean", text);
    let uri = from_path("/l/main.bean");
    let edits = c.request(
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri.as_str()}, "options": {"tabSize": 2, "insertSpaces": true}}),
    );
    // apply the edits from the end, as a client does
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let offset = |p: &Value| {
        let line = p["line"].as_u64().unwrap() as usize;
        lines[..line].iter().map(|l| l.len()).sum::<usize>()
            + p["character"].as_u64().unwrap() as usize
    };
    let mut out = text.to_owned();
    let mut edits: Vec<&Value> = edits.as_array().unwrap().iter().collect();
    edits.sort_by_key(|e| std::cmp::Reverse(offset(&e["range"]["start"])));
    for e in edits {
        out.replace_range(
            offset(&e["range"]["start"])..offset(&e["range"]["end"]),
            e["newText"].as_str().unwrap(),
        );
    }
    assert_eq!(
        out,
        adzuki_edit::format(text, adzuki_edit::Style::default())
    );
    assert_ne!(out, text);
}

#[test]
fn an_unread_include_shows_on_its_include_line() {
    let main = "2024-01-01 open Assets:Cash\ninclude \"gone.bean\"\n";
    let mut c = Client::new(&[("/l/main.bean", main)], utf16());
    c.open("/l/main.bean", main);
    let ds = c.of("/l/main.bean");
    let d = ds
        .iter()
        .find(|d| d["code"] == "E0701")
        .expect("the missing include");
    assert_eq!(d["range"]["start"], json!({"line": 1, "character": 0}));
    assert_eq!(
        d["range"]["end"],
        json!({"line": 1, "character": main.lines().nth(1).unwrap().len()})
    );
}

#[test]
fn shutdown_and_exit() {
    let mut c = Client::new(&[], utf16());
    assert_eq!(c.request("shutdown", Value::Null), Value::Null);
    c.notify("exit", Value::Null);
    assert!(c.server.exited());
}
