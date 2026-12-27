// The one ledger a browser keeps, in its own database: the files, and what is known of them. One from GitHub also has
// the commit it came from, and the key to its repository, which no page of the ledger is ever given. The page that opens a
// ledger and the service worker both use it, each inside `alone`.
"use strict";

const alone = (work) => navigator.locks.request("adzuki", work);

function database() {
  return new Promise((done, fail) => {
    const r = indexedDB.open("adzuki", 1);
    r.onupgradeneeded = () => {
      r.result.createObjectStore("files");
      r.result.createObjectStore("ledger");
    };
    r.onsuccess = () => done(r.result);
    r.onerror = () => fail(r.error);
  });
}

// `work` is given both stores; what it asks for is there once all of it is on disk, or none of it is
async function stored(mode, work) {
  const db = await database();
  try {
    return await new Promise((done, fail) => {
      const t = db.transaction(["files", "ledger"], mode, { durability: "strict" });
      const asked = work(t.objectStore("files"), t.objectStore("ledger"));
      t.oncomplete = () => done(asked?.map((r) => r.result));
      t.onabort = t.onerror = () => fail(t.error);
    });
  } finally {
    db.close();
  }
}

const Store = {
  alone,
  // { id, main, token, version, changed, removed, added, github }: the three lists are of paths, since they were last
  // given back or committed; `token` is Rava's own, and `github` is { repo, branch }
  about: async () => (await stored("readonly", (_, l) => [l.get("ledger")]))[0],
  // what was chosen for the pages, if anything: their language, and whether they are without amounts
  choices: async () => {
    const [language, veil] = await stored("readonly", (_, l) => [l.get("language"), l.get("veil")]);
    return { language, veil };
  },
  choose: (what, value) => stored("readwrite", (_, l) => { l.put(value, what); }),
  files: async () => {
    const [names, all] = await stored("readonly", (f) => [f.getAllKeys(), f.getAll()]);
    return names.map((n, i) => [n, all[i]]);
  },
  // the commit the files came from (github.js), with those that aren't here; one that is being sent; the key
  remote: async () => {
    const [base, sending, key] = await stored("readonly", (_, l) => [l.get("base"), l.get("sending"), l.get("key")]);
    return { base, sending, key };
  },
  // a new ledger in place of the old one, and of its key
  replace: (about, files, remote = {}) => stored("readwrite", (f, l) => {
    f.clear();
    // all but those choices
    l.delete(IDBKeyRange.upperBound("language", true));
    l.delete(IDBKeyRange.bound("language", "veil", true, true));
    l.delete(IDBKeyRange.lowerBound("veil", true));
    if (about) l.put(about, "ledger");
    for (const k in remote) l.put(remote[k], k);
    for (const [path, bytes] of files) f.put(bytes, path);
  }),
  save: (about, put, removed, remote = {}) => stored("readwrite", (f, l) => {
    l.put(about, "ledger");
    for (const k in remote) l.put(remote[k], k);
    for (const [path, bytes] of put) f.put(bytes, path);
    for (const path of removed) f.delete(path);
  }),
};
globalThis.AdzukiStore = Store;
