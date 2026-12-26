// A ledger kept in a GitHub repository: read, brought up to date and committed through GitHub's API, by the page that
// opens ledgers (open.js) and, for a document that is asked for, by the service worker. The checks run it in Node.
"use strict";

const API = "https://api.github.com";

// what is loaded at once; the rest is listed, and loaded when it is asked for
const FIRST = /\.(beancount|bean|adzuki|toml|json|csv|tsv|txt|bql|ofx|qfx|xml)$/i;

// `kind`: offline, token, denied, missing, empty, rate, moved, large, twice, other
class Refused extends Error {
  constructor(kind, message = kind) {
    super(message);
    this.kind = kind;
  }
}

const hex = (b) => [...new Uint8Array(b)].map((n) => n.toString(16).padStart(2, "0")).join("");

// the name git has for these bytes
async function named(bytes) {
  const head = new TextEncoder().encode(`blob ${bytes.length}\0`);
  const all = new Uint8Array(head.length + bytes.length);
  all.set(head);
  all.set(bytes, head.length);
  return hex(await crypto.subtle.digest("SHA-1", all));
}

function base64(bytes) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

// `work` on each, a few at a time
async function each(list, work, most = 6) {
  const out = [];
  let next = 0;
  await Promise.all(Array.from({ length: Math.min(most, list.length) }, async () => {
    while (next < list.length) {
      const i = next++;
      out[i] = await work(list[i]);
    }
  }));
  return out;
}

class Hub {
  constructor({ repo, branch, token, fetch: get = (...a) => fetch(...a) }) {
    Object.assign(this, { repo, branch, token, get });
  }

  async call(path, { method = "GET", body, raw = false, patience = 60000 } = {}) {
    let r;
    try {
      r = await this.get(`${API}/repos/${this.repo}${path}`, {
        method,
        // a branch read a minute ago may have moved
        cache: "no-store",
        credentials: "omit",
        referrerPolicy: "no-referrer",
        signal: AbortSignal.timeout(patience),
        headers: {
          Accept: raw ? "application/vnd.github.raw+json" : "application/vnd.github+json",
          "X-GitHub-Api-Version": "2022-11-28",
          ...(this.token ? { Authorization: `Bearer ${this.token}` } : {}),
          ...(body ? { "Content-Type": "application/json" } : {}),
        },
        body: body && JSON.stringify(body),
      });
      if (r.ok) return raw ? new Uint8Array(await r.arrayBuffer()) : await r.json();
    } catch (e) {
      throw new Refused("offline", e?.message);
    }
    const said = (await r.json().catch(() => ({}))).message ?? `HTTP ${r.status}`;
    const spent = r.headers.get("x-ratelimit-remaining") === "0" || r.headers.has("retry-after");
    const kind = { 401: "token", 403: "denied", 404: "missing" }[r.status];
    throw new Refused(spent && [403, 429].includes(r.status) ? "rate" : kind ?? (r.status >= 500 ? "offline" : "other"), said);
  }

  ref(branch = this.branch) {
    return `heads/${branch.split("/").map(encodeURIComponent).join("/")}`;
  }

  // the branch to use when none was named
  async main() {
    return (await this.call("")).default_branch;
  }

  async head(patience) {
    try {
      return (await this.call(`/git/ref/${this.ref()}`, { patience })).object.sha;
    } catch (e) {
      // a repository with no commit has no branches either
      if (e.kind === "other" && /empty/i.test(e.message)) throw new Refused("empty", e.message);
      throw e;
    }
  }

  // the files of a commit that can be a ledger's: no hidden ones, no links, no other repositories in it. Those are
  // left alone by what is committed here.
  async at(commit) {
    const { tree } = await this.call(`/git/commits/${commit}`);
    const all = await this.call(`/git/trees/${tree.sha}?recursive=1`);
    if (all.truncated) throw new Refused("large");
    const files = {};
    for (const f of all.tree) {
      if (f.type !== "blob" || !f.mode.startsWith("100") || `/${f.path}`.includes("/.")) continue;
      const path = `/${this.repo.split("/")[1]}/${f.path}`.normalize("NFC");
      // two spellings of one name can't both be kept here
      if (files[path]) throw new Refused("twice", f.path);
      files[path] = { name: f.path, sha: f.sha, size: f.size, mode: f.mode };
    }
    return { commit, tree: tree.sha, files };
  }

  // whether `commit` is in the history of `head`
  async holds(commit, head) {
    try {
      return ["ahead", "identical"].includes((await this.call(`/compare/${commit}...${head}?per_page=1`)).status);
    } catch (e) {
      // no branch ever had it, and it is gone
      if (e.kind === "missing") return false;
      throw e;
    }
  }

  async blob(sha) {
    const bytes = await this.call(`/git/blobs/${sha}`, { raw: true });
    if (await named(bytes) !== sha) throw new Refused("offline", "a file came damaged");
    return bytes;
  }

  // a commit of `changes` ([path, bytes], or no bytes for a file that is gone) on `base`; no branch has it yet
  async commit(base, changes, message) {
    const names = spelled(base);
    const tree = await each(changes, async ([path, bytes]) => {
      const was = base.files[path];
      const entry = { path: was?.name ?? names(path), mode: was?.mode ?? "100644", type: "blob", sha: null };
      if (bytes) {
        entry.sha = await named(bytes);
        const { sha } = await this.call("/git/blobs", { method: "POST", body: { content: base64(bytes), encoding: "base64" } });
        if (sha !== entry.sha) throw new Refused("offline", "a file went damaged");
      }
      return entry;
    }, 4);
    const made = await this.call("/git/trees", { method: "POST", body: { base_tree: base.tree, tree } });
    const commit = await this.call("/git/commits", { method: "POST", body: { message, tree: made.sha, parents: [base.commit] } });
    const files = { ...base.files };
    changes.forEach(([path, bytes], i) => {
      if (bytes) files[path] = { name: tree[i].path, sha: tree[i].sha, size: bytes.length, mode: tree[i].mode };
      else delete files[path];
    });
    return { commit: commit.sha, tree: made.sha, files };
  }

  // the branch goes on to `commit`, unless it went on to another one
  async move(commit) {
    try {
      await this.call(`/git/refs/${this.ref()}`, { method: "PATCH", body: { sha: commit, force: false } });
    } catch (e) {
      if (e.kind === "other" && /fast.forward/i.test(e.message)) throw new Refused("moved", e.message);
      throw e;
    }
  }

  async branched(branch, commit) {
    await this.call("/git/refs", { method: "POST", body: { ref: `refs/heads/${branch}`, sha: commit } });
  }
}

// the repository's own spelling of a new file's folders
function spelled(base) {
  const folders = new Map();
  for (const [path, { name }] of Object.entries(base.files)) {
    const [mine, theirs] = [path.split("/").slice(2), name.split("/")];
    for (let i = 1; i < mine.length; i++) folders.set(mine.slice(0, i).join("/"), theirs.slice(0, i).join("/"));
  }
  return (path) => {
    const parts = path.split("/").slice(2);
    for (let i = parts.length - 1; i > 0; i--) {
      const known = folders.get(parts.slice(0, i).join("/"));
      if (known !== undefined) return [known, ...parts.slice(i)].join("/");
    }
    return parts.join("/");
  };
}

// What was changed here since `base`: { path: sha, or null for a file that is gone }. `candidates` are the paths that
// may be; `files` is a Map of what is here.
async function mine(base, candidates, files) {
  const out = {};
  for (const p of candidates) {
    const bytes = files.get(p);
    const sha = bytes ? await named(bytes) : null;
    if (sha !== (base.files[p]?.sha ?? null)) out[p] = sha;
  }
  return out;
}

// the paths that differ between two commits
const moved = (a, b) => [...new Set([...Object.keys(a.files), ...Object.keys(b.files)])]
  .filter((p) => a.files[p]?.sha !== b.files[p]?.sha);

// those that were changed here and there, and not to the same
const both = (base, next, own) => moved(base, next).filter((p) => p in own && own[p] !== (next.files[p]?.sha ?? null));

// files that are in the commit and weren't loaded: [path, size]
const absent = (about, base, here) => Object.entries(base?.files ?? {})
  .filter(([p]) => !here.has(p) && !about.removed.includes(p)).map(([p, f]) => [p, f.size]);

const settled = (about, own, base) => ({
  ...about,
  changed: Object.keys(own).filter((p) => own[p]),
  removed: Object.keys(own).filter((p) => !own[p]),
  added: Object.keys(own).filter((p) => own[p] && !base.files[p]),
});

// all that is kept, at one moment
async function kept(store) {
  const about = await store.about();
  if (!about?.github) throw new Refused("other", "no repository is connected");
  const files = new Map(await store.files());
  return { about, files, ...await store.remote() };
}
const same = (a, b) => a.about.id === b.about.id && a.base.commit === b.base.commit;
const candidates = (k) => [...k.about.changed, ...k.about.removed];
const hub = (k, get) => new Hub({ ...k.about.github, token: k.key, fetch: get });

// what is kept came to `next` as it was sent; what was changed meanwhile is still to be sent
const arrived = (store, k, next) => store.alone(async () => {
  const now = await kept(store);
  if (!same(k, now)) throw new Refused("moved");
  const own = await mine(next, candidates(now), now.files);
  await store.save({ ...settled(now.about, own, next), given: undefined }, [], [], { base: next, sending: undefined });
  return kept(store);
});

// What is kept, the branch, and its newest commit. A commit that was sent and never confirmed may be in it.
async function look(store, get, patience) {
  let k = await store.alone(() => kept(store));
  const h = hub(k, get);
  let head = await h.head(patience);
  // GitHub may answer with the commit before for a moment; only when it still does was the branch really put back
  if (head !== k.base.commit && head !== k.sending?.commit && await h.holds(head, k.base.commit)) {
    await new Promise((done) => setTimeout(done, 2000));
    head = await h.head();
  }
  let sent = 0;
  if (k.sending && head !== k.base.commit && (head === k.sending.commit || await h.holds(k.sending.commit, head))) {
    sent = moved(k.base, k.sending).length;
    k = await arrived(store, k, k.sending);
  }
  return { k, h, head, sent };
}

// The files of a repository's branch, to be kept: { github, base, files }.
async function first({ repo, branch, key, fetch: get }, most, progress = () => {}) {
  const h = new Hub({ repo, branch, token: key, fetch: get });
  h.branch ||= await h.main();
  const base = await h.at(await h.head());
  const list = Object.entries(base.files).filter(([p]) => FIRST.test(p));
  if (list.reduce((a, [, f]) => a + f.size, 0) > most) throw new Refused("large");
  let n = 0;
  const files = await each(list, async ([p, f]) => {
    const bytes = await h.blob(f.sha);
    progress(++n, list.length);
    return [p, bytes];
  });
  return { github: { repo, branch: h.branch }, base, files };
}

// Loads files that weren't, for the service worker.
async function fill(store, paths, get) {
  const k = await store.alone(() => kept(store));
  const h = hub(k, get);
  const put = await each(paths.filter((p) => k.base.files[p]), async (p) => [p, await h.blob(k.base.files[p].sha)]);
  await store.alone(async () => {
    const now = await kept(store);
    const fits = ([p]) => !now.files.has(p) && now.base.files[p]?.sha === k.base.files[p].sha;
    if (now.about.id === k.about.id) await store.save(now.about, put.filter(fits), []);
  });
}

// Takes what is new on the branch. Files changed here stay as they are, and when one was changed there too nothing is
// taken: { clash: paths }. With `drop` GitHub's are taken for those paths, and what was changed here in them is gone.
async function pull(store, { drop = [], patience, fetch: get } = {}) {
  const { k, h, head } = await look(store, get, patience);
  if (head === k.base.commit) return { taken: 0 };
  const next = await h.at(head);
  const left = (own) => both(k.base, next, own).filter((p) => !drop.includes(p));
  const own = await mine(k.base, candidates(k), k.files);
  if (left(own).length) return { clash: left(own) };
  const news = moved(k.base, next);
  const load = news.filter((p) => next.files[p] && FIRST.test(p) && !(own[p] === next.files[p].sha));
  const bytes = new Map(await each(load, async (p) => [p, await h.blob(next.files[p].sha)]));
  return store.alone(async () => {
    const now = await kept(store);
    if (!same(k, now)) throw new Refused("moved");
    const own = await mine(now.base, candidates(now), now.files);
    if (left(own).length) return { clash: left(own) };
    const [put, gone] = [[], []];
    for (const p of news) {
      if (p in own && own[p] === (next.files[p]?.sha ?? null)) continue;
      if (bytes.has(p)) put.push([p, bytes.get(p)]);
      else gone.push(p);
      delete own[p];
    }
    const rest = Object.fromEntries(Object.entries(own).filter(([p, sha]) => sha !== (next.files[p]?.sha ?? null)));
    // pages that are open notice, and the service worker reads it anew
    const about = { ...settled(now.about, rest, next), version: now.about.version + 1, given: undefined };
    await store.save(about, put, gone, { base: next, sending: undefined });
    return { taken: news.length };
  });
}

// Commits what was changed here and puts it on the branch, or on a new one, `aside`, that begins where this came from.
async function send(store, message, { aside, fetch: get } = {}) {
  const { k, h, head, sent } = await look(store, get);
  if (sent) return { sent };
  if (!aside && head !== k.base.commit) throw new Refused("moved");
  const own = await mine(k.base, candidates(k), k.files);
  const paths = Object.keys(own);
  if (!paths.length) return { sent: 0 };
  const next = await h.commit(k.base, paths.map((p) => [p, own[p] ? k.files.get(p) : undefined]), message);
  if (aside) {
    await h.branched(aside, next.commit);
    return { sent: paths.length };
  }
  await store.alone(async () => {
    const now = await kept(store);
    if (!same(k, now)) throw new Refused("moved");
    await store.save(now.about, [], [], { sending: next });
  });
  await h.move(next.commit);
  await arrived(store, k, next);
  return { sent: paths.length };
}

globalThis.AdzukiHub = { Hub, Refused, named, absent, first, fill, pull, send };
