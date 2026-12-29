// Rava in a browser (build/web) says what `adzuki serve` says, page by page, and keeps what is written.
//
//   node web_check.mjs ADZUKI [LEDGER...]     by default the ledgers in ledgers/
//
// The module runs here over files in memory, as in the service worker; `adzuki serve` over the same files on disk.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { cpSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import vm from "node:vm";

const here = import.meta.dirname;
const web = join(here, "../build/web");
vm.runInThisContext(readFileSync(join(web, "open/engine.js"), "utf8"));
const { Files, Engine } = globalThis.Adzuki;
const module = new WebAssembly.Module(readFileSync(join(web, "open/adzuki.wasm")));
const [program, ...named] = process.argv.slice(2);
const ledgers = named.length ? named.map((p) => resolve(p))
  : readdirSync(join(here, "ledgers")).filter((n) => n.endsWith(".beancount")).map((n) => join(here, "ledgers", n));

const d = new Date();
const today = [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
const said = { language: "en", today, kept: 0 };
const text = (b) => new TextDecoder().decode(b);
const folder = realpathSync(mkdtempSync(join(tmpdir(), "adzuki-web-")));

const under = (at) => readdirSync(at, { recursive: true }).map((n) => join(at, n)).filter((p) => statSync(p).isFile());

async function engine(main, version, token) {
  const files = new Files(under(dirname(main)).map((p) => [p, new Uint8Array(readFileSync(p))]));
  const e = await Engine.start(module, files);
  e.ask({ do: "open", ledger: main, token, version, ...said });
  return e;
}

const PAGES = ["overview/", "payees/", "income-statement/", "balance-sheet/", "trial-balance/", "journal/", "holdings/", "prices/", "events/", "statistics/",
  "documents/", "options/", "errors/", "planning/", "claims/", "people/", "accounts/", "editor/", "add/", "query/"];
for (const path of [...PAGES, "import/", "history/", "sync/"]) {
  assert(readFileSync(join(web, path, "index.html"), "utf8").match(/data-pages="([^"]+)"/)[1].split(" ").includes(path.slice(0, -1)), path);
}
const QUERIES = ["", "?time=2025", "?conversion=at_value&time=2024-2026", "?filter=%23trip", "?account=Expenses&interval=week", "?search=food%7C%E6%9C%AC%E6%9C%88%20%3E2&month=latest"];
const BQL = ["SELECT account, sum(position) GROUP BY account ORDER BY account", "SELECT date, payee, position, balance", "print", "nonsense",
  "SELECT account, sum(number) WHERE year = 2025 GROUP BY 1 ORDER BY 2 DESC"];

// what has to differ: the token, the link to what the browser keeps where history was, and no link to sync, as there
// is no git, nor buttons to ask for prices; and texts of documents aren't read in a browser, nor
// are documents taken away kept there
const plain = (html) => html.replace(/data-token="[^"]*"/, "").replace(/ data-bin>/, ">").replace(/data-version="[^"]*"/, "")
  .replace(/ data-export-error="[^"]*"/, "")
  .replace(/<a class="pending" href="\/open\/"[^>]*>[^<]*<b>\d+<\/b><\/a>/, "")
  .replace(/\n<form class="tools find"[^]*?<\/form>/, "")
  .replace(/\n<a href="(\/history\/|\/open\/)[^"]*"[^>]*>(History|Kept in this browser)<\/a>/, "")
  .replace(/\n<a href="\/sync\/[^"]*"[^>]*>Sync<\/a>/, "")
  .replace(/<button type="button" class="get">[^<]*<\/button>/, "")
  .replace(/<button type="button" class="candles"[^>]*>[^<]*<\/button>/, "")
  .replace(/<a href="\/history\/[^"]*">[^<]*<\/a>/, "");

const LEDGER = `option "operating_currency" "EUR"
option "documents" "papers"
include "more.beancount"
2026-01-01 custom "fava-option" "import-config" "import.toml"
2026-01-01 custom "fava-option" "import-dirs" "statements"
2026-01-01 open Assets:Bank
2026-01-01 open Assets:Cash
2026-01-01 open Expenses:Food
2026-01-01 open Expenses:Fun

2026-02-01 * "Shop" "Lunch"  ; kept
  Expenses:Food   7.50 EUR
  Assets:Cash    -7.50 EUR
`;
const MORE = `2026-03-01 * "Streamly" "Music"\r\n  Expenses:Fun  9 EUR\r\n  Assets:Bank\r\n`;
const CONFIG = `[[importer]]
name = "bank"
files = "*.csv"
account = "Assets:Bank"
currency = "EUR"
[importer.columns]
date = { column = "Date" }
amount = { column = "Amount" }
narration = "Text"
`;

// When, Merchant, Amount: 7 Feb 2026 Bread -3.25, 9 Feb 2026 Refund 1.5; made by openpyxl
const WORKBOOK = [
  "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",
  "AAAA",
].join("");

// the same requests to the server and to the module, on copies of one ledger: the same answers and the same files
async function writes(at) {
  const { mkdirSync } = await import("node:fs");
  for (const d of ["papers/Expenses/Food", "statements"]) mkdirSync(join(at, d), { recursive: true });
  for (const [n, t] of [["main.beancount", LEDGER], ["more.beancount", MORE], ["import.toml", CONFIG],
    ["papers/Expenses/Food/2026-02-01 lunch.txt", "a"]]) writeFileSync(join(at, n), t);
  const main = join(at, "main.beancount");
  const e = await engine(main, 1, "t".repeat(32));
  const server = spawn(program, ["serve", main, "--port", "0", "--today", today], { stdio: ["ignore", "pipe", "inherit"] });
  try {
    const base = await new Promise((done) => server.stdout.once("data", (b) => done(String(b).trim().replace(/\/$/, ""))));
    const sides = [
      { get: async (t) => text(e.ask({ do: "get", target: t, ...said }).body),
        post: async (t, body) => { const r = e.ask({ do: "post", target: t, token: "t".repeat(32), ...said }, body); return [r.status, text(r.body)]; } },
      { get: async (t) => (await fetch(base + t, { headers: { "Accept-Language": "en" } })).text(),
        post: async (t, body) => {
          const token = /data-token="([^"]*)"/.exec(await sides[1].get("/journal/"))[1];
          const r = await fetch(base + t, { method: "POST", body, headers: { "Accept-Language": "en", "X-Rava-Token": token, Origin: base } });
          return [r.status, await r.text()];
        } },
    ];
    // an entry's number is each run's own
    const entry = async (side, payee) => {
      const id = /\/entry\/(\d+)/.exec(await side.get(`/journal/?filter=${encodeURIComponent(`payee:"${payee}"`)}`))[1];
      return { id, was: JSON.parse(await side.get(`/was?id=${id}`)).was };
    };
    const source = async (side, name) => JSON.parse(await side.get(`/source?file=${encodeURIComponent(join(at, name))}`));
    const paper = "papers/Expenses/Food/2026-02-01 lunch.txt";
    const shop = { kind: "transaction", date: "2026-02-10", flag: "*", payee: "Market", narration: "番茄", marks: "#a ^b",
      postings: [{ account: "Expenses:Food", amount: "3 EUR" }, { account: "Assets:Cash", amount: "" }] };
    const steps = {
      "look at a new entry": () => ["/edit/add", { ...shop, look: true }],
      "add": () => ["/edit/add", shop],
      "add to another file": () => ["/edit/add", { ...shop, date: "2026-03-02", file: join(at, "more.beancount") }],
      "add with an error": () => ["/edit/add", { ...shop, postings: [shop.postings[0], { account: "Assets:None", amount: "" }] }],
      "add a balance": () => ["/edit/add", { kind: "balance", date: "2026-04-01", account: "Assets:Cash", amount: "-13.50 EUR" }],
      "add a note": () => ["/edit/add", { kind: "note", date: "2026-04-02", account: "Assets:Cash", comment: "counted" }],
      "spend": () => ["/edit/add", { kind: "expense", date: "2026-04-11", sum: "10÷3+1", currency: "EUR", category: "Expenses:Food", from: "Assets:Cash", payee: "Market", narration: "tea" }],
      "move": () => ["/edit/add", { kind: "transfer", date: "2026-04-12", sum: "20", currency: "EUR", from: "Assets:Bank", to: "Assets:Cash" }],
      "spend without an amount": () => ["/edit/add", { kind: "expense", date: "2026-04-11", sum: "", currency: "EUR", category: "Expenses:Food", from: "Assets:Cash" }],
      "change": async (s) => { const x = await entry(s, "Streamly"); return ["/edit/entry", { ...x, text: '2026-03-01 * "Streamly" "Films"\n  Expenses:Fun  9 EUR\n  Assets:Bank\n' }]; },
      "delete": async (s) => ["/edit/delete", { ...(await entry(s, "Market")), force: true }],
      "save a source": async (s) => { const x = await source(s, "main.beancount"); return ["/edit/source", { file: join(at, "main.beancount"), was: x.was, text: `${x.text}\n; the end\n` }]; },
      "ask the editor": async (s) => { const x = await source(s, "main.beancount"); return ["/edit/ask", { file: join(at, "main.beancount"), text: `${x.text}2026-05-01 open Bad\n`, what: "check" }]; },
      "add a document": () => ["/edit/document?account=Expenses%3AFood&date=2026-02-10&name=bill.txt", "bytes"],
      "move a document": () => ["/edit/move", { file: join(at, paper), name: "2026-02-02 moved.txt", account: "Expenses:Fun", folder: "papers", date: "" }],
      // never offered in a browser, as texts aren't read there; the request is the same
      "link a document": async (s) => ["/edit/link", { file: join(at, "papers/Expenses/Food/2026-02-10 bill.txt"), ...(await entry(s, "Shop")) }],
      "add a recurring entry": () => ["/edit/import", { entries: ['2026-03-01 custom "recurring" "Music" "monthly" Assets:Bank -9 EUR Expenses:Fun\n'], file: "" }],
      "put in a statement": () => ["/edit/statement?name=jan.csv", "Date,Text,Amount\n2026-01-20,Tea,-2.50\n"],
      "import": () => ["/edit/import", { entries: ['2026-01-20 * "Tea"\n  Assets:Bank  -2.50 EUR\n  Expenses:Food\n'], file: "" }],
      "file the statement": () => ["/edit/move", { file: join(at, "statements/jan.csv"), name: "jan.csv", account: "Assets:Bank", folder: "papers", date: "2026-01-31" }],
      "unlink a document": () => ["/edit/unlink", { file: join(at, "papers/Expenses/Food/2026-02-10 bill.txt") }],
      "put in a statement of another kind": () => ["/edit/statement?name=other 1.txt", "Card 1\r\nWhen;Merchant;Paid out;Paid in\r\n05/02/2026;Tea;1.234,50;\r\n25/02/2026;Pay;;2,00\r\nTotal;;;\r\n"],
      "settle its columns": async (s) => {
        const query = new URLSearchParams({ map: join(at, "statements/other 1.txt"), account: "Assets:Bank" }).toString();
        const page = await s.get(`/import/?${query}`);
        assert.ok(page.includes("2 entries, 1 rows passed over") && page.includes("-1234.50 EUR"), page.slice(page.indexOf("<main")));
        return ["/edit/importer", { query, was: /data-was="(\w+)"/.exec(page)[1] }];
      },
      "put in a workbook": () => ["/edit/statement?name=card.xlsx", Buffer.from(WORKBOOK, "base64")],
      "settle the workbook's columns": async (s) => {
        const query = new URLSearchParams({ map: join(at, "statements/card.xlsx"), account: "Assets:Bank" }).toString();
        const page = await s.get(`/import/?${query}`);
        assert.ok(page.includes("2 entries, 0 rows passed over") && page.includes("-3.25 EUR"), page.slice(page.indexOf("<main")));
        return ["/edit/importer", { query, was: /data-was="(\w+)"/.exec(page)[1] }];
      },
      "shared settings": () => ["/edit/settings", { changes: [{ do: "title", group: "Expenses:Food", value: "吃" }, { do: "file", group: "transactions", value: "years/{year}.beancount" }] }],
      "a setting that doesn't fit": () => ["/edit/settings", { changes: [{ do: "file", group: "price", value: "../x" }] }],
      "spend into a new file": () => ["/edit/add", { kind: "expense", date: "2027-01-11", sum: "4", currency: "EUR", category: "Expenses:Food", from: "Assets:Cash", payee: "Market" }],
      "open an account": () => ["/edit/account", { do: "open", account: "Liabilities:Card", date: "2026-01-01", name: "Blue", currencies: "EUR", statement_day: "5", due_day: "20" }],
      "a subscription": () => ["/edit/subscription", { do: "new", name: "Tunes", every: "monthly", amount: "5", currency: "EUR", date: "2026-01-02", account: "Expenses:Food", funding: "Assets:Cash" }],
      "a budget": () => ["/edit/budget", { do: "new", account: "Expenses:Food", every: "monthly", amount: "50", currency: "EUR", date: "2026-01-01" }],
      "what renaming comes to": () => ["/edit/account", { do: "rename", account: "Expenses:Fun", to: "Expenses:Play", look: true }],
      "rename an account": () => ["/edit/account", { do: "rename", account: "Expenses:Fun", to: "Expenses:Play" }],
      "undo": async (s) => ["/edit/undo", { version: (await s.get("/version")).trim() }],
    };
    let written = 0;
    for (const [name, step] of Object.entries(steps)) {
      const answers = [];
      for (const side of sides) {
        const [target, v] = await step(side);
        const [status, body] = await side.post(target, Buffer.isBuffer(v) ? new Uint8Array(v) : new TextEncoder().encode(typeof v === "string" ? v : JSON.stringify(v)));
        answers.push([status, body.replace(/"version":"?\d+"?/, "")]);
      }
      assert.deepEqual(answers[0], answers[1], name);
      if (name === "what renaming comes to") assert.match(answers[0][1], /1 documents move/);
      const want = { "add with an error": 422, "spend without an amount": 400, "a setting that doesn't fit": 400 }[name] ?? 200;
      assert.equal(answers[0][0], want, `${name}: ${answers[0][1]}`);
      const disk = new Map(under(at).map((p) => [p, readFileSync(p).toString("latin1")]));
      const ours = new Map([...e.files.all.keys()].sort().map((p) => [p, Buffer.from(e.files.bytes(p)).toString("latin1")]));
      assert.deepEqual([...ours], [...disk].sort(([a], [b]) => (a < b ? -1 : 1)), name);
      assert.equal(plain(await sides[0].get("/import/")), plain(await sides[1].get("/import/")), name);
      if (name === "put in a statement") {
        const review = `/import/?file=${encodeURIComponent(join(at, "statements/jan.csv"))}`;
        const [a, b] = [await sides[0].get(review), await sides[1].get(review)];
        assert.ok(a.includes("Tea") && a.includes("<textarea"), a.slice(a.indexOf("<main")));
        assert.equal(plain(a), plain(b), review);
      }
      written += 1;
    }
    console.log(`${written} writes, the same files`);
  } finally {
    server.kill();
  }
}

let same = 0;
try {
  for (const [i, ledger] of ledgers.entries()) {
    const at = join(folder, String(i));
    cpSync(ledger, join(at, basename(ledger)));
    const beside = join(dirname(ledger), "rava-documents");
    if (!named.length) cpSync(beside, join(at, "rava-documents"), { recursive: true });
    const main = join(at, basename(ledger));
    const server = spawn(program, ["serve", main, "--port", "0", "--today", today], { stdio: ["ignore", "pipe", "inherit"] });
    try {
      const base = await new Promise((done) => server.stdout.once("data", (b) => done(String(b).trim().replace(/\/$/, ""))));
      const e = await engine(main, 1, "t".repeat(32));
      const asked = ["/", ...PAGES.flatMap((p) => QUERIES.map((q) => `/${p}${q}`)), ...BQL.map((q) => `/query/?query_string=${encodeURIComponent(q)}`)];
      const journal = text(e.ask({ do: "get", target: "/journal/", ...said }).body);
      asked.push(...[...journal.matchAll(/href="(\/entry\/\d+[^"]*)"/g)].slice(0, 5).map((m) => m[1].replaceAll("&amp;", "&")));
      asked.push(...[...journal.matchAll(/href="(\/account\/[^"]*)"/g)].slice(0, 5).map((m) => m[1].replaceAll("&amp;", "&")));
      const veiled = PAGES.map((p) => [`/${p}`, "on"]);
      for (const [target, veil] of [...asked.map((t) => [t, ""]), ...veiled]) {
        const ours = e.ask({ do: "get", target, veil, ...said });
        const r = await fetch(base + target, { headers: { "Accept-Language": "en", Cookie: `rava-veil=${veil}` }, redirect: "manual" });
        assert.equal(text(ours.body).includes("data-veiled"), veil === "on", target);
        const theirs = await r.text();
        assert.equal(ours.status, r.status, `${ledger} ${target}`);
        assert.equal(plain(text(ours.body)), plain(theirs), `${ledger} ${target}`);
        assert.ok(!text(ours.body).includes('href="/sync/'), `sync in a browser: ${target}`);
        for (const [name, value] of ours.headers) assert.equal(r.headers.get(name), value, `${target} ${name}`);
        same += 1;
      }
    } finally {
      server.kill();
    }
  }
  console.log(`${ledgers.length} ledgers, ${same} pages the same`);

  await writes(join(folder, "writes"));

  // what is written, and what is left after the worker was ended
  const main = join(folder, "main.beancount");
  writeFileSync(main, 'include "more.beancount"\n2026-01-01 open Assets:Cash\n2026-01-01 open Expenses:Food\n');
  writeFileSync(join(folder, "more.beancount"), '2026-02-01 * "Shop" "食物"\n  Expenses:Food  25.50 EUR\n  Assets:Cash\n');
  const files = new Files([main, join(folder, "more.beancount")].map((p) => [p, new Uint8Array(readFileSync(p))]));
  const token = "a".repeat(32);
  let e = await Engine.start(module, files);
  e.ask({ do: "open", ledger: main, token, version: 41, ...said });
  const get = (target) => text(e.ask({ do: "get", target, ...said }).body);
  const post = (target, v, t = token) => e.ask({ do: "post", target, token: t, ...said }, new TextEncoder().encode(JSON.stringify(v)));
  assert.equal(get("/version"), "42");
  const id = /\/entry\/(\d+)/.exec(get("/journal/"))[1];
  const { was } = JSON.parse(get(`/was?id=${id}`));
  const now = '2026-02-01 * "Shop" "食物"\n  Expenses:Food  26.50 EUR\n  Assets:Cash\n';
  assert.equal(post("/edit/entry", { id, was, text: now }, "wrong").status, 403);
  assert.equal(files.written.size, 0);
  // as long as it was: only its time says it changed
  const done = post("/edit/entry", { id, was, text: now });
  assert.equal(done.status, 200, text(done.body));
  assert.equal(done.version, 43);
  assert.deepEqual([...files.written], [join(folder, "more.beancount")]);
  assert.equal(text(files.bytes(join(folder, "more.beancount"))), now);
  assert.ok(get("/journal/").includes("26.50"));
  e = await Engine.start(module, new Files([...files.all.keys()].map((p) => [p, files.bytes(p).slice()])));
  e.ask({ do: "open", ledger: main, token, version: 42, ...said });
  assert.equal(get("/version"), "43");
  assert.equal(JSON.parse(get(`/was?id=${id}`)).was.length > 0, true);
  // too deep a query ends the run or is refused; the next run is whole
  try { e.ask({ do: "get", target: `/query/?query_string=SELECT+${"(".repeat(20000)}1${")".repeat(20000)}`, ...said }); } catch { /* it ended */ }
  // a ledger that names a plugin says it can't run here
  const plugged = new Files([["/l/main.adzuki", new TextEncoder().encode('plugin "p.wasm"\n')], ["/l/p.wasm", new Uint8Array(8)]]);
  e = await Engine.start(module, plugged);
  e.ask({ do: "open", ledger: "/l/main.adzuki", token, version: 1, ...said });
  console.log(get("/errors/").match(/[^<>]*plugin[^<>]*/i)?.[0]);
  console.log("written and read again: ok");
} finally {
  rmSync(folder, { recursive: true });
}
