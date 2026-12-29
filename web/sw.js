// Answers for the server there isn't: the pages come from adzuki.wasm, over the files this browser keeps. What is loaded
// is named here and comes from the address this came from, but for one thing: a file of a ledger from GitHub that isn't
// here yet comes from there when it is asked for. Nothing is sent from here.
"use strict";

importScripts("/open/engine.js", "/open/store.js", "/open/github.js");

const BUILD = "adzuki-dev";
const KEPT = ["/open/", "/open/open.js", "/open/open.css", "/open/rava.css", "/open/inter.woff2", "/open/han.ttf", "/open/engine.js", "/open/store.js",
  "/open/github.js", "/open/adzuki.wasm", "/open/example.beancount", "/open/app.webmanifest", "/open/icon-180.png",
  "/open/icon-512.png"];

addEventListener("install", (e) => {
  const fresh = KEPT.map((u) => new Request(u, { cache: "reload" }));
  e.waitUntil(caches.open(BUILD).then((c) => c.addAll(fresh)).then(() => skipWaiting()));
});
addEventListener("message", (e) => {
  if (e.data === "claim") e.waitUntil(clients.claim());
});
addEventListener("activate", (e) => {
  const old = (names) => Promise.all(names.filter((n) => n.startsWith("adzuki-") && n !== BUILD).map((n) => caches.delete(n)));
  e.waitUntil(caches.keys().then(old).then(() => clients.claim()));
});

let module, running;

const own = async (path) => (await (await caches.open(BUILD)).match(path)) ?? fetch(path);
const start = (engine, about, version) => engine.ask({
  do: "open", ledger: about.main, token: about.token, version, kept: count(about), github: Boolean(about.github), language: navigator.language, today: today(),
});
const count = (about) => about.changed.length + about.removed.length;

function today() {
  const d = new Date();
  const two = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

// the ledger that is kept, running; the browser ends this worker whenever it likes, and it begins again from the store
async function current(lost) {
  const about = await AdzukiStore.about();
  if (!about) return undefined;
  if (running?.about.id === about.id && running.about.version === about.version) {
    running.about = about;
    return running;
  }
  running = undefined;
  module ??= await WebAssembly.compile(await (await own("/open/adzuki.wasm")).arrayBuffer());
  const here = await AdzukiStore.files();
  const { base } = await AdzukiStore.remote();
  const files = new Adzuki.Files(here, AdzukiHub.absent(about, base, new Set(here.map(([p]) => p))), lost);
  const engine = await Adzuki.Engine.start(module, files);
  // reading it counts as one
  start(engine, about, about.version - 1);
  running = { about, files, engine };
  return running;
}

// what a request changed, on disk before it is answered
async function keep(r, version) {
  const { files } = r;
  const known = new Set((await AdzukiStore.files()).map(([p]) => p));
  const { base } = await AdzukiStore.remote();
  for (const [p] of AdzukiHub.absent(r.about, base, known)) known.add(p);
  const put = [...files.written];
  const removed = [...files.removed].filter((p) => known.has(p));
  const changed = new Set(r.about.changed);
  const gone = new Set(r.about.removed);
  for (const p of put) { changed.add(p); gone.delete(p); }
  for (const p of removed) { if (!changed.delete(p) || !r.about.added.includes(p)) gone.add(p); }
  const added = [...r.about.added, ...put.filter((p) => !known.has(p) && !r.about.removed.includes(p))];
  const about = { ...r.about, version, changed: [...changed], removed: [...gone], added: added.filter((p) => !removed.includes(p)) };
  await AdzukiStore.save(about, put.map((p) => [p, files.bytes(p).slice()]), removed);
  files.settle();
  r.about = about;
  // read anew, so that an entry's number is the same however often this worker is ended
  start(r.engine, about, version - 1);
}

const plain = (status, text) => new Response(text, { status, headers: { "Content-Type": "text/plain; charset=utf-8" } });

async function answer(request, url) {
  const body = request.method === "POST" ? new Uint8Array(await request.arrayBuffer()) : undefined;
  const lost = new Set();
  for (;;) {
    const done = await AdzukiStore.alone(() => once(request, url, body, lost));
    if (done instanceof Response) return done;
    // files that aren't here: with them it is asked again, from the beginning, and without those that can't be had
    try {
      await AdzukiHub.fill(AdzukiStore, done);
    } catch (e) {
      console.error(e);
      done.forEach((p) => lost.add(p));
    }
  }
}

// the answer, or the paths of files it needs
async function once(request, url, body, lost) {
  try {
    const r = await current(lost);
    if (!r) return request.mode === "navigate" ? own("/open/") : plain(404, "No ledger is open");
    const target = url.pathname + url.search;
    const { language: chosen, veil } = await AdzukiStore.choices();
    const said = r.files.wanted.size ? undefined : r.engine.ask({
      do: body ? "post" : "get", target, token: request.headers.get("X-Rava-Token") ?? "",
      language: navigator.language, chosen, veil, today: today(), kept: count(r.about),
    }, body);
    if (r.files.wanted.size) {
      running = undefined;
      return [...r.files.wanted];
    }
    const what = /\/edit\/(language|veil)$/.exec(url.pathname)?.[1];
    if (body && said.status === 200 && what) await AdzukiStore.choose(what, JSON.parse(new TextDecoder().decode(body))[what]);
    if (r.files.written.size || r.files.removed.size) await keep(r, said.version);
    // what was read without a file isn't read the same with it
    if (lost.size) running = undefined;
    const response = new Response(said.body, { status: said.status, headers: said.headers });
    if (body) response.headers.set("X-Rava-Pending", String(count(r.about)));
    return response;
  } catch (e) {
    // what is in memory may be half done: the next request begins from the store
    running = undefined;
    console.error(e);
    return plain(e?.name === "QuotaExceededError" ? 507 : 500, `Not done: ${e?.message ?? e}`);
  }
}

addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (url.origin !== location.origin || url.pathname === "/sw.js") return;
  if (KEPT.includes(url.pathname)) e.respondWith(own(url.pathname));
  else if (["GET", "HEAD", "POST"].includes(e.request.method)) e.respondWith(answer(e.request, url));
});
