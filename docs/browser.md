# Rava in a browser, with no server

    scripts/build-web.sh        # needs a Rust toolchain with the target wasm32-wasip1

makes `build/web`: files to be served as they are, by anything that serves files, at the root of an address (`http://127.0.0.1` or https; not `file://`). A ledger opened there is read, shown and changed inside the browser, and works without a network once it was loaded. It is sent nowhere: the pages may only load from the address they came from (their Content-Security-Policy), and there is nothing there that takes anything.

    uv run --no-project python -m http.server 5099 --bind 127.0.0.1 -d build/web

Don't serve it on a port `adzuki serve` uses: the browser would go on answering there itself.

## How it works

| Part | |
|---|---|
| `crates/adzuki-web` | All of Rava as a WASM module (WASI, 5.3 MB, 1.9 MB compressed): a request in, an answer out |
| `web/open/engine.js` | The part of WASI it asks for, over files in memory |
| `web/sw.js` | A service worker that answers the page's requests from the module. The browser may end it at any time: what was written is in the browser's database before the answer is given, and the next request begins from there |
| `web/open/` | Chooses a folder or files, and gives back what was changed |

The pages are the server's own, byte for byte, but for what isn't there:

- **The files on disk aren't touched.** A copy is opened; the changed files are downloaded, with their folders, to be put back. The sidebar counts those not downloaded yet, until the user says the file was saved, and removing or replacing the ledger asks first. A browser can clear what it keeps, and Safari may after a week without a visit, so what isn't downloaded isn't safe.
- One ledger at a time, up to 200 MB. Hidden files and folders are left out.
- No history (there is no git), no reading of documents' text, no PDF statements, no plugins: a ledger that names one says so among its errors. No HTTP API and no MCP.

## Checks

`oracle/web_check.mjs` runs the module in Node and compares its pages and headers with `adzuki serve` on the oracle's ledgers, then sends both the same writes and compares the files, ends the module and reads again. In Chromium and WebKit (by hand with Playwright, not in CI): choosing a folder, editing an entry, adding a document, closing the browser, opening it again with the server gone, and downloading.
