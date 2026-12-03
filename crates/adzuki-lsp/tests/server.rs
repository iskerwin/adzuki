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

    /// A notification, then a pause (the server's `idle`), as an editor's typing stops.
    fn notify(&mut self, method: &str, params: Value) {
        let mut out = self.server.handle(Message::Notification(Notification::new(
            method.to_owned(),
            params,
        )));
        out.extend(self.server.idle());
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
fn an_unread_include_shows_at_its_include() {
    let main = "2024-01-01 open Assets:Cash\ninclude \"gone.bean\"\n";
    let mut c = Client::new(&[("/l/main.bean", main)], utf16());
    c.open("/l/main.bean", main);
    let ds = c.of("/l/main.bean");
    let d = ds
        .iter()
        .find(|d| d["code"] == "E0701")
        .expect("the missing include");
    // the name the include gives
    assert_eq!(
        d["range"],
        json!({"start": {"line": 1, "character": 8}, "end": {"line": 1, "character": 19}})
    );
}

#[test]
fn shutdown_and_exit() {
    let mut c = Client::new(&[], utf16());
    assert_eq!(c.request("shutdown", Value::Null), Value::Null);
    c.notify("exit", Value::Null);
    assert!(c.server.exited());
}

const BOOK: &str = "2024-01-01 open Assets:Cash\n2024-01-01 open Expenses:Food\n2024-01-01 open Expenses:Fees\n2024-01-01 commodity KITE\n\n* 一月\n\n2024-01-02 * \"Cafe\" \"Lunch\" #trip ^inv-1\n  Expenses:Food  12.50 CNY\n  Assets:Cash\n\n2024-01-03 * \"Cafe\" \"Tea\"\n  Expenses:Food  3.00 CNY\n  Assets:Cash\n\n2024-01-04 * \"Market\" \"Fruit\"\n  Expenses:Food  5 CNY\n  Assets:Cash\n";

/// The client after opening `text` as /l/main.bean, with `edit` replacing it: the completion at the end of `edit`'s
/// first line that contains `|` (the cursor), the `|` removed.
fn complete_at(edit: &str) -> (Vec<Value>, Value) {
    let at = edit.find('|').unwrap();
    let text = edit.replace('|', "");
    let mut c = Client::new(&[("/l/main.bean", BOOK)], utf8());
    c.open("/l/main.bean", BOOK);
    let uri = from_path("/l/main.bean");
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri.as_str(), "version": 2}, "contentChanges": [{"text": text}]}),
    );
    let line = text[..at].matches('\n').count();
    let character = at - text[..at].rfind('\n').map_or(0, |i| i + 1);
    let r = c.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": line, "character": character}}),
    );
    let items = r["items"].as_array().cloned().unwrap_or_default();
    let first = items.first().cloned().unwrap_or(Value::Null);
    (items, first)
}

fn labels(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|i| i["label"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn completion_by_what_is_being_typed() {
    let (items, first) = complete_at(&format!("{BOOK}2024-01-05 * \"x\"\n  Ex:F|\n"));
    assert_eq!(labels(&items), ["Expenses:Fees", "Expenses:Food"]);
    let line = BOOK.lines().count() + 1;
    assert_eq!(
        first["textEdit"]["range"],
        json!({"start": {"line": line, "character": 2}, "end": {"line": line, "character": 6}})
    );
    // payees, most used first, over the quote the editor closed
    let (items, first) = complete_at(&format!("{BOOK}2024-01-05 * \"|\"\n"));
    assert_eq!(labels(&items), ["Cafe", "Market"]);
    assert_eq!(first["textEdit"]["newText"], "\"Cafe\"");
    let line = BOOK.lines().count();
    assert_eq!(
        first["textEdit"]["range"]["end"],
        json!({"line": line, "character": 15})
    );
    let (items, first) = complete_at(&format!("{BOOK}2024-01-05 * \"x\" #t|\n"));
    assert_eq!(
        (labels(&items), first["textEdit"]["newText"].clone()),
        (vec!["trip".to_owned()], json!("#trip"))
    );
    let (items, _) = complete_at(&format!("{BOOK}2024-01-05 * \"x\" ^|\n"));
    assert_eq!(labels(&items), ["inv-1"]);
    let (items, _) = complete_at(&format!("{BOOK}2024-01-05 * \"x\"\n  Expenses:Food  1 |\n"));
    assert_eq!(labels(&items), ["CNY", "KITE"]);
    let (items, _) = complete_at(&format!("{BOOK}; a note |\n"));
    assert!(items.is_empty());
}

fn position_of(text: &str, needle: &str, nth: usize) -> Value {
    let at = text.match_indices(needle).nth(nth).unwrap().0;
    let line = text[..at].matches('\n').count();
    json!({"line": line, "character": at - text[..at].rfind('\n').map_or(0, |i| i + 1)})
}

#[test]
fn hover_shows_the_balance_on_the_entrys_day() {
    let mut c = Client::new(&[("/l/main.bean", BOOK)], utf8());
    c.open("/l/main.bean", BOOK);
    let uri = from_path("/l/main.bean");
    // Expenses:Food in the second transaction, on 2024-01-03
    let h = c.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri.as_str()}, "position": position_of(BOOK, "Expenses:Food  3.00", 0)}),
    );
    assert_eq!(
        h["contents"]["value"],
        "**Expenses:Food** at the end of 2024-01-03: 15.50 CNY"
    );
    // not on an account: nothing
    let h = c.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri.as_str()}, "position": position_of(BOOK, "Cafe", 0)}),
    );
    assert_eq!(h, Value::Null);
    // a ledger not read in full shows no balance (deviation 21)
    let partial = format!("include \"gone.bean\"\n{BOOK}");
    let mut c = Client::new(&[("/l/main.bean", &partial)], utf8());
    c.open("/l/main.bean", &partial);
    let h = c.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri.as_str()}, "position": position_of(&partial, "Expenses:Food  3.00", 0)}),
    );
    assert!(
        h["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("wasn't read in full"),
        "{h}"
    );
    let hints = c.request(
        "textDocument/inlayHint",
        json!({"textDocument": {"uri": uri.as_str()}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 99, "character": 0}}}),
    );
    assert_eq!(hints, json!([]));
}

#[test]
fn definition_goes_to_the_open() {
    let mut c = Client::new(&[("/l/main.bean", BOOK)], utf16());
    c.open("/l/main.bean", BOOK);
    let uri = from_path("/l/main.bean");
    let d = c.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": uri.as_str()}, "position": position_of(BOOK, "Expenses:Food", 2)}),
    );
    assert_eq!(d["range"]["start"], json!({"line": 1, "character": 0}));
    let d = c.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": 3, "character": 22}}),
    );
    assert_eq!(
        d["range"]["start"],
        json!({"line": 3, "character": 0}),
        "KITE's commodity"
    );
}

#[test]
fn rename_changes_the_accounts_and_no_other_byte() {
    let main = format!("include \"more.bean\"\n{BOOK}");
    let more = "2024-02-01 * \"Expenses:Food is a string\"\n  Expenses:Food:Snacks  2 CNY ; Expenses:Food\n  Assets:Cash\n";
    let mut c = Client::new(&[("/l/main.bean", &main), ("/l/more.bean", more)], utf16());
    c.open("/l/main.bean", &main);
    let uri = from_path("/l/main.bean");
    let p = position_of(&main, "Expenses:Food", 1);
    let prep = c.request(
        "textDocument/prepareRename",
        json!({"textDocument": {"uri": uri.as_str()}, "position": p}),
    );
    assert_eq!(prep["placeholder"], "Expenses:Food");
    let edit = c.request(
        "textDocument/rename",
        json!({"textDocument": {"uri": uri.as_str()}, "position": p, "newName": "Expenses:餐饮"}),
    );
    let apply = |text: &str, file: &str| {
        let edits = edit["changes"][from_path(file).as_str()]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        // UTF-16 columns: these lines are ASCII before each account
        let offset = |p: &Value| {
            lines[..p["line"].as_u64().unwrap() as usize]
                .iter()
                .map(|l| l.len())
                .sum::<usize>()
                + p["character"].as_u64().unwrap() as usize
        };
        let mut out = text.to_owned();
        let mut edits: Vec<&Value> = edits.iter().collect();
        edits.sort_by_key(|e| std::cmp::Reverse(offset(&e["range"]["start"])));
        for e in edits {
            out.replace_range(
                offset(&e["range"]["start"])..offset(&e["range"]["end"]),
                e["newText"].as_str().unwrap(),
            );
        }
        out
    };
    // by hand: the account tokens, not the strings or comments that name them
    let by_hand_main = main.replace("Expenses:Food", "Expenses:餐饮");
    let by_hand_more = "2024-02-01 * \"Expenses:Food is a string\"\n  Expenses:餐饮:Snacks  2 CNY ; Expenses:Food\n  Assets:Cash\n";
    assert_eq!(apply(&main, "/l/main.bean"), by_hand_main);
    assert_eq!(apply(more, "/l/more.bean"), by_hand_more);
    // not an account name: refused
    let r = c.server.handle(Message::Request(Request::new(
        RequestId::from(99),
        "textDocument/rename".into(),
        json!({"textDocument": {"uri": uri.as_str()}, "position": p, "newName": "food"}),
    )));
    assert!(matches!(&r[0], Message::Response(r) if r.response_result.is_err()));
}

#[test]
fn inlay_hints_are_running_balances() {
    let mut c = Client::new(&[("/l/main.bean", BOOK)], utf8());
    c.open("/l/main.bean", BOOK);
    let uri = from_path("/l/main.bean");
    let hints = c.request(
        "textDocument/inlayHint",
        json!({"textDocument": {"uri": uri.as_str()}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 99, "character": 0}}}),
    );
    let got: Vec<(u64, String)> = hints
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            (
                h["position"]["line"].as_u64().unwrap(),
                h["label"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let line = |n: &str| BOOK[..BOOK.find(n).unwrap()].matches('\n').count() as u64;
    assert_eq!(
        got,
        [
            (line("  Expenses:Food  12.50"), "= 12.50 CNY".to_owned()),
            (
                line("  Expenses:Food  12.50") + 1,
                "= -12.50 CNY".to_owned()
            ),
            (line("  Expenses:Food  3.00"), "= 15.50 CNY".to_owned()),
            (line("  Expenses:Food  3.00") + 1, "= -15.50 CNY".to_owned()),
            (line("  Expenses:Food  5 CNY"), "= 20.50 CNY".to_owned()),
            (
                line("  Expenses:Food  5 CNY") + 1,
                "= -20.50 CNY".to_owned()
            ),
        ]
    );
    // at the end of the posting's line
    let first = &hints[0]["position"]["character"];
    assert_eq!(first, &json!("  Expenses:Food  12.50 CNY".len()));
}

#[test]
fn sections_fold_and_make_the_outline() {
    let text = format!("* 2024\n** 一月\n{BOOK}** 二月\n\n* 2025\n");
    let mut c = Client::new(&[("/l/main.bean", &text)], utf16());
    c.open("/l/main.bean", &text);
    let uri = from_path("/l/main.bean");
    let folds = c.request(
        "textDocument/foldingRange",
        json!({"textDocument": {"uri": uri.as_str()}}),
    );
    let folds: Vec<(u64, u64)> = folds
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["startLine"].as_u64().unwrap(),
                f["endLine"].as_u64().unwrap(),
            )
        })
        .collect();
    let line = |l: &str| text.lines().position(|x| x == l).unwrap() as u64;
    // "* 2024" runs to BOOK's own top-level "* 一月", without the blank line; each transaction is three lines
    let tx = line("2024-01-02 * \"Cafe\" \"Lunch\" #trip ^inv-1");
    for f in [
        (0, line("* 一月") - 2),
        (1, line("* 一月") - 2),
        (tx, tx + 2),
    ] {
        assert!(folds.contains(&f), "{f:?} in {folds:?}");
    }
    let outline = c.request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": uri.as_str()}}),
    );
    let names = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&outline), ["2024", "一月", "2025"]);
    assert_eq!(names(&outline[0]["children"]), ["一月"]);
    assert_eq!(names(&outline[1]["children"]), ["二月"]);
}

#[test]
fn completion_offers_at_most_200_and_says_there_are_more() {
    let mut text = String::new();
    for i in 0..250 {
        text.push_str(&format!("2024-01-01 open Assets:A{i:03}\n"));
    }
    let mut c = Client::new(&[("/l/main.bean", &text)], utf8());
    let typing = format!("{text}2024-01-02 * \"x\"\n  Assets:A\n");
    c.open("/l/main.bean", &typing);
    let uri = from_path("/l/main.bean");
    let line = typing.lines().count() - 1;
    let r = c.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": line, "character": 10}}),
    );
    assert_eq!(r["items"].as_array().unwrap().len(), 200);
    assert_eq!(r["isIncomplete"], true);
    let r = c.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": line, "character": 10}}),
    );
    assert_eq!(r["items"][0]["label"], "Assets:A000");
}

/// A keystroke doesn't load: completion answers at once from the text and the last load's names, and the
/// diagnostics come at the pause; a request that reads the ledger loads it first.
#[test]
fn typing_loads_at_the_pause() {
    let mut c = Client::new(&[("/l/main.bean", BOOK)], utf8());
    c.open("/l/main.bean", BOOK);
    let uri = from_path("/l/main.bean");
    let typed = format!("{BOOK}2024-01-05 * \"x\"\n  Ex:F\n  Expenses:Nope  1 CNY\n");
    let change = Message::Notification(Notification::new(
        "textDocument/didChange".into(),
        json!({"textDocument": {"uri": uri.as_str(), "version": 2}, "contentChanges": [{"text": typed}]}),
    ));
    assert!(c.server.handle(change).is_empty(), "no load on the change");
    let line = BOOK.lines().count() + 1;
    let completion = Message::Request(Request::new(
        RequestId::from(50),
        "textDocument/completion".into(),
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": line, "character": 6}}),
    ));
    let out = c.server.handle(completion);
    assert_eq!(out.len(), 1, "the answer alone, no diagnostics: {out:?}");
    // the pause publishes the unknown account
    let out = c.server.idle();
    assert!(
        matches!(&out[..], [Message::Notification(n)] if n.params.to_string().contains("Expenses:Nope")),
        "{out:?}"
    );
    assert!(c.server.idle().is_empty(), "loaded once");
    // a hover after another change loads first, so it reads the new text
    let more = format!("{typed}2024-01-06 * \"y\"\n  Expenses:Food  100 CNY\n  Assets:Cash\n");
    c.server.handle(Message::Notification(Notification::new(
        "textDocument/didChange".into(),
        json!({"textDocument": {"uri": uri.as_str(), "version": 3}, "contentChanges": [{"text": more}]}),
    )));
    let h = c.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri.as_str()}, "position": position_of(&more, "Expenses:Food  100", 0)}),
    );
    assert_eq!(
        h["contents"]["value"],
        "**Expenses:Food** at the end of 2024-01-06: 120.50 CNY"
    );
}

/// Incremental sync: each change's range, after the changes before it, in the agreed encoding.
#[test]
fn incremental_changes_apply_in_turn() {
    let text = "2024-01-01 open Assets:Cash\n2024-01-01 open Expenses:Food\n2024-01-02 * \"午饭 🍜\"\n  Expenses:Food  12 CNY\n  Assets:Cash\n";
    let mut c = Client::new(&[("/l/main.bean", text)], utf16());
    c.open("/l/main.bean", text);
    assert_eq!(c.of("/l/main.bean"), Vec::<Value>::new());
    let uri = from_path("/l/main.bean");
    // after the emoji (two UTF-16 units) on line 2: rename the narration's end, then the account on line 3
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri.as_str(), "version": 2}, "contentChanges": [
            {"range": {"start": {"line": 2, "character": 17}, "end": {"line": 2, "character": 17}}, "text": "!"},
            {"range": {"start": {"line": 3, "character": 11}, "end": {"line": 3, "character": 15}}, "text": "Drink"},
        ]}),
    );
    let ds = c.of("/l/main.bean");
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert!(
        ds[0]["message"]
            .as_str()
            .unwrap()
            .contains("Expenses:Drink")
    );
    let hover = c.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": 4, "character": 3}}),
    );
    assert_eq!(
        hover["contents"]["value"],
        "**Assets:Cash** at the end of 2024-01-02: -12 CNY"
    );
    let open = c.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": uri.as_str()}, "position": {"line": 4, "character": 3}}),
    );
    assert_eq!(open["range"]["start"], json!({"line": 0, "character": 0}));
}
