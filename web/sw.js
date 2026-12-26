// Answers for the server there isn't: the pages come from adzuki.wasm, over the files this browser keeps. Nothing is
// sent anywhere; the only things loaded are the ones named here, from the address this came from.
"use strict";

importScripts("/open/engine.js", "/open/store.js");

const BUILD = "adzuki-dev";
const KEPT = ["/open/", "/open/open.js", "/open/open.css", "/open/rava.css", "/open/engine.js", "/open/store.js",
  "/open/adzuki.wasm", "/open/example.beancount"];

addEventListener("install", (e) => {
  const fresh = KEPT.map((u) => new Request(u, { cache: "reload" }));
  e.waitUntil(caches.open(BUILD).then((c) => c.addAll(fresh)).then(() => skipWaiting()));
});
addEventListener("activate", (e) => {
  const old = (names) => Promise.all(names.filter((n) => n.startsWith("adzuki-") && n !== BUILD).map((n) => caches.delete(n)));
  e.waitUntil(caches.keys().then(old).then(() => clients.claim()));
});

let module, running;

const own = async (path) => (await (await caches.open(BUILD)).match(path)) ?? fetch(path);
const start = (engine, about, version) => engine.ask({
  do: "open", ledger: about.main, token: about.token, version, kept: count(about), language: navigator.language, today: today(),
});
const count = (about) => about.changed.length + about.removed.length;

function today() {
  const d = new Date();
  const two = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

// the ledger that is kept, running; the browser ends this worker whenever it likes, and it begins again from the store
async function current() {
  const about = await AdzukiStore.about();
  if (!about) return undefined;
  if (running?.about.id === about.id && running.about.version === about.version) {
    running.about = about;
    return running;
  }
  running = undefined;
  module ??= await WebAssembly.compile(await (await own("/open/adzuki.wasm")).arrayBuffer());
  const files = new Adzuki.Files(await AdzukiStore.files());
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
  return AdzukiStore.alone(async () => {
    try {
      const r = await current();
      if (!r) return request.mode === "navigate" ? Response.redirect("/open/", 302) : plain(404, "No ledger is open");
      const target = url.pathname + url.search;
      const said = r.engine.ask({
        do: body ? "post" : "get", target, token: request.headers.get("X-Rava-Token") ?? "",
        language: navigator.language, chosen: await AdzukiStore.language(), today: today(), kept: count(r.about),
      }, body);
      if (body && said.status === 200 && url.pathname.endsWith("/edit/language")) {
        await AdzukiStore.choose(JSON.parse(new TextDecoder().decode(body)).language);
      }
      if (r.files.written.size || r.files.removed.size) await keep(r, said.version);
      return new Response(said.body, { status: said.status, headers: said.headers });
    } catch (e) {
      // what is in memory may be half done: the next request begins from the store
      running = undefined;
      console.error(e);
      return plain(e?.name === "QuotaExceededError" ? 507 : 500, `Not done: ${e?.message ?? e}`);
    }
  });
}

addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (url.origin !== location.origin || url.pathname === "/sw.js") return;
  if (KEPT.includes(url.pathname)) e.respondWith(own(url.pathname));
  else if (["GET", "HEAD", "POST"].includes(e.request.method)) e.respondWith(answer(e.request, url));
});
