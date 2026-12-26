// The one ledger a browser keeps, in its own database: the files, and what is known of them. The page that opens a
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
  // { id, main, token, version, changed, removed, at }: `changed` and `removed` are paths, since they were last given back
  about: async () => (await stored("readonly", (_, l) => [l.get("ledger")]))[0],
  // the one chosen for the pages, if any
  language: async () => (await stored("readonly", (_, l) => [l.get("language")]))[0],
  choose: (language) => stored("readwrite", (_, l) => { l.put(language, "language"); }),
  files: async () => {
    const [names, all] = await stored("readonly", (f) => [f.getAllKeys(), f.getAll()]);
    return names.map((n, i) => [n, all[i]]);
  },
  // a new ledger in place of the old one
  replace: (about, files) => stored("readwrite", (f, l) => {
    f.clear();
    // all but the language
    l.delete(IDBKeyRange.upperBound("language", true));
    l.delete(IDBKeyRange.lowerBound("language", true));
    if (about) l.put(about, "ledger");
    for (const [path, bytes] of files) f.put(bytes, path);
  }),
  save: (about, put, removed) => stored("readwrite", (f, l) => {
    l.put(about, "ledger");
    for (const [path, bytes] of put) f.put(bytes, path);
    for (const path of removed) f.delete(path);
  }),
};
globalThis.AdzukiStore = Store;
