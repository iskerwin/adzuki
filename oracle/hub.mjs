// GitHub's API as far as the browser version uses it, over a real git repository, for the checks: the names of files,
// trees and commits are git's own. `serve(url, init)` answers like fetch.

import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export class Hub {
  constructor(name = "someone/books", key = "secret") {
    this.name = name;
    this.key = key;
    this.dir = mkdtempSync(join(tmpdir(), "adzuki-hub-"));
    this.asked = [];
    // called before an answer: it may do something meanwhile, or give another answer
    this.before = () => {};
    this.after = () => {};
    this.git(["init", "-q", "--bare", "-b", "main"]);
    // on a Mac git would spell names its own way
    this.git(["config", "core.precomposeunicode", "false"]);
  }

  git(args, input, env = {}) {
    return execFileSync("git", args, {
      cwd: this.dir, input, maxBuffer: 1 << 28, stdio: ["pipe", "pipe", "pipe"],
      env: { PATH: process.env.PATH, HOME: this.dir, GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "Someone", GIT_AUTHOR_EMAIL: "s@example.org",
        GIT_COMMITTER_NAME: "Someone", GIT_COMMITTER_EMAIL: "s@example.org", ...env },
    });
  }

  line(...args) {
    return this.git(args).toString().trim();
  }

  tree(base, entries) {
    const env = { GIT_INDEX_FILE: join(this.dir, `index-${Math.random()}`) };
    if (base) this.git(["read-tree", base], undefined, env);
    const said = entries.map((e) => (e.sha === null ? `0 ${"0".repeat(40)}\t${e.path}\0` : `${e.mode} ${e.sha}\t${e.path}\0`)).join("");
    this.git(["update-index", "-z", "--index-info"], said, env);
    const sha = this.git(["write-tree"], undefined, env).toString().trim();
    rmSync(env.GIT_INDEX_FILE, { force: true });
    return sha;
  }

  // a commit from elsewhere: { path: text, null, or { text, mode } or { link } }
  push(files, branch = "main") {
    let head = "";
    try { head = this.line("rev-parse", "--verify", "-q", `refs/heads/${branch}`); } catch { /* the first */ }
    const entries = Object.entries(files).map(([path, to]) => {
      const { link, text = link, mode = link ? "120000" : "100644" } = typeof to === "string" ? { text: to } : to ?? {};
      return { path, mode, sha: to === null ? null : this.git(["hash-object", "-w", "--stdin"], text).toString().trim() };
    });
    const tree = this.tree(head, entries);
    const commit = this.line("commit-tree", tree, "-m", "elsewhere", ...(head ? ["-p", head] : []));
    this.line("update-ref", `refs/heads/${branch}`, commit);
    return commit;
  }

  read(path, branch = "main") {
    return this.git(["cat-file", "blob", `refs/heads/${branch}:${path}`]).toString();
  }

  names(branch = "main") {
    return this.git(["ls-tree", "-r", "--name-only", "-z", `refs/heads/${branch}`]).toString().split("\0").filter(Boolean);
  }

  serve = async (url, init = {}) => {
    const { method = "GET", headers = {}, body } = init;
    const path = new URL(url).pathname.replace(`/repos/${this.name}`, "");
    const auth = Object.entries(headers).find(([k]) => k.toLowerCase() === "authorization")?.[1];
    const accept = Object.entries(headers).find(([k]) => k.toLowerCase() === "accept")?.[1] ?? "";
    this.asked.push(`${method} ${path}`);
    const json = (status, value, more = {}) => new Response(JSON.stringify(value), { status, headers: { "Content-Type": "application/json", ...more } });
    const early = await this.before(method, path, json);
    if (early) return early;
    if (!url.includes(`/repos/${this.name}`)) return json(404, { message: "Not Found" });
    if (auth !== `Bearer ${this.key}`) return json(401, { message: "Bad credentials" });
    const r = this.reply(method, decodeURIComponent(path), body && JSON.parse(body), json, accept);
    return (await this.after(method, path, json)) ?? r;
  };

  reply(method, path, body, json, accept) {
    let m;
    const known = (name) => { try { return this.line("rev-parse", "--verify", "-q", name); } catch { return undefined; } };
    if (method === "GET") {
      if (path === "") return json(200, { default_branch: "main" });
      if ((m = /^\/git\/ref\/(heads\/.+)$/.exec(path))) {
        if (!this.line("for-each-ref")) return json(409, { message: "Git Repository is empty." });
        const sha = known(`refs/${m[1]}`);
        return sha ? json(200, { ref: `refs/${m[1]}`, object: { sha, type: "commit" } }) : json(404, { message: "Not Found" });
      }
      if ((m = /^\/compare\/(\w+)\.\.\.(\w+)$/.exec(path))) {
        const [behind, ahead] = this.line("rev-list", "--left-right", "--count", `${m[1]}...${m[2]}`).split("\t").map(Number);
        return json(200, { status: behind ? (ahead ? "diverged" : "behind") : ahead ? "ahead" : "identical" });
      }
      if ((m = /^\/git\/commits\/(\w+)$/.exec(path))) return json(200, { sha: m[1], tree: { sha: this.line("rev-parse", `${m[1]}^{tree}`) } });
      if ((m = /^\/git\/trees\/(\w+)$/.exec(path))) {
        const tree = this.git(["ls-tree", "-r", "-t", "-l", "-z", m[1]]).toString().split("\0").filter(Boolean).map((l) => {
          const [, mode, type, sha, size, name] = /^(\d+) (\w+) (\w+) +(\S+)\t([^]*)$/.exec(l);
          return { path: name, mode, type, sha, ...(type === "blob" ? { size: Number(size) } : {}) };
        });
        return json(200, { sha: m[1], tree, truncated: false });
      }
      if ((m = /^\/git\/blobs\/(\w+)$/.exec(path)) && accept.includes("raw")) return new Response(this.git(["cat-file", "blob", m[1]]), { status: 200 });
    }
    if (path === "/git/blobs" && method === "POST") {
      return json(201, { sha: this.git(["hash-object", "-w", "--stdin"], Buffer.from(body.content, body.encoding)).toString().trim() });
    }
    if (path === "/git/trees" && method === "POST") return json(201, { sha: this.tree(body.base_tree, body.tree) });
    if (path === "/git/commits" && method === "POST") {
      return json(201, { sha: this.line("commit-tree", body.tree, "-m", body.message, ...body.parents.flatMap((p) => ["-p", p])) });
    }
    if (path === "/git/refs" && method === "POST") {
      if (known(body.ref)) return json(422, { message: "Reference already exists" });
      this.line("update-ref", body.ref, body.sha);
      return json(201, { ref: body.ref });
    }
    if ((m = /^\/git\/refs\/(heads\/.+)$/.exec(path)) && method === "PATCH") {
      try { this.line("merge-base", "--is-ancestor", `refs/${m[1]}`, body.sha); } catch {
        if (!body.force) return json(422, { message: "Update is not a fast forward" });
      }
      this.line("update-ref", `refs/${m[1]}`, body.sha);
      return json(200, { ref: `refs/${m[1]}` });
    }
    return json(404, { message: "Not Found" });
  }

  end() {
    rmSync(this.dir, { recursive: true, force: true });
  }
}
