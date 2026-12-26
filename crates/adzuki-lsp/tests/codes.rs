//! Every diagnostic code through the server: `tests/codes/CODE.beancount` (or a folder `CODE/` whose ledger is
//! `main.beancount`) reaches it, the server publishes what `adzuki check` reports, a code with a fix has one, and
//! each fix comes back as a quick fix with its edits. A code without a fixture fails, unless it is a fallback no
//! adzuki message reaches.

use std::path::Path;

use adzuki_engine::{FsSource, Stage, load};
use adzuki_lsp::Server;
use adzuki_lsp::position::{Encoding, Lines};
use adzuki_lsp::uri::from_path;
use lsp_server::{Message, Notification, Request, RequestId};
use serde_json::{Value, json};

/// The fallbacks a message no rule knows takes, which no adzuki message reaches (docs/editor.md); adzuki-diag tests
/// them with such a message. E0900 is a WASM plugin's own, and nothing runs those here: oracle/plugins_diff.py does.
const UNREACHED: [&str; 4] = ["E0200", "E0400", "E0600", "E0900"];

/// The codes with a fix, kept here too: a fixer added or lost changes this list.
const FIXED: [&str; 4] = ["E0101", "E0401", "E0402", "E0501"];

fn send(server: &mut Server<FsSource>, msg: Message) -> (Vec<Value>, Option<Value>) {
    let mut published = Vec::new();
    let mut result = None;
    for m in server.handle(msg) {
        match m {
            Message::Notification(n) => published.push(n.params),
            Message::Response(r) => result = Some(r.response_result.expect("no error")),
            Message::Request(r) => panic!("unexpected {r:?}"),
        }
    }
    (published, result)
}

#[test]
fn every_code_through_the_server() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/codes");
    let mut fixtures: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    fixtures.sort();
    let codes = adzuki_diag::codes();
    for f in &fixtures {
        assert!(codes.contains(&f.as_str()), "{f} is no code");
    }
    let missing: Vec<&str> = codes
        .iter()
        .copied()
        .filter(|c| !fixtures.iter().any(|f| f == c))
        .collect();
    assert_eq!(missing, UNREACHED, "codes without a fixture");
    let mut fixable = adzuki_diag::fixable();
    fixable.sort();
    assert_eq!(fixable, FIXED, "codes with a fix");

    for code in &fixtures {
        let path = dir.join(code);
        let (root, open) = if path.is_dir() {
            // one of adzuki's extensions needs a main file that may have them
            let root = ["main.adzuki", "main.beancount"]
                .map(|n| path.join(n))
                .into_iter()
                .find(|p| p.exists())
                .unwrap_or_else(|| path.join("main.beancount"));
            // a folder without its root opens another of its files (E0702)
            let open = if root.exists() {
                root.clone()
            } else {
                std::fs::read_dir(&path)
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path()
            };
            (root, open)
        } else {
            let file = dir.join(format!("{code}.beancount"));
            (file.clone(), file)
        };
        let (root, open) = (root.to_str().unwrap(), open.to_str().unwrap());
        let text = std::fs::read_to_string(open).unwrap();

        let mut server = Server::new(FsSource);
        let init = json!({
            "capabilities": {"general": {"positionEncodings": ["utf-8"]}},
            "initializationOptions": {"ledger": root},
        });
        send(
            &mut server,
            Message::Request(Request::new(RequestId::from(1), "initialize".into(), init)),
        );
        let (mut published, _) = send(
            &mut server,
            Message::Notification(Notification::new(
                "textDocument/didOpen".into(),
                json!({"textDocument": {"uri": from_path(open).as_str(), "languageId": "beancount", "version": 1, "text": text}}),
            )),
        );

        // the pause after it: the ledger loads and its diagnostics are published
        published.extend(server.idle().into_iter().filter_map(|m| match m {
            Message::Notification(n) => Some(n.params),
            _ => None,
        }));

        // what `adzuki check` reports, file by file, in order
        let want = adzuki_diag::diagnose(&load(root, &FsSource, Stage::Full));
        let got: Vec<(String, String)> = published
            .iter()
            .flat_map(|p| {
                let uri = p["uri"].as_str().unwrap().to_owned();
                p["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(move |d| (uri.clone(), d["code"].as_str().unwrap().to_owned()))
            })
            .collect();
        assert!(got.iter().any(|(_, c)| c == code), "{code}: {got:?}");
        let mut want_codes: Vec<&str> = want.iter().map(|d| d.code).collect();
        let mut got_codes: Vec<&str> = got.iter().map(|(_, c)| c.as_str()).collect();
        want_codes.sort();
        got_codes.sort();
        assert_eq!(got_codes, want_codes, "{code}");

        // a code with a fix has one here
        if FIXED.contains(&code.as_str()) {
            assert!(
                want.iter().any(|d| d.code == code && !d.fixes.is_empty()),
                "{code}: no fix"
            );
        }
        // each fix, at its diagnostic, as a quick fix with the same edits
        for d in want.iter().filter(|d| !d.fixes.is_empty()) {
            let place = d.place.as_ref().expect("a fix has a place");
            let t = std::fs::read_to_string(&place.file).unwrap();
            let lines = Lines::new(&t);
            let range = lines.range(place.range.clone(), Encoding::Utf8);
            let (_, actions) = send(
                &mut server,
                Message::Request(Request::new(
                    RequestId::from(2),
                    "textDocument/codeAction".into(),
                    json!({"textDocument": {"uri": from_path(&place.file).as_str()}, "range": range, "context": {"diagnostics": []}}),
                )),
            );
            let actions = actions.unwrap();
            for f in &d.fixes {
                let a = actions
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["title"] == f.title.en)
                    .unwrap_or_else(|| panic!("{code}: no action {:?} in {actions}", f.title.en));
                assert_eq!(a["kind"], "quickfix");
                let n: usize = a["edit"]["changes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|e| e.as_array().unwrap().len())
                    .sum();
                assert_eq!(n, f.edits.len(), "{code}");
                for (file, e) in &f.edits {
                    let t = std::fs::read_to_string(file).unwrap();
                    let r = Lines::new(&t).range(e.range.clone(), Encoding::Utf8);
                    let edits = &a["edit"]["changes"][from_path(file).as_str()];
                    assert!(
                        edits
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|x| x["newText"] == e.text.as_str()
                                && x["range"] == serde_json::to_value(r).unwrap()),
                        "{code}: {edits}"
                    );
                }
            }
        }
    }
}
