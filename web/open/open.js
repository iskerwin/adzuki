// Opens a ledger into the browser, from this device or from a GitHub repository, and gives back what was changed or
// commits it there.
"use strict";

// the language chosen on Rava's options page, or else the browser's
// storage turned off doesn't stop the page: its choices just aren't remembered
const remembered = (key) => { try { return localStorage.getItem(key); } catch { return null; } };
const zh = /^zh/i.test(remembered("rava-language") ?? navigator.language);
const W = zh ? {
  title: "打开账本", what: "账本只在这个浏览器里打开。从本机选的不会上传，原来的文件也不会改动：在这里改的内容要下载，再放回原来的文件夹。",
  folder: "选文件夹", files: "选文件", example: "试用示例账本", main: "哪个是主文件？", none: "没有找到 .beancount 或 .bean 文件。",
  large: "这个文件夹超过 200 MB，浏览器放不下。选小一点的文件夹，或只选账本文件。",
  go: "看账", kept: "在这个浏览器里", changed: (n) => `${n} 个文件改过，还没下载。浏览器清理数据时会丢掉它们，Safari 一周没打开也可能清理。`,
  same: "没有待下载的改动。", gone: "已删除", download: "下载改过的文件", again: "再下载一次", saved: "已经存好了", ask: "文件存好后点“已经存好了”，这里才不再提醒。", close: "从浏览器移除", another: "换一个账本",
  sure: "还有没下载的改动，移除后找不回来。确定吗？", opening: "正在打开…", failed: "没有打开：",
  github: "连接 GitHub 仓库", repo: "仓库（用户名/仓库名）", branch: "分支（留空用默认分支）", key: "访问令牌",
  keyHow: "在 GitHub 新建细粒度令牌：只选这一个仓库，Contents 设为 Read and write。它只存在这个浏览器里。",
  keyLink: "新建令牌", connect: "连接", badRepo: "仓库要写成“用户名/仓库名”。", loading: (n, all) => `正在下载 ${n} / ${all}`,
  message: "提交说明", commit: "提交到 GitHub", pull: "拉取", left: (n) => `${n} 个文件改过，还没提交。`, clean: "没有要提交的改动。",
  sent: "已提交到 GitHub。", taken: "已拉取最新账本。", upToDate: "已经是最新的。", behind: "GitHub 上有新提交，先拉取再提交。", busy: "正在和 GitHub 通信…",
  clash: "这些文件在这里和 GitHub 上都改过，没有拉取：", aside: "把这里的改动存到新分支", theirs: "改用 GitHub 上的版本",
  asideDone: (b) => `已存到分支 ${b}，可以在电脑上合并。现在可以改用 GitHub 上的版本。`,
  theirsSure: "这些文件在这里的改动会丢掉，找不回来。确定吗？", disconnect: "断开并移除", newKey: "换令牌", disconnectSure: "还有没提交的改动，断开后找不回来。确定吗？",
  refused: {
    offline: "连不上 GitHub，没有完成。改动还在这里。", token: "令牌无效或过期了。", denied: "令牌没有这个仓库的写入权限，或分支受保护。",
    missing: "找不到这个仓库或分支，或令牌没有它的权限。", empty: "这个仓库还是空的。", rate: "GitHub 暂时限制了请求次数，过一会儿再试。",
    moved: "GitHub 上有新提交，先拉取再提交。", large: "这个仓库太大，浏览器放不下。", twice: "仓库里有两个文件名只差字符写法，这里放不下：",
  },
  old: "这个浏览器不支持，请换新版的 Safari、Chrome、Edge 或 Firefox（不要用无痕窗口）。",
} : {
  title: "Open a ledger", what: "The ledger is opened in this browser only. One from this device is sent nowhere, and your own files aren't touched: download what you change here and put it back in their folder.",
  folder: "Choose a folder", files: "Choose files", example: "Try an example", main: "Which is the main file?", none: "No .beancount or .bean file was found.",
  large: "This folder has more than 200 MB, too much for a browser. Choose a smaller one, or the ledger's files alone.",
  go: "Show it", kept: "Kept in this browser", changed: (n) => `${n === 1 ? "1 file is" : `${n} files are`} changed and not downloaded. A browser that clears its data loses them; Safari may do so after a week without a visit.`,
  same: "Nothing is left to download.", gone: "deleted", download: "Download changed files", again: "Download again", saved: "I have saved it", ask: "Once the file is saved, say so here: until then the changes count as not downloaded.", close: "Remove from this browser", another: "Another ledger",
  sure: "There are changes you haven't downloaded, and they can't be brought back. Remove them?", opening: "Opening…", failed: "Not opened:",
  github: "Connect a GitHub repository", repo: "Repository (owner/name)", branch: "Branch (the default one if empty)", key: "Access token",
  keyHow: "Make a fine-grained token on GitHub for this one repository, with Contents set to Read and write. It is kept in this browser only.",
  keyLink: "Make a token", connect: "Connect", badRepo: "Write the repository as owner/name.", loading: (n, all) => `Downloading ${n} of ${all}`,
  message: "Commit message", commit: "Commit to GitHub", pull: "Pull", left: (n) => `${n === 1 ? "1 file is" : `${n} files are`} changed and not committed.`, clean: "Nothing is left to commit.",
  sent: "Committed to GitHub.", taken: "The latest ledger is here.", upToDate: "It is up to date.", behind: "GitHub has new commits. Pull first, then commit.", busy: "Talking to GitHub…",
  clash: "These files were changed both here and on GitHub, so nothing was pulled:", aside: "Put the changes here on a new branch", theirs: "Use GitHub's version",
  asideDone: (b) => `They are on the branch ${b}, to be merged on a computer. GitHub's version can be used here now.`,
  theirsSure: "What was changed here in these files will be gone for good. Go on?", disconnect: "Disconnect and remove", newKey: "Change the token", disconnectSure: "There are changes that aren't committed, and they can't be brought back. Disconnect?",
  refused: {
    offline: "GitHub can't be reached, so it wasn't done. The changes are still here.", token: "The token is wrong or has expired.", denied: "The token may not write to this repository, or the branch is protected.",
    missing: "There is no such repository or branch, or the token has no access to it.", empty: "This repository is still empty.", rate: "GitHub takes no more requests for a while. Try again later.",
    moved: "GitHub has new commits. Pull first, then commit.", large: "This repository is too large for a browser.", twice: "Two files in the repository differ only in how their names are spelled, which can't be kept here:",
  },
  old: "This browser can't do it. Use a current Safari, Chrome, Edge or Firefox, not in a private window.",
};
const MOST = 200 << 20;

const main = document.querySelector("main");
document.documentElement.lang = zh ? "zh-CN" : "en";
document.documentElement.dataset.theme = remembered("rava-theme") || "";
main.querySelector(".loading").textContent = zh ? "正在准备账本…" : "Preparing ledger…";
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

const failure = (e) => W.refused[e?.kind] ? `${W.refused[e.kind]}${e.kind === "twice" ? ` ${e.message}` : ""}` : `${W.failed} ${e?.message ?? e}`;

// One way in at a time: while a folder, the example or a repository is being opened, the others wait, so one
// doesn't land over another.
let attempting = false;
async function attempt(work, first = W.opening) {
  if (attempting) return;
  attempting = true;
  const off = [...document.querySelectorAll("button:not([disabled]), input:not([disabled])")];
  off.forEach((b) => { b.disabled = true; });
  say(first);
  try {
    await work();
  } catch (e) {
    say(failure(e));
  } finally {
    attempting = false;
    off.forEach((b) => { b.disabled = false; });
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
  return begun(ledgers, files);
}

function begun(ledgers, files, github, remote) {
  const mains = outer(ledgers);
  if (mains.length === 1) return open(mains[0], files, github, remote);
  const row = mains.map((p) => button(p.slice(1), () => attempt(() => open(p, files, github, remote))));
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

// a draft, and where the categories are, belong to the ledger that was here
const forget = () => {
  try { for (const k of Object.keys(localStorage)) if (/^rava-(draft|cells)/.test(k)) localStorage.removeItem(k); } catch { /* nothing kept */ }
};

async function open(path, files, github, remote) {
  const token = [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
  // no version of an earlier ledger comes again: a page of it that is still open notices
  const version = Math.floor(Date.now() / 1000);
  const about = { id: crypto.randomUUID(), main: path, token, version, changed: [], removed: [], added: [], github };
  if (!await leave()) return show();
  await AdzukiStore.alone(() => AdzukiStore.replace(about, files, remote));
  // only once the new ledger is in: a store that is full keeps the draft
  forget();
  navigator.storage?.persist?.();
  location.replace(destination());
}

// whether what is here may go
async function leave() {
  const about = await AdzukiStore.about();
  return !about || !(about.changed.length + about.removed.length) || confirm(about.github ? W.disconnectSure : W.sure);
}

async function example() {
  const bytes = new Uint8Array(await (await fetch("/open/example.beancount")).arrayBuffer());
  await open("/example/example.beancount", [["/example/example.beancount", bytes]]);
}

const day = () => {
  const d = new Date();
  return [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
};

async function download(refresh = true) {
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
    if (!about.github) await AdzukiStore.save({ ...about, given: about.version }, [], []);
  });
  if (refresh) show();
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
  forget();
  await AdzukiStore.alone(() => AdzukiStore.replace(undefined, []));
  show();
}

const field = (text, props) => {
  const input = make("input", { autocomplete: "off", spellcheck: false, autocapitalize: "off", ...props });
  return make("label", {}, text, input);
};

const keyHelp = () => make("p", {}, `${W.keyHow} `,
  make("a", { href: "https://github.com/settings/personal-access-tokens/new", target: "_blank", rel: "noopener noreferrer" }, W.keyLink));

function connecting() {
  const form = make("form", { className: "connect" },
    field(W.repo, { name: "repo", required: true, placeholder: "name/ledger" }), field(W.branch, { name: "branch" }),
    field(W.key, { name: "key", type: "password" }), keyHelp(),
    make("div", { className: "do" }, make("button", { className: "main" }, W.connect)));
  form.onsubmit = (e) => {
    e.preventDefault();
    const [repo, branch, key] = ["repo", "branch", "key"].map((n) => form.elements[n].value.trim());
    const name = repo.replace(/^https:\/\/github\.com\//, "").replace(/(\.git)?\/?$/, "");
    if (!/^[\w.-]+\/[\w.-]+$/.test(name)) return say(W.badRepo);
    working(form, () => attempt(async () => {
      const { github, base, files } = await AdzukiHub.first({ repo: name, branch, key }, MOST, (n, all) => say(W.loading(n, all)));
      const ledgers = files.filter(([p]) => /\.(beancount|bean|adzuki)$/i.test(p));
      if (!ledgers.length) return say(W.none);
      await begun(ledgers, files, github, { base, key });
    }, W.busy));
  };
  return make("details", {}, make("summary", {}, W.github), form);
}

// nothing is pressed twice
async function working(where, work) {
  const all = [...where.querySelectorAll("button")];
  all.forEach((b) => { b.disabled = true; });
  try { await work(); } finally { all.forEach((b) => { b.disabled = false; }); }
}

// a ledger from GitHub: what is to be committed, and what there is to take
async function connected(about, said) {
  const { repo, branch } = about.github;
  const n = about.changed.length + about.removed.length;
  const status = make("p", { role: "status" }, said ?? "");
  const act = (work) => working(main, () => attempt(work, W.busy));
  const take = async (drop) => {
    const r = await AdzukiHub.pull(AdzukiStore, { drop });
    if (r.clash) return say(...clash(r.clash, act, take));
    await show(r.taken ? W.taken : W.upToDate);
  };
  const form = make("form", {}, field(W.message, { name: "message", placeholder: "Update ledger" }),
    make("div", { className: "do" }, make("button", { className: "main" }, W.commit)));
  form.onsubmit = (e) => {
    e.preventDefault();
    act(async () => {
      await AdzukiHub.send(AdzukiStore, form.elements.message.value.trim() || "Update ledger");
      await show(W.sent);
    });
  };
  const renew = make("form", {}, field(W.key, { name: "key", type: "password", required: true }), keyHelp(),
    make("div", { className: "do" }, make("button", {}, W.newKey)));
  renew.onsubmit = (e) => {
    e.preventDefault();
    act(async () => {
      await AdzukiStore.alone(async () => AdzukiStore.save(await AdzukiStore.about(), [], [], { key: renew.elements.key.value.trim() }));
      await take();
    });
  };
  main.replaceChildren(
    make("h1", {}, repo), make("p", {}, `${branch} · ${about.main.split("/").slice(2).join("/")}`),
    make("p", {}, n ? W.left(n) : W.clean),
    ...(n ? [changes(about), form] : []),
    make("div", { className: "do" }, make("a", { href: "/", className: n ? "" : "main" }, W.go), button(W.pull, () => act(take))),
    status,
    make("details", {}, make("summary", {}, W.newKey), renew),
    make("div", { className: "do" }, ...(n ? [button(W.download, download)] : []), button(W.disconnect, close)),
  );
  return { act, take };
}

function clash(paths, act, take) {
  const name = `rava-${day()}-${crypto.randomUUID().slice(0, 4)}`;
  let safe = false;
  return [W.clash, make("ul", { className: "changed-files" }, ...paths.map((p) => make("li", {}, p.split("/").slice(2).join("/")))),
    make("span", { className: "do" },
      button(W.download, () => download(false)),
      button(W.aside, (e) => {
        const [pressed, all] = [e.currentTarget, e.currentTarget.closest("[role=status]")];
        working(main, async () => {
          try {
            await AdzukiHub.send(AdzukiStore, "Changes made in Rava", { aside: name });
            safe = true;
            pressed.remove();
            all.prepend(`${W.asideDone(name)} `);
          } catch (error) { all.prepend(`${failure(error)} `); }
        });
      }),
      button(W.theirs, () => (safe || confirm(W.theirsSure)) && act(() => take(paths))))];
}

function changes(about) {
  const name = (p) => (about.github ? p.split("/").slice(2).join("/") : p.slice(1));
  const all = [...about.changed.map(name), ...about.removed.map((p) => `${name(p)} (${W.gone})`)];
  return make("ul", { className: "changed-files" }, ...all.map((p) => make("li", {}, p)));
}

async function show(said) {
  const about = await AdzukiStore.about();
  if (about?.github) return connected(about, said);
  const status = make("p", { role: "status" });
  const pick = (first) => make("div", { className: "do" },
    picker(W.folder, first, true), picker(W.files, "", false), button(W.example, () => attempt(example)));
  if (!about) return main.replaceChildren(make("h1", {}, W.title), make("p", {}, W.what), pick("main"), connecting(), status);
  const n = about.changed.length + about.removed.length;
  // changed again since, it has to be downloaded again
  const given = about.given === about.version;
  main.replaceChildren(
    make("h1", {}, W.kept), make("p", {}, about.main.slice(1)),
    make("p", {}, !n ? W.same : given ? W.ask : W.changed(n)),
    ...(n ? [changes(about)] : []),
    make("div", { className: "do" },
      ...(n && given ? [button(W.saved, saved, "main"), button(W.again, download)] : n ? [button(W.download, download, "main")] : []),
      make("a", { href: "/", className: n ? "" : "main" }, W.go), button(W.close, close)),
    make("section", {}, make("h2", {}, W.another), make("p", {}, W.what), pick(""), connecting(), status),
  );
}

async function started({ act }) {
  await act(async () => {
    try {
      const r = await AdzukiHub.pull(AdzukiStore, { patience: 5000 });
      if (r.clash) return show(W.behind);
    } catch (e) {
      if (e.kind !== "offline") throw e;
    }
    location.replace("/");
  });
}

// Only resume read views. An entry number, a query or an add/refund draft
// from a link may refer to a different ledger.
function destination() {
  const pages = document.documentElement.dataset.pages?.split(" ") ?? [];
  if (!pages.some((name) => location.pathname === "/" + name + "/")) return "/";
  const url = new URL(location.pathname, location.origin);
  const params = new URLSearchParams(location.search);
  for (const key of ["time", "interval", "conversion", "account", "filter", "by", "search"]) {
    if (params.has(key)) url.searchParams.set(key, params.get(key));
  }
  return url.pathname + url.search;
}

async function begin() {
  try {
    // Registering waits for a new version to be downloaded. With a worker already here the page opens through that one
    // meanwhile, however long it takes, or if it fails.
    const here = await navigator.serviceWorker.getRegistration();
    const registering = navigator.serviceWorker.register("/sw.js");
    if (here?.active) registering.catch(console.error);
    else await registering;
    const registration = await navigator.serviceWorker.ready;
    // A hard refresh bypasses an already active worker. Ask it to take
    // control again, without waiting forever for another activation.
    if (!navigator.serviceWorker.controller) {
      await new Promise((done) => {
        const finish = () => {
          clearTimeout(timer);
          navigator.serviceWorker.removeEventListener("controllerchange", finish);
          done();
        };
        const timer = setTimeout(finish, 3000);
        navigator.serviceWorker.addEventListener("controllerchange", finish);
        registration.active?.postMessage("claim");
      });
      if (!navigator.serviceWorker.controller) {
        if (sessionStorage.getItem("rava-retry")) throw new Error("Worker unavailable");
        sessionStorage.setItem("rava-retry", "1");
        return location.reload();
      }
    }
    sessionStorage.removeItem("rava-retry");
    if (location.pathname !== "/open/" && await AdzukiStore.about()) return location.replace(destination());
    const there = await show();
    // the app on a phone's screen begins here: the newest ledger, or without a network the one that is here
    if (there && new URLSearchParams(location.search).has("app")) await started(there);
  } catch (e) {
    console.error(e);
    main.replaceChildren(make("h1", {}, W.title), make("p", { role: "alert" }, W.old));
  }
}
begin();

// a page the browser kept may say less than was written since
addEventListener("pageshow", (e) => { if (e.persisted) location.reload(); });
