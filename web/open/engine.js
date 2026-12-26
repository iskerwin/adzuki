// Runs adzuki.wasm over files kept in memory: the part of WASI it asks for, and requests to it. Used by the service
// worker (web/sw.js) and by the checks in Node (oracle/web_check.mjs).
"use strict";

const [BADF, EXIST, INVAL, IO, ISDIR, NOENT, NOSYS, NOTDIR] = [8, 20, 28, 29, 31, 44, 52, 54];
const [DIRECTORY, REGULAR] = [3, 4];

class Files {
  // `entries` are [path, bytes], the paths absolute; `absent` are [path, size] of files that are known of and not here.
  // Reading one of those fails and is written down in `wanted`: what was asked is to be asked again when they are here,
  // or when they are in `lost`, as they can't be had now.
  constructor(entries, absent = [], lost = new Set()) {
    this.all = new Map();
    this.folders = new Set(["/"]);
    this.time = BigInt(Date.now()) * 1000000n;
    // what was written and what was taken away since `settle`
    this.written = new Set();
    this.removed = new Set();
    this.wanted = new Set();
    this.lost = lost;
    for (const [path, bytes] of entries) this.put(path.normalize("NFC"), bytes);
    for (const [path, size] of absent) {
      this.put(path, new Uint8Array());
      Object.assign(this.all.get(path), { length: size, absent: true });
    }
    this.settle();
  }

  settle() {
    this.written.clear();
    this.removed.clear();
  }

  // no two moments are the same: a file's time tells whether it changed
  now() {
    const t = BigInt(Date.now()) * 1000000n;
    this.time = t > this.time ? t : this.time + 1000n;
    return this.time;
  }

  put(path, bytes) {
    this.all.set(path, { bytes, length: bytes.length, time: this.now() });
    this.folder(path.slice(0, path.lastIndexOf("/")) || "/");
    this.touch(path);
  }

  folder(path) {
    for (let p = path; !this.folders.has(p); p = p.slice(0, p.lastIndexOf("/")) || "/") this.folders.add(p);
  }

  touch(path) {
    this.written.add(path);
    this.removed.delete(path);
  }

  drop(path) {
    this.all.delete(path);
    this.written.delete(path);
    this.removed.add(path);
  }

  // whether the file's bytes are missing, which somebody needs now
  missing(path) {
    if (!this.all.get(path)?.absent) return false;
    if (!this.lost.has(path)) this.wanted.add(path);
    return true;
  }

  bytes(path) {
    const f = this.all.get(path);
    return f.bytes.subarray(0, f.length);
  }

  under(path) {
    const start = path === "/" ? "/" : `${path}/`;
    const names = new Map();
    const add = (type) => (p) => {
      if (p.length > start.length && p.startsWith(start) && !p.includes("/", start.length)) names.set(p.slice(start.length), type);
    };
    this.folders.forEach(add(DIRECTORY));
    [...this.all.keys()].forEach(add(REGULAR));
    return [...names].sort(([a], [b]) => (a < b ? -1 : 1));
  }
}

class Exit extends Error {}

function wasi(files, memory) {
  const open = new Map([[3, { path: "/", folder: true }]]);
  let next = 4;
  const view = () => new DataView(memory().buffer);
  const bytes = (at, length) => new Uint8Array(memory().buffer, at, length);
  const path = (fd, at, length) => {
    const base = open.get(fd)?.path;
    const parts = [];
    for (const p of `${base}/${new TextDecoder().decode(bytes(at, length))}`.split("/")) {
      if (p === "..") parts.pop();
      else if (p && p !== ".") parts.push(p);
    }
    // a name has one spelling here, whatever the disk it came from made of its accents
    return `/${parts.join("/")}`.normalize("NFC");
  };
  const stat = (p, at) => {
    const f = files.all.get(p);
    if (!f && !files.folders.has(p)) return NOENT;
    bytes(at, 64).fill(0);
    const v = view();
    v.setUint8(at + 16, f ? REGULAR : DIRECTORY);
    v.setBigUint64(at + 24, 1n, true);
    v.setBigUint64(at + 32, BigInt(f?.length ?? 0), true);
    for (const i of [40, 48, 56]) v.setBigUint64(at + i, f?.time ?? times(p), true);
    return 0;
  };
  // a folder's time is its newest file's: enough to see that something in it changed
  const times = (p) => {
    let t = 0n;
    const start = p === "/" ? "/" : `${p}/`;
    for (const [q, f] of files.all) if (q.startsWith(start) && f.time > t) t = f.time;
    return t + BigInt(files.under(p).length);
  };
  const vectors = (at, count) => {
    const v = view();
    return Array.from({ length: count }, (_, i) => bytes(v.getUint32(at + i * 8, true), v.getUint32(at + i * 8 + 4, true)));
  };
  const calls = {
    random_get: (at, length) => {
      // no more than 64 KiB at once
      for (let i = 0; i < length; i += 65536) crypto.getRandomValues(bytes(at + i, Math.min(65536, length - i)));
      return 0;
    },
    environ_sizes_get: (count, size) => {
      view().setUint32(count, 0, true);
      view().setUint32(size, 0, true);
      return 0;
    },
    environ_get: () => 0,
    clock_time_get: (_id, _precision, at) => {
      view().setBigUint64(at, files.now(), true);
      return 0;
    },
    fd_prestat_get: (fd, at) => {
      if (fd !== 3) return BADF;
      view().setUint32(at, 0, true);
      view().setUint32(at + 4, 1, true);
      return 0;
    },
    fd_prestat_dir_name: (_fd, at) => {
      bytes(at, 1)[0] = 47;
      return 0;
    },
    fd_fdstat_get: (fd, at) => {
      const f = open.get(fd);
      if (!f && fd > 2) return BADF;
      bytes(at, 24).fill(0);
      view().setUint8(at, f ? (f.folder ? DIRECTORY : REGULAR) : 2);
      view().setBigUint64(at + 8, 0x1fffffffn, true);
      view().setBigUint64(at + 16, 0x1fffffffn, true);
      return 0;
    },
    fd_filestat_get: (fd, at) => (open.has(fd) ? stat(open.get(fd).path, at) : BADF),
    fd_sync: () => 0,
    fd_close: (fd) => (open.delete(fd) ? 0 : BADF),
    fd_read: (fd, at, count, done) => {
      const f = open.get(fd);
      if (!f) return BADF;
      if (f.folder) return ISDIR;
      if (files.missing(f.path)) return IO;
      const from = files.all.get(f.path);
      let n = 0;
      for (const to of vectors(at, count)) {
        const part = from ? from.bytes.subarray(f.at, Math.min(f.at + to.length, from.length)) : [];
        to.set(part);
        f.at += part.length;
        n += part.length;
      }
      view().setUint32(done, n, true);
      return 0;
    },
    fd_write: (fd, at, count, done) => {
      const parts = vectors(at, count);
      const n = parts.reduce((a, p) => a + p.length, 0);
      view().setUint32(done, n, true);
      if (fd === 1 || fd === 2) {
        console.error(parts.map((p) => new TextDecoder().decode(p.slice())).join(""));
        return 0;
      }
      const f = open.get(fd);
      if (!f || f.folder) return BADF;
      const to = files.all.get(f.path);
      if (!to) return BADF;
      if (files.missing(f.path)) return IO;
      if (f.append) f.at = to.length;
      if (f.at + n > to.bytes.length) {
        const more = new Uint8Array(Math.max(f.at + n, to.bytes.length * 2));
        more.set(to.bytes);
        to.bytes = more;
      }
      for (const p of parts) {
        to.bytes.set(p, f.at);
        f.at += p.length;
      }
      to.length = Math.max(to.length, f.at);
      to.time = files.now();
      files.touch(f.path);
      return 0;
    },
    fd_readdir: (fd, at, length, cookie, used) => {
      const f = open.get(fd);
      if (!f?.folder) return NOTDIR;
      const out = bytes(at, length);
      let n = 0;
      const names = files.under(f.path);
      for (let i = Number(cookie); i < names.length && n < length; i++) {
        const name = new TextEncoder().encode(names[i][0]);
        const entry = new Uint8Array(24 + name.length);
        const v = new DataView(entry.buffer);
        v.setBigUint64(0, BigInt(i + 1), true);
        v.setUint32(16, name.length, true);
        v.setUint8(20, names[i][1]);
        entry.set(name, 24);
        // the last one may be cut: it is asked for again
        out.set(entry.subarray(0, length - n), n);
        n += Math.min(entry.length, length - n);
      }
      view().setUint32(used, n, true);
      return 0;
    },
    path_open: (fd, _follow, at, length, how, _rights, _inheriting, flags, to) => {
      const p = path(fd, at, length);
      const [create, folder, exclusive, truncate] = [how & 1, how & 2, how & 4, how & 8];
      const there = files.all.has(p);
      if (files.folders.has(p)) {
        if (create && exclusive) return EXIST;
        open.set(next, { path: p, folder: true });
      } else {
        if (folder) return there ? NOTDIR : NOENT;
        if (there && create && exclusive) return EXIST;
        if (!there && !(create && files.folders.has(p.slice(0, p.lastIndexOf("/")) || "/"))) return NOENT;
        if (!there || truncate) files.put(p, new Uint8Array());
        open.set(next, { path: p, at: 0, append: (flags & 1) !== 0 });
      }
      view().setUint32(to, next++, true);
      return 0;
    },
    path_filestat_get: (fd, _follow, at, length, to) => stat(path(fd, at, length), to),
    // there are no links
    path_readlink: (fd, at, length) => {
      const p = path(fd, at, length);
      return files.all.has(p) || files.folders.has(p) ? INVAL : NOENT;
    },
    path_create_directory: (fd, at, length) => {
      const p = path(fd, at, length);
      if (files.all.has(p) || files.folders.has(p)) return EXIST;
      files.folder(p);
      return 0;
    },
    // a second name for a file: as nothing is written through the first one any more, a copy is the same
    path_link: (fd, _follow, at, length, toFd, toAt, toLength) => {
      const [from, to] = [path(fd, at, length), path(toFd, toAt, toLength)];
      if (!files.all.has(from)) return NOENT;
      if (files.all.has(to) || files.folders.has(to)) return EXIST;
      if (files.missing(from)) return IO;
      files.put(to, files.bytes(from).slice());
      return 0;
    },
    path_rename: (fd, at, length, toFd, toAt, toLength) => {
      const [from, to] = [path(fd, at, length), path(toFd, toAt, toLength)];
      if (!files.all.has(from)) return NOENT;
      if (files.folders.has(to)) return ISDIR;
      if (files.missing(from)) return IO;
      files.put(to, files.bytes(from));
      files.drop(from);
      return 0;
    },
    path_unlink_file: (fd, at, length) => {
      const p = path(fd, at, length);
      if (!files.all.has(p)) return files.folders.has(p) ? ISDIR : NOENT;
      files.drop(p);
      return 0;
    },
    proc_exit: (code) => {
      throw new Exit(`it ended with ${code}`);
    },
  };
  return new Proxy(calls, { get: (all, name) => all[name] ?? (() => NOSYS) });
}

class Engine {
  static async start(module, files) {
    const e = new Engine();
    e.files = files;
    const host = wasi(files, () => e.instance.exports.memory);
    const needed = {};
    for (const i of WebAssembly.Module.imports(module)) (needed[i.module] ??= {})[i.name] = host[i.name];
    e.instance = await WebAssembly.instantiate(module, needed);
    e.instance.exports._initialize();
    return e;
  }

  // throws when it breaks down: then nothing more can be asked of it
  ask(head, body = new Uint8Array()) {
    const { input, run, output, memory } = this.instance.exports;
    const first = new TextEncoder().encode(`${JSON.stringify(head)}\n`);
    const at = input(first.length + body.length);
    const to = new Uint8Array(memory.buffer, at, first.length + body.length);
    to.set(first);
    to.set(body, first.length);
    const length = run();
    const out = new Uint8Array(memory.buffer, output(), length).slice();
    const end = out.indexOf(10);
    return { ...JSON.parse(new TextDecoder().decode(out.subarray(0, end))), body: out.subarray(end + 1) };
  }
}

globalThis.Adzuki = { Files, Engine };
