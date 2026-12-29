// A ledger from a GitHub repository in the browser version (web/open/github.js, web/sw.js): what is read, brought up to
// date and committed, over a real git repository behind an imitation of GitHub's API.
//
//   node hub_check.mjs     after scripts/build-web.sh

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import vm from "node:vm";
import { Hub } from "./hub.mjs";

const web = join(import.meta.dirname, "../build/web");
for (const f of ["engine.js", "github.js"]) vm.runInThisContext(readFileSync(join(web, "open", f), "utf8"));
const { first, pull, send, fill, named } = globalThis.AdzukiHub;
const [dec, enc] = [(b) => new TextDecoder().decode(b), (s) => new TextEncoder().encode(s)];

// the store, in memory
class Store {
  #files = new Map();
  #rest = {};
  #queue = Promise.resolve();
  alone = (work) => (this.#queue = this.#queue.catch(() => {}).then(work));
  about = async () => structuredClone(this.#rest.ledger);
  files = async () => [...this.#files];
  #choices = {};
  choices = async () => ({ ...this.#choices });
  choose = async (what, value) => { this.#choices[what] = value; };
  remote = async () => structuredClone({ base: this.#rest.base, sending: this.#rest.sending, key: this.#rest.key });
  replace = async (about, files, remote = {}) => {
    this.#files = new Map(files);
    this.#rest = structuredClone({ ledger: about, ...remote });
  };
  save = async (about, put, removed, remote = {}) => {
    Object.assign(this.#rest, structuredClone({ ledger: about, ...remote }));
    for (const [p, b] of put) this.#files.set(p, b);
    for (const p of removed) this.#files.delete(p);
  };
  // as the service worker does it
  async write(path, text) {
    const about = await this.about();
    const bytes = text === null ? undefined : enc(text);
    const [known, { base }] = [this.#files.has(path), await this.remote()];
    const without = (l) => l.filter((p) => p !== path);
    if (bytes) Object.assign(about, { changed: [...without(about.changed), path], removed: without(about.removed) });
    else Object.assign(about, { changed: without(about.changed), removed: base.files[path] ? [...without(about.removed), path] : about.removed });
    if (bytes && !known) about.added.push(path);
    about.version++;
    await this.save(about, bytes ? [[path, bytes]] : [], bytes ? [] : [path]);
  }
  async text(path) { return this.#files.has(path) ? dec(this.#files.get(path)) : undefined; }
}

const MAIN = `option "title" "Books"
option "operating_currency" "EUR"
option "documents" "papers"
include "years/2026.beancount"
2026-01-01 open Assets:Bank
2026-01-01 open Expenses:Food
`;
const YEAR = `2026-02-01 * "Shop" "Lunch"
  Expenses:Food   7.50 EUR
  Assets:Bank
`;
const PDF = "papers/Assets/Bank/2026-02-01 statement.pdf";

async function begin() {
  const hub = new Hub();
  hub.push({
    "main.beancount": MAIN, "years/2026.beancount": YEAR, [PDF]: "%PDF-1.4 fictional", ".gitignore": "*.tmp\n", ".github/x.yml": "on: push\n",
    "tool.sh": { text: "#!/bin/sh\n", mode: "100755" }, "link.beancount": { link: "main.beancount" }, "cafe\u0301/notes.txt": "old\n",
  });
  const store = new Store();
  const got = await first({ repo: "someone/books", branch: "", key: "secret", fetch: hub.serve }, 1e6);
  await store.replace({ id: "1", main: "/books/main.beancount", token: "t", version: 1, changed: [], removed: [], added: [], github: got.github },
    got.files, { base: got.base, key: "secret" });
  return { hub, store, get: { fetch: hub.serve } };
}
const refused = (work, kind) => assert.rejects(work, (e) => (assert.equal(e.kind, kind, e.message), true));
const MAIN_AT = "/books/main.beancount", YEAR_AT = "/books/years/2026.beancount";

const checks = {
  "reads the branch, without hidden files, links and documents": async ({ hub, store }) => {
    assert.deepEqual((await store.files()).map(([p]) => p).sort(), ["/books/café/notes.txt", MAIN_AT, YEAR_AT]);
    const { base } = await store.remote();
    assert.deepEqual(Object.keys(base.files).filter((p) => p.includes("papers") || p.includes("tool")).length, 2);
    assert.equal((await store.about()).github.branch, "main");
    assert(!hub.asked.some((a) => a.startsWith("POST") || a.startsWith("PATCH")));
  },
  "commits what was changed, added and removed, and nothing else": async ({ hub, store, get }) => {
    const before = hub.line("ls-tree", "-r", "main");
    await store.write(YEAR_AT, `${YEAR}; more\n`);
    await store.write("/books/café/new.txt", "新\n");
    await store.write("/books/café/notes.txt", null);
    assert.deepEqual(await send(store, "Two\n\nlines", get), { sent: 3 });
    assert.equal(hub.read("years/2026.beancount"), `${YEAR}; more\n`);
    // the folder keeps the spelling it has in the repository
    assert.equal(hub.read("cafe\u0301/new.txt"), "新\n");
    assert(!hub.names().some((n) => n.normalize("NFC") === "café/notes.txt"));
    const rest = (s) => s.split("\n").filter((l) => !/2026\.beancount|caf|notes|new\.txt/.test(l));
    assert.deepEqual(rest(hub.line("ls-tree", "-r", "main")), rest(before));
    assert.equal(hub.line("log", "-1", "--format=%B", "main"), "Two\n\nlines");
    assert.equal(hub.line("rev-list", "--count", "main"), "2");
    const about = await store.about();
    assert.deepEqual([about.changed, about.removed, about.added], [[], [], []]);
    assert.deepEqual(await send(store, "again", get), { sent: 0 });
    assert.deepEqual(await pull(store, get), { taken: 0 });
  },
  "a change taken back isn't one": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "x");
    await store.write(YEAR_AT, YEAR);
    assert.deepEqual(await send(store, "m", get), { sent: 0 });
    assert.equal(hub.line("rev-list", "--count", "main"), "1");
  },
  "takes what is new and keeps what was changed here": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "mine\n");
    hub.push({ "main.beancount": `${MAIN}; theirs\n`, "years/2027.beancount": "; new\n", "cafe\u0301/notes.txt": null });
    await refused(send(store, "m", get), "moved");
    const version = (await store.about()).version;
    assert.deepEqual(await pull(store, get), { taken: 3 });
    assert.equal(await store.text(MAIN_AT), `${MAIN}; theirs\n`);
    assert.equal(await store.text("/books/years/2027.beancount"), "; new\n");
    assert.equal(await store.text("/books/café/notes.txt"), undefined);
    assert.equal(await store.text(YEAR_AT), "mine\n");
    assert.equal((await store.about()).version, version + 1);
    assert.deepEqual(await send(store, "m", get), { sent: 1 });
    assert.equal(hub.read("main.beancount"), `${MAIN}; theirs\n`);
    assert.equal(hub.read("years/2026.beancount"), "mine\n");
  },
  "takes nothing when a file was changed on both sides": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "mine\n");
    await store.write("/books/café/notes.txt", null);
    hub.push({ "main.beancount": "; theirs\n", "years/2026.beancount": "theirs\n", "cafe\u0301/notes.txt": "theirs\n" });
    const { clash } = await pull(store, get);
    assert.deepEqual(clash.sort(), ["/books/café/notes.txt", YEAR_AT].sort());
    assert.equal(await store.text(MAIN_AT), MAIN);
    await refused(send(store, "m", get), "moved");
    const theirs = hub.line("rev-parse", "main");
    assert.deepEqual(await send(store, "mine", { aside: "rava-1", ...get }), { sent: 2 });
    assert.equal(hub.line("rev-parse", "main"), theirs);
    assert.equal(hub.read("years/2026.beancount", "rava-1"), "mine\n");
    // still here until GitHub's are chosen
    assert.equal(await store.text(YEAR_AT), "mine\n");
    assert.deepEqual(await pull(store, { drop: [YEAR_AT], ...get }), { clash: ["/books/café/notes.txt"] });
    assert.deepEqual(await pull(store, { drop: clash, ...get }), { taken: 3 });
    assert.equal(await store.text(YEAR_AT), "theirs\n");
    assert.equal(await store.text("/books/café/notes.txt"), "theirs\n");
    const about = await store.about();
    assert.deepEqual([about.changed, about.removed], [[], []]);
  },
  "the same change on both sides is none": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "same\n");
    hub.push({ "years/2026.beancount": "same\n" });
    assert.deepEqual(await pull(store, get), { taken: 1 });
    assert.deepEqual((await store.about()).changed, []);
  },
  "what is written during a commit is left for the next": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "one\n");
    hub.before = async (method, path) => {
      if (method !== "POST" || path !== "/git/commits") return;
      hub.before = () => {};
      await store.write(YEAR_AT, "two\n");
      await store.write(MAIN_AT, "; also\n");
    };
    assert.deepEqual(await send(store, "m", get), { sent: 1 });
    assert.equal(hub.read("years/2026.beancount"), "one\n");
    assert.deepEqual((await store.about()).changed.sort(), [MAIN_AT, YEAR_AT]);
    assert.deepEqual(await send(store, "m", get), { sent: 2 });
    assert.equal(hub.read("years/2026.beancount"), "two\n");
  },
  "what is written during a pull isn't overwritten": async ({ hub, store, get }) => {
    hub.push({ "years/2026.beancount": "theirs\n" });
    hub.before = async (_, path) => {
      if (!path.startsWith("/git/blobs/")) return;
      hub.before = () => {};
      await store.write(YEAR_AT, "mine\n");
    };
    assert.deepEqual(await pull(store, get), { clash: [YEAR_AT] });
    assert.equal(await store.text(YEAR_AT), "mine\n");
  },
  "a push between the look and the commit is refused": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "mine\n");
    hub.before = (method) => {
      if (method !== "PATCH") return;
      hub.before = () => {};
      hub.push({ "main.beancount": "; theirs\n" });
    };
    await refused(send(store, "m", get), "moved");
    assert.equal(hub.read("main.beancount"), "; theirs\n");
    assert.deepEqual((await store.about()).changed, [YEAR_AT]);
  },
  "a commit whose answer never came isn't made twice": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "mine\n");
    hub.after = (method) => {
      if (method !== "PATCH") return;
      hub.after = () => {};
      throw new TypeError("Load failed");
    };
    await refused(send(store, "m", get), "offline");
    await store.write(MAIN_AT, "; later\n");
    assert.deepEqual(await send(store, "m", get), { sent: 1 });
    assert.equal(hub.line("rev-list", "--count", "main"), "2");
    assert.deepEqual((await store.about()).changed, [MAIN_AT]);
  },
  "and neither when it is pulled first": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "mine\n");
    hub.after = (method) => {
      if (method !== "PATCH") return;
      hub.after = () => {};
      throw new TypeError("Load failed");
    };
    await refused(send(store, "m", get), "offline");
    await store.write(YEAR_AT, "mine, later\n");
    hub.push({ "main.beancount": "; theirs\n" });
    assert.deepEqual(await pull(store, get), { taken: 1 });
    assert.equal(await store.text(MAIN_AT), "; theirs\n");
    assert.equal(await store.text(YEAR_AT), "mine, later\n");
    assert.deepEqual((await store.about()).changed, [YEAR_AT]);
  },
  "an answer from before the commit isn't taken for news": async ({ hub, store, get }) => {
    const old = hub.line("rev-parse", "main");
    await store.write(YEAR_AT, "mine\n");
    await send(store, "m", get);
    const late = () => {
      let once = true;
      hub.before = (_, path, json) => {
        if (!once || !path.startsWith("/git/ref/")) return;
        once = false;
        return json(200, { object: { sha: old } });
      };
    };
    late();
    assert.deepEqual(await pull(store, get), { taken: 0 });
    assert.equal(await store.text(YEAR_AT), "mine\n");
    await store.write(YEAR_AT, "more\n");
    late();
    assert.deepEqual(await send(store, "m", get), { sent: 1 });
    // but one that was put back is
    hub.before = () => {};
    hub.line("update-ref", "refs/heads/main", old);
    assert.deepEqual(await pull(store, get), { taken: 1 });
    assert.equal(await store.text(YEAR_AT), YEAR);
  },
  "says why it was refused, and loses nothing": async ({ hub, store, get }) => {
    await store.write(YEAR_AT, "mine\n");
    const answers = {
      token: [401, { message: "Bad credentials" }], denied: [403, { message: "Resource not accessible by personal access token" }],
      rate: [403, { message: "API rate limit exceeded" }, { "x-ratelimit-remaining": "0" }], offline: [502, {}], missing: [404, { message: "Not Found" }],
    };
    for (const [kind, a] of Object.entries(answers)) {
      hub.before = (_m, _p, json) => json(...a);
      await refused(send(store, "m", get), kind);
      await refused(pull(store, get), kind);
    }
    hub.before = () => { throw new TypeError("Load failed"); };
    await refused(send(store, "m", get), "offline");
    assert.deepEqual((await store.about()).changed, [YEAR_AT]);
    hub.before = () => {};
    // a branch nobody may write to refuses only at the end
    hub.before = (m, _p, json) => (m === "PATCH" ? json(403, { message: "Protected branch" }) : undefined);
    await refused(send(store, "m", get), "denied");
    hub.before = () => {};
    assert.deepEqual(await send(store, "m", get), { sent: 1 });
  },
  "refuses two spellings of a name, an empty repository and one too large": async ({ hub }) => {
    const get = { repo: "someone/books", branch: "main", key: "secret", fetch: hub.serve };
    await refused(first(get, 10), "large");
    hub.push({ "caf\u00e9/notes.txt": "again\n" });
    await refused(first(get, 1e6), "twice");
    const none = new Hub();
    await refused(first({ ...get, fetch: none.serve }, 1e6), "empty");
    none.end();
  },
  "an account renamed takes along a document that isn't here": async ({ hub, store }) => {
    const heard = {};
    const Fetch = (u, i) => (String(u).startsWith("https://api.github.com") ? hub.serve(String(u), i) : Promise.resolve(new Response(readFileSync(join(web, String(u))))));
    const context = vm.createContext({
      importScripts: () => {}, addEventListener: (n, f) => { heard[n] = f; }, console: { error() {} }, WebAssembly, crypto, URL, Response, Request, TextEncoder, TextDecoder,
      Uint8Array, navigator: { language: "en" }, location: { origin: "http://x" }, fetch: Fetch, AdzukiStore: store, AbortSignal,
      caches: { open: async () => ({ match: async () => undefined }) }, Adzuki: globalThis.Adzuki,
      AdzukiHub: { ...globalThis.AdzukiHub, fill: (s, p) => fill(s, p, hub.serve) },
    });
    vm.runInContext(`{${readFileSync(join(web, "sw.js"), "utf8")}}`, context);
    const post = async (path, body) => {
      let r;
      heard.fetch({ request: new Request(`http://x${path}`, { method: "POST", headers: { "X-Rava-Token": "t" }, body: JSON.stringify(body) }), respondWith: (p) => { r = p; } });
      const a = await r;
      return { status: a.status, text: await a.text() };
    };
    const to = PDF.replace("Bank", "Main"), all = async () => new Map(await store.files());
    const what = { do: "rename", account: "Assets:Bank", to: "Assets:Main" };
    // without a network nothing is changed, and it says what is missing
    hub.before = () => { throw new TypeError("Load failed"); };
    const no = await post("/edit/account", what);
    assert.equal(no.status, 400);
    assert(no.text.includes("statement.pdf"), no.text);
    assert.deepEqual((await store.about()).changed, []);
    hub.before = () => {};
    const done = await post("/edit/account", what);
    assert.equal(done.status, 200, done.text);
    const about = await store.about();
    assert.deepEqual([about.added, about.removed], [[`/books/${to}`], [`/books/${PDF}`]]);
    assert.equal(Buffer.from((await all()).get(`/books/${to}`)).toString(), "%PDF-1.4 fictional");
    assert(Buffer.from((await all()).get(YEAR_AT)).toString().includes("Assets:Main"));
    const back = await post("/edit/undo", { version: String(about.version) });
    assert.equal(back.status, 200, back.text);
    const after = await store.about();
    // those written are looked at by their contents when they are committed
    assert.deepEqual([after.removed, after.added], [[], []]);
    assert.equal(Buffer.from((await all()).get(YEAR_AT)).toString(), YEAR);
    assert.equal(Buffer.from((await all()).get(`/books/${PDF}`)).toString(), "%PDF-1.4 fictional");
  },
  "the service worker answers with documents that aren't here, and writes": async ({ hub, store, get }) => {
    const heard = {};
    const Fetch = (u, i) => (String(u).startsWith("https://api.github.com") ? hub.serve(String(u), i) : Promise.resolve(new Response(readFileSync(join(web, String(u))))));
    const context = vm.createContext({
      importScripts: () => {}, addEventListener: (n, f) => { heard[n] = f; }, console: { error() {} }, WebAssembly, crypto, URL, Response, Request, TextEncoder, TextDecoder,
      Uint8Array, navigator: { language: "en" }, location: { origin: "http://x" }, fetch: Fetch, AdzukiStore: store, AbortSignal,
      caches: { open: async () => ({ match: async () => undefined }) }, Adzuki: globalThis.Adzuki,
      AdzukiHub: { ...globalThis.AdzukiHub, fill: (s, p) => fill(s, p, hub.serve) },
    });
    const sw = readFileSync(join(web, "sw.js"), "utf8");
    vm.runInContext(`{${sw}}`, context);
    const ask = async (path, init) => {
      let r;
      heard.fetch({ request: new Request(`http://x${path}`, init), respondWith: (p) => { r = p; } });
      const a = await r;
      return { status: a.status, pending: a.headers.get("X-Rava-Pending"), text: await a.text() };
    };
    const blobs = () => hub.asked.filter((a) => a.startsWith("GET /git/blobs/")).length;
    const n = blobs();
    // the list and the reports need none of it
    for (const p of ["/income-statement/", "/journal/", "/documents/", "/statistics/"]) assert.equal((await ask(p)).status, 200, p);
    assert.equal(blobs(), n);
    const list = (await ask("/documents/")).text;
    assert(list.includes("statement.pdf"));
    assert(!list.includes("secret"));
    const href = /href="(\/document\/[^"]*pdf)"/.exec(list)[1].replaceAll("&amp;", "&");
    // without a network it says so, and it is asked again the next time
    hub.before = () => { throw new TypeError("Load failed"); };
    assert.notEqual((await ask(href)).status, 200);
    hub.before = () => {};
    const paper = await ask(href);
    assert.deepEqual([paper.status, paper.text, blobs()], [200, "%PDF-1.4 fictional", n + 2]);
    assert.equal((await ask(href)).text, paper.text);
    assert.equal(blobs(), n + 2);
    // there is nothing here to make pictures of it with, and what is open goes on
    for (const page of [0, 1]) assert.equal((await ask(`${href}&page=${page}`)).status, 415);
    assert.equal((await ask("/journal/")).status, 200);
    assert.deepEqual((await store.about()).changed, []);
    // written in the editor, and committed
    const page = (await ask("/editor/")).text;
    const [, token] = /data-token="([^"]*)"/.exec(page);
    assert.equal(token, "t");
    // the language chosen there, which changes no file
    const speak = (language) => ask("/edit/language", { method: "POST", headers: { "X-Rava-Token": token }, body: JSON.stringify({ language }) });
    assert.equal((await speak("zh")).status, 200);
    assert((await ask("/options/")).text.includes('<html lang="zh-CN"'));
    assert.equal((await speak("xx")).status, 400);
    await speak("auto");
    const veil = (veil) => ask("/edit/veil", { method: "POST", headers: { "X-Rava-Token": token }, body: JSON.stringify({ veil }) });
    assert.equal((await veil("on")).status, 200);
    assert((await ask("/income-statement/")).text.includes("data-veiled"));
    assert.equal((await veil("off")).status, 200);
    assert(!(await ask("/income-statement/")).text.includes("data-veiled"));
    assert((await ask("/options/")).text.includes('<html lang="en"'));
    assert.deepEqual((await store.about()).changed, []);
    const { was } = JSON.parse((await ask(`/source?file=${encodeURIComponent(MAIN_AT)}`)).text);
    const text = `${MAIN}; from the phone\n`;
    const saved = await ask("/edit/source", { method: "POST", headers: { "X-Rava-Token": token }, body: JSON.stringify({ file: MAIN_AT, was, text }) });
    assert.equal(saved.status, 200, saved.text);
    assert.equal(saved.pending, "1");
    assert.match((await ask("/overview/")).text, /Awaiting commit <b>1<\/b>/);
    assert.deepEqual((await store.about()).changed, [MAIN_AT]);
    assert.deepEqual(await send(store, "m", get), { sent: 1 });
    assert.equal(hub.read("main.beancount"), text);
    hub.push({ "main.beancount": `${text}2026-03-01 open Assets:Purse\n` });
    await pull(store, get);
    assert((await ask("/statistics/")).text.includes("Purse"));
    // settings aren't the ledger's: its version stays, and they are kept and committed all the same
    const SET = "/books/ledger-x.json";
    const settle = async (value) => {
      const r = await ask("/edit/settings", { method: "POST", headers: { "X-Rava-Token": token }, body: JSON.stringify({ changes: [{ do: "currency", value }] }) });
      assert.equal(r.status, 200, r.text);
    };
    const { version } = await store.about();
    await settle("EUR");
    assert.deepEqual((await store.about()).changed, [SET]);
    assert.equal((await store.about()).version, version);
    // the worker was ended and began again
    vm.runInContext(`{${sw}}`, context);
    assert((await ask("/options/")).text.includes('data-set="currency" value="EUR"'));
    // set again while it is on its way
    hub.before = async (method) => {
      if (method !== "PATCH") return;
      hub.before = () => {};
      await settle("USD");
    };
    assert.deepEqual(await send(store, "settings", get), { sent: 1 });
    assert.equal(JSON.parse(hub.read("ledger-x.json")).default_currency, "EUR");
    assert.deepEqual((await store.about()).changed, [SET]);
    assert.deepEqual(await send(store, "settings", get), { sent: 1 });
    assert.equal(JSON.parse(hub.read("ledger-x.json")).default_currency, "USD");
    assert((await ask("/options/")).text.includes('data-set="currency" value="USD"'));
  },
};

assert.equal(await named(enc("a")), execFileSync("git", ["hash-object", "--stdin"], { input: "a" }).toString().trim());
let failed = 0;
for (const [name, check] of Object.entries(checks)) {
  const at = await begin();
  try {
    await check(at);
    console.log(`ok      ${name}`);
  } catch (e) {
    failed++;
    console.log(`FAILED  ${name}\n${e.stack.split("\n").slice(0, 14).join("\n")}`);
  } finally {
    at.hub.end();
  }
}
process.exit(failed ? 1 : 0);
