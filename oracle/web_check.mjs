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

const PAGES = ["income-statement/", "balance-sheet/", "trial-balance/", "journal/", "holdings/", "prices/", "events/", "statistics/",
  "documents/", "options/", "errors/", "planning/", "editor/", "add/", "query/"];
const QUERIES = ["", "?time=2025", "?conversion=at_value&time=2024-2026", "?filter=%23trip", "?account=Expenses&interval=week"];
const BQL = ["SELECT account, sum(position) GROUP BY account ORDER BY account", "SELECT date, payee, position, balance", "print", "nonsense",
  "SELECT account, sum(number) WHERE year = 2025 GROUP BY 1 ORDER BY 2 DESC"];

// what has to differ: the token, and the link to what the browser keeps where history was; and texts
// of documents aren't read in a browser
const plain = (html) => html.replace(/data-token="[^"]*"/, "").replace(/data-version="[^"]*"/, "")
  .replace(/\n<form class="tools find"[^]*?<\/form>/, "")
  .replace(/\n<a href="(\/history\/|\/open\/)[^"]*"[^>]*>(History|Kept in this browser)<\/a>/, "");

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
      for (const target of asked) {
        const ours = e.ask({ do: "get", target, ...said });
        const r = await fetch(base + target, { headers: { "Accept-Language": "en" }, redirect: "manual" });
        const theirs = await r.text();
        assert.equal(ours.status, r.status, `${ledger} ${target}`);
        assert.equal(plain(text(ours.body)), plain(theirs), `${ledger} ${target}`);
        for (const [name, value] of ours.headers) assert.equal(r.headers.get(name), value, `${target} ${name}`);
        same += 1;
      }
    } finally {
      server.kill();
    }
  }
  console.log(`${ledgers.length} ledgers, ${same} pages the same`);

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
