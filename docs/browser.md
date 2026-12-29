# Rava in a browser, with no server

    scripts/build-web.sh        # needs a Rust toolchain with the target wasm32-wasip1

makes `build/web`: files to be served as they are, by anything that serves files, at the root of an address (`http://127.0.0.1` or https; not `file://`). A ledger opened there is read, shown and changed inside the browser, and works without a network once it was loaded. One from this device is sent nowhere: Rava's pages may only load from the address they came from (their Content-Security-Policy), and there is nothing there that takes anything. One from a GitHub repository goes between the browser and GitHub, and nowhere else.

    uv run --no-project python -m http.server 5099 --bind 127.0.0.1 -d build/web

Don't serve it on a port `adzuki serve` uses: the browser would go on answering there itself.

## How it works

| Part | |
|---|---|
| `crates/adzuki-web` | All of Rava as a WASM module (WASI, 5.3 MB, 1.9 MB compressed): a request in, an answer out |
| `web/open/engine.js` | The part of WASI it asks for, over files in memory |
| `web/sw.js` | A service worker that answers the page's requests from the module. The browser may end it at any time: what was written is in the browser's database before the answer is given, and the next request begins from there |
| `web/open/` | Chooses a folder or files, and gives back what was changed; or connects a repository, pulls and commits |
| `web/open/github.js` | What is asked of GitHub's API, for that page and the service worker |

The pages are the server's own, byte for byte, but for what isn't there:

- **The files on disk aren't touched.** A copy is opened; the changed files are downloaded, with their folders, to be put back. The sidebar counts those not downloaded yet, until the user says the file was saved, and removing or replacing the ledger asks first. A browser can clear what it keeps, and Safari may after a week without a visit, so what isn't downloaded isn't safe.
- One ledger at a time, up to 200 MB (of a repository, what is loaded at first). Hidden files and folders are left out.
- Documents can't be deleted, as there is nowhere to keep them for a while.
- No history (there is no git), no reading of documents' text, no PDF statements, no plugins: a ledger that names one says so among its errors. No HTTP API and no MCP.

## A ledger from GitHub

Asks for the repository, the branch (or its default one) and an access token: a fine-grained one for that repository alone, with *Contents: Read and write*. The files of a commit are read, and what is changed in the browser is committed by hand, as one commit on that branch. Nothing is ever forced.

- **On a phone**: open the address in Safari, add it to the home screen, and connect from there: what an app on the home screen keeps may be apart from what Safari keeps, and Safari's week doesn't apply to it. Begun from the home screen, it pulls first; without a network it shows what it has, and what is written is committed later.
- **New commits there**: a commit is refused until they are pulled. Pulling takes the files that weren't changed here. If one was changed on both sides nothing is taken, and the user chooses: put the changes from here on a new branch, to be merged on a computer, or take GitHub's version of those files.
- **A commit that got no answer** is looked for in the branch's history the next time, so it isn't made twice.
- **Documents** are listed and only loaded when one is opened; so is any other file that isn't text a ledger is made of. Hidden files, links and submodules aren't loaded, and commits leave them as they are, with files' modes and the spelling of their names.
- **The token** is in this browser's database, unencrypted, until the ledger is removed. It is only sent to `api.github.com`, by the opening page and the service worker; the WASM module and Rava's pages are never given it. Whoever can use the unlocked phone can use it: if the phone is lost, revoke it on GitHub.
- **The address it is served from** should have nothing else on it, as all pages of one origin share what the browser keeps. A GitHub Pages project site (`name.github.io/adzuki/`) is no good for that, nor are the paths: it has to be at the root of its own name. The `pages` workflow, started by hand, builds `main` and publishes it to GitHub Pages under the name in the repository's Pages settings.

## Checks

`oracle/hub_check.mjs` runs what talks to GitHub, and the service worker, against an imitation of the API over a real git repository (`oracle/hub.mjs`): changes on either side, on both, and during a commit or a pull, lost answers, refusals, documents on demand.


`oracle/web_check.mjs` runs the module in Node and compares its pages and headers with `adzuki serve` on the oracle's ledgers, then sends both the same writes and compares the files, ends the module and reads again. In Chromium and WebKit (by hand with Playwright, not in CI): choosing a folder, editing an entry, adding a document, closing the browser, opening it again with the server gone, and downloading.

Static page links such as `/overview/` start the opening page on a fresh browser. The build marks each such page with its own destination. Only report filters follow the user into the ledger they choose. A link containing an entry number falls back to opening a ledger because the number may mean something different there.

With Playwright available, serve the build locally as above, then run `node oracle/browser_check.mjs chromium 5099` and `node oracle/browser_check.mjs webkit 5099`. Set `PLAYWRIGHT_PACKAGE` to the absolute path of an existing Playwright package and `BROWSER_PATH` to a matching executable if they are outside the default locations. The checks use isolated browser contexts and the bundled example. They cover a cold deep link, batch actions while scrolling, entry edits and undo, and offline download contents and failure feedback.
