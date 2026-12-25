//! `adzuki mcp`'s side of the protocol, both revisions. The official client is in `oracle/api_diff.py`.

use adzuki_core::Date;
use adzuki_rava::{Rava, mcp};
use serde_json::{Value, json};

fn talk(name: &str, write: bool, messages: &[Value]) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("adzuki-mcp-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.bean");
    std::fs::write(&main, "2020-01-01 open Assets:Bank\n").unwrap();
    let rava = Rava::new(&[main.to_str().unwrap().to_owned()], None, || {
        Date::new(2021, 6, 15).unwrap()
    });
    let mut lines = String::new();
    for m in messages {
        lines += &m.as_str().map_or_else(|| m.to_string(), str::to_owned);
        lines.push('\n');
    }
    let mut out = Vec::new();
    mcp::run(&rava, write, lines.as_bytes(), &mut out).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let out = String::from_utf8(out).unwrap();
    out.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn modern(id: u32, method: &str, mut params: Value, version: &str) -> Value {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

#[test]
fn a_client_with_a_handshake() {
    let ask = |id: u32, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let out = talk(
        "old",
        false,
        &[
            ask(1, "tools/list", json!({})),
            ask(
                2,
                "initialize",
                json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
            ),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            ask(3, "tools/list", json!({})),
            ask(4, "tools/call", json!({"name": "ledger"})),
            ask(5, "tools/call", json!({"name": "add", "arguments": {}})),
            ask(6, "ping", json!({})),
            ask(7, "resources/list", json!({})),
            ask(8, "initialize", json!({"protocolVersion": "1999-01-01"})),
        ],
    );
    let ids: Vec<u64> = out.iter().map(|m| m["id"].as_u64().unwrap()).collect();
    // the notification has no answer
    assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(out[0]["error"]["code"], -32602);
    assert_eq!(out[1]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(out[2]["result"]["tools"].as_array().unwrap().len(), 6);
    assert!(out[2]["result"].get("resultType").is_none());
    assert_eq!(out[3]["result"]["isError"], false);
    // it is not there for who may only read
    assert_eq!(out[4]["error"]["code"], -32602);
    assert_eq!(out[5]["result"], json!({}));
    assert_eq!(out[6]["error"]["code"], -32601);
    assert_eq!(out[7]["result"]["protocolVersion"], "2025-11-25");
}

#[test]
fn a_client_without_one() {
    let now = "2026-07-28";
    let mut bare = modern(3, "tools/list", json!({}), now);
    bare["params"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove("io.modelcontextprotocol/clientCapabilities");
    let out = talk(
        "new",
        true,
        &[
            modern(1, "server/discover", json!({}), now),
            modern(2, "tools/list", json!({}), "1900-01-01"),
            bare,
            modern(4, "tools/list", json!({}), now),
            modern(
                5,
                "tools/call",
                json!({"name": "query", "arguments": {"query": "SELECT nothing"}}),
                now,
            ),
            Value::String("not json".into()),
            json!([1]),
        ],
    );
    let r = &out[0]["result"];
    assert_eq!(
        (&r["supportedVersions"], &r["resultType"]),
        (&json!([now]), &json!("complete"))
    );
    assert!(r["ttlMs"].is_u64() && r["cacheScope"].is_string());
    assert_eq!(out[1]["error"]["code"], -32022);
    assert_eq!(out[1]["error"]["data"]["supported"], json!([now]));
    assert_eq!(out[2]["error"]["code"], -32602);
    assert_eq!(out[3]["result"]["tools"].as_array().unwrap().len(), 9);
    // a query that is wrong is for the agent to put right, not an error of the protocol
    assert_eq!(out[4]["result"]["isError"], true);
    assert_eq!(out[5]["error"]["code"], -32700);
    assert_eq!(out[6]["error"]["code"], -32600);
}

/// The operations and their arguments are what programs rely on: a change to them needs a new version (docs/api.md).
/// `ADZUKI_RECORD=1 cargo test -p adzuki-rava --test mcp` records it.
#[test]
fn the_operations_are_as_recorded() {
    let out = talk(
        "table",
        true,
        &[modern(1, "tools/list", json!({}), "2026-07-28")],
    );
    let now =
        json!({"version": adzuki_rava::api::VERSION, "operations": out[0]["result"]["tools"]});
    let now = serde_json::to_string_pretty(&now).unwrap() + "\n";
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/api-operations.json"
    );
    if std::env::var_os("ADZUKI_RECORD").is_some() {
        std::fs::write(file, &now).unwrap();
    }
    assert_eq!(std::fs::read_to_string(file).unwrap(), now);
}
