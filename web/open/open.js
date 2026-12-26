// Opens a ledger from this device into the browser, and gives back what was changed.
"use strict";

// the language chosen on Rava's options page, or else the browser's
const zh = /^zh/i.test(localStorage.getItem("rava-language") ?? navigator.language);
const W = zh ? {
  title: "打开账本", what: "账本只在这个浏览器里打开，不会上传。原来的文件不会改动：在这里改的内容要下载，再放回原来的文件夹。",
  folder: "选文件夹", files: "选文件", example: "试用示例账本", main: "哪个是主文件？", none: "没有找到 .beancount 或 .bean 文件。",
  large: "这个文件夹超过 200 MB，浏览器放不下。选小一点的文件夹，或只选账本文件。",
  go: "看账", kept: "在这个浏览器里", changed: (n) => `${n} 个文件改过，还没下载。浏览器清理数据时会丢掉它们，Safari 一周没打开也可能清理。`,
  same: "没有还没下载的改动。", gone: "已删除", download: "下载改过的文件", again: "再下载一次", saved: "已经存好了", ask: "文件存好后点“已经存好了”，这里才不再提醒。", close: "从浏览器移除", another: "换一个账本",
  sure: "还有没下载的改动，移除后找不回来。确定吗？", opening: "正在打开…", failed: "没有打开：",
  old: "这个浏览器不支持，请换新版的 Safari、Chrome、Edge 或 Firefox（不要用无痕窗口）。",
} : {
  title: "Open a ledger", what: "The ledger is opened in this browser only and sent nowhere. Your own files aren't touched: download what you change here and put it back in their folder.",
  folder: "Choose a folder", files: "Choose files", example: "Try an example", main: "Which is the main file?", none: "No .beancount or .bean file was found.",
  large: "This folder has more than 200 MB, too much for a browser. Choose a smaller one, or the ledger's files alone.",
  go: "Show it", kept: "Kept in this browser", changed: (n) => `${n === 1 ? "1 file is" : `${n} files are`} changed and not downloaded. A browser that clears its data loses them; Safari may do so after a week without a visit.`,
  same: "Nothing is left to download.", gone: "deleted", download: "Download changed files", again: "Download again", saved: "I have saved it", ask: "Once the file is saved, say so here: until then the changes count as not downloaded.", close: "Remove from this browser", another: "Another ledger",
  sure: "There are changes you haven't downloaded, and they can't be brought back. Remove them?", opening: "Opening…", failed: "Not opened:",
  old: "This browser can't do it. Use a current Safari, Chrome, Edge or Firefox, not in a private window.",
};
const MOST = 200 << 20;

const main = document.querySelector("main");
document.documentElement.lang = zh ? "zh-CN" : "en";
document.title = `${W.title} · Rava`;

function make(tag, props, ...kids) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
}
const button = (text, work, cls = "") => make("button", { type: "button", className: cls, onclick: work }, text);

function picker(text, cls, folder) {
  const input = make("input", { type: "file", multiple: true });
  if (folder) input.webkitdirectory = true;
  input.onchange = () => input.files.length && attempt(() => chosen([...input.files]));
  return make("label", { className: cls }, text, input);
}

function say(...kids) {
  document.querySelector("[role=status]").replaceChildren(...kids);
}

async function attempt(work) {
  say(W.opening);
  try {
    await work();
  } catch (e) {
    say(`${W.failed} ${e.message ?? e}`);
  }
}

async function chosen(list) {
  // nothing hidden: .git and the like
  const seen = list.map((f) => [`/${f.webkitRelativePath || `ledger/${f.name}`}`.normalize("NFC"), f])
    .filter(([p]) => !p.includes("/."));
  if (seen.reduce((a, [, f]) => a + f.size, 0) > MOST) return say(W.large);
  const files = await Promise.all(seen.map(async ([p, f]) => [p, new Uint8Array(await f.arrayBuffer())]));
  const ledgers = files.filter(([p]) => /\.(beancount|bean|adzuki)$/i.test(p));
  if (!ledgers.length) return say(W.none);
  const mains = outer(ledgers);
  if (mains.length === 1) return open(mains[0], files);
  const row = mains.map((p) => button(p.slice(1), () => attempt(() => open(p, files))));
  say(W.main, make("div", { className: "do" }, ...row));
}

// the files no other one includes, those nearest the top first
function outer(ledgers) {
  const included = new Set();
  for (const [path, bytes] of ledgers) {
    const folder = path.slice(0, path.lastIndexOf("/"));
    for (const [, to] of new TextDecoder().decode(bytes).matchAll(/^include\s+"([^"]+)"/gm)) {
      const parts = [];
      for (const p of `${folder}/${to}`.split("/")) {
        if (p === "..") parts.pop();
        else if (p && p !== ".") parts.push(p);
      }
      const name = (p) => p.replace(/[.+^${}()|\\]/g, "\\$&").replace(/\*/g, "[^/]*").replace(/\?/g, "[^/]");
      const glob = parts.map((p) => (p === "**" ? "(?:.*/)?" : `${name(p)}/`)).join("").replace(/\/$/, "");
      let like;
      try { like = new RegExp(`^/${glob}$`); } catch { continue; }
      for (const [p] of ledgers) if (p !== path && like.test(p)) included.add(p);
    }
  }
  const all = ledgers.map(([p]) => p);
  const left = all.filter((p) => !included.has(p));
  const depth = (p) => p.split("/").length;
  return (left.length ? left : all).sort((a, b) => depth(a) - depth(b) || (a < b ? -1 : 1));
}

async function open(path, files) {
  const token = [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
  // no version of an earlier ledger comes again: a page of it that is still open notices
  const version = Math.floor(Date.now() / 1000);
  const about = { id: crypto.randomUUID(), main: path, token, version, changed: [], removed: [], added: [] };
  if (!await leave()) return show();
  await AdzukiStore.alone(() => AdzukiStore.replace(about, files));
  navigator.storage?.persist?.();
  location.assign("/");
}

// whether what is here may go
async function leave() {
  const about = await AdzukiStore.about();
  return !about || !(about.changed.length + about.removed.length) || confirm(W.sure);
}

async function example() {
  const bytes = new Uint8Array(await (await fetch("/open/example.beancount")).arrayBuffer());
  await open("/example/example.beancount", [["/example/example.beancount", bytes]]);
}

const day = () => {
  const d = new Date();
  return [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
};

async function download() {
  await AdzukiStore.alone(async () => {
    const about = await AdzukiStore.about();
    const files = (await AdzukiStore.files()).filter(([p]) => about.changed.includes(p));
    // a folder that was chosen has its name in every path; what was deleted is said in a file of its own
    const all = files.map(([p, b]) => [p.slice(1), b]);
    if (about.removed.length) all.push(["deleted.txt", new TextEncoder().encode(`${about.removed.map((p) => p.slice(1)).join("\n")}\n`)]);
    const one = all.length === 1 && !about.removed.length;
    const blob = one ? new Blob([all[0][1]], { type: "application/octet-stream" }) : zip(all);
    const a = make("a", { href: URL.createObjectURL(blob), download: one ? all[0][0].split("/").pop() : `ledger-${day()}.zip` });
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 60000);
    // whether it was saved no page can know
    await AdzukiStore.save({ ...about, given: about.version }, [], []);
  });
  show();
}

// the user has the files: nothing is left of the changes that were in them
async function saved() {
  await AdzukiStore.alone(async () => {
    const about = await AdzukiStore.about();
    if (about?.given === about?.version) await AdzukiStore.save({ ...about, given: undefined, changed: [], removed: [], added: [] }, [], []);
  });
  show();
}

const CRC = Uint32Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c;
});

// a zip file with nothing compressed
function zip(files) {
  const parts = [], ends = [];
  let at = 0;
  const now = new Date();
  const time = (now.getHours() << 11) | (now.getMinutes() << 5) | (now.getSeconds() >> 1);
  const date = ((now.getFullYear() - 1980) << 9) | ((now.getMonth() + 1) << 5) | now.getDate();
  for (const [path, bytes] of files) {
    const name = new TextEncoder().encode(path);
    let crc = 0xffffffff;
    for (const b of bytes) crc = CRC[(crc ^ b) & 255] ^ (crc >>> 8);
    crc = (crc ^ 0xffffffff) >>> 0;
    const head = (sign, more) => {
      const v = new DataView(new ArrayBuffer(sign === 0x04034b50 ? 30 : 46));
      let i = 0;
      const u16 = (n) => { v.setUint16(i, n, true); i += 2; };
      const u32 = (n) => { v.setUint32(i, n, true); i += 4; };
      u32(sign);
      if (more) u16(20);
      // names in UTF-8
      [20, 0x800, 0, time, date].forEach(u16);
      [crc, bytes.length, bytes.length].forEach(u32);
      [name.length, 0].forEach(u16);
      if (more) { [0, 0, 0].forEach(u16); u32(0); u32(at); }
      return v.buffer;
    };
    ends.push(head(0x02014b50, true), name);
    const first = head(0x04034b50, false);
    parts.push(first, name, bytes);
    at += first.byteLength + name.length + bytes.length;
  }
  const size = ends.reduce((a, p) => a + p.byteLength, 0);
  const v = new DataView(new ArrayBuffer(22));
  v.setUint32(0, 0x06054b50, true);
  v.setUint16(8, files.length, true);
  v.setUint16(10, files.length, true);
  v.setUint32(12, size, true);
  v.setUint32(16, at, true);
  return new Blob([...parts, ...ends, v.buffer], { type: "application/zip" });
}

async function close() {
  if (!await leave()) return;
  await AdzukiStore.alone(() => AdzukiStore.replace(undefined, []));
  show();
}

async function show() {
  const about = await AdzukiStore.about();
  const status = make("p", { role: "status" });
  const pick = (first) => make("div", { className: "do" },
    picker(W.folder, first, true), picker(W.files, "", false), button(W.example, () => attempt(example)));
  if (!about) return main.replaceChildren(make("h1", {}, W.title), make("p", {}, W.what), pick("main"), status);
  const n = about.changed.length + about.removed.length;
  // changed again since, it has to be downloaded again
  const given = about.given === about.version;
  const list = [...about.changed.map((p) => p.slice(1)), ...about.removed.map((p) => `${p.slice(1)} (${W.gone})`)];
  main.replaceChildren(
    make("h1", {}, W.kept), make("p", {}, about.main.slice(1)),
    make("p", {}, !n ? W.same : given ? W.ask : W.changed(n)),
    ...(n ? [make("ul", { className: "changed-files" }, ...list.map((p) => make("li", {}, p)))] : []),
    make("div", { className: "do" },
      ...(n && given ? [button(W.saved, saved, "main"), button(W.again, download)] : n ? [button(W.download, download, "main")] : []),
      make("a", { href: "/", className: n ? "" : "main" }, W.go), button(W.close, close)),
    make("section", {}, make("h2", {}, W.another), make("p", {}, W.what), pick(""), status),
  );
}

async function begin() {
  try {
    await navigator.serviceWorker.register("/sw.js");
    await navigator.serviceWorker.ready;
    if (!navigator.serviceWorker.controller) {
      await new Promise((done) => navigator.serviceWorker.addEventListener("controllerchange", done, { once: true }));
    }
    await show();
  } catch (e) {
    console.error(e);
    main.replaceChildren(make("h1", {}, W.title), make("p", { role: "alert" }, W.old));
  }
}
begin();
