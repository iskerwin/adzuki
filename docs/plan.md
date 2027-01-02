# Plan

adzuki is a new bookkeeping core and the tools and apps on it, fully compatible with Beancount. A `.bean` or `.beancount` file is read exactly as Python Beancount 3.2.3 reads it, and that is proved by diffing every result against Python; everything else — the engine's design, editing, diagnostics, plugins, import, the editor, the web interface Rava, Ledger X — is designed anew, for what a bookkeeping tool needs rather than as a copy of Beancount's internals.

## Why adzuki, not rustledger

rustledger already covers most of Beancount's commands. adzuki is worth building only if it is better as a foundation, on four counts:

- **Proved correct:** every Beancount-compatible result is diffed against Python Beancount (real ledger, fixtures, documentation examples, tens of thousands of generated ledgers), and every deliberate difference is listed. rustledger claims compatibility without saying how it is checked, and differed from Python on `cost()` and `convert()` when evaluated.
- **Open to embed:** Apache-2.0, so Ledger X, Rava and anyone else can link it; rustledger is GPL-3.0.
- **A core for apps, not only commands:** incremental, with a lossless editing API and diagnostics that carry fixes, so an editor, a web page and a phone app all give instant feedback and write without disturbing the text.
- **Extensible without Python:** plugins in sandboxed WASM, import and prices as rules; `.adzuki` files may use adzuki's extensions, `.bean` files stay strict Beancount.

Ideas taken from rustledger (never its code): WASM plugins, an agent/MCP interface, a desktop web app.

## Decisions

| Item | Choice |
|---|---|
| Language | Rust, Cargo workspace |
| License | Apache-2.0. Beancount (GPL-2.0) and rustledger (GPL-3.0) are reimplemented from behavior and documentation only; their code and test ledgers are never copied in |
| Reference | `beancount==3.2.3`, pinned in `oracle/uv.lock` |
| Scope | Every capability below, by milestone. Ledger X loads and checks through the core right after the foundation (M9a); its editing moves last (M9b) (reordered 2026-11-30) |
| Files | `.bean` and `.beancount`: Beancount's syntax, read exactly as Python 3.2.3 reads it. `.adzuki`: the same syntax plus adzuki's extensions, each one written down in `docs/extensions.md` before it is built; a ledger may mix both (decided 2026-11-29) |
| Web interface | Rava: adzuki's own, in Rust, in place of Fava; Fava's numbers for the same ledger are the reference for the pages they share (decided 2026-11-29) |
| Numbers | Decimal, never floating point, including across the FFI (decimal strings) |
| File access | `FileSource` trait; the app implements it, because includes are found while loading |
| Commands | adzuki's own, one command with subcommands: `adzuki check`, `query`, `report`, `format`, `doctor`, `lint`, `add`, `import`, `price`, `lsp`, `serve` (Rava) and so on. No `bean-*` names, not even as aliases; scripts and CI move to `adzuki …` (decided 2026-11-30) |
| Syntax tree | Lossless, with spans, from the first commit: formatting, LSP and Ledger X's edit round-trip need it |

## Capabilities

Everything a bookkeeping tool needs, each with the milestone that brings it; later ones may move, none is dropped. Milestones run in this order: M2, M9a, M4, M3, M6, M5, M7, M8, M9b (reordered 2026-11-30; the numbers are kept so earlier references stay valid).

| Area | What | When |
|---|---|---|
| Ledger | Parsing, booking (all of 3.2.3's methods), tolerances, validation, Beancount's plugins natively, multi-currency, lots and cost basis, prices | M1 (done) |
| Engine | Incremental: a change re-reads only its file and recomputes only what depends on it; stable entry identities across edits | M2 |
| Editing | Lossless edits (add, change, delete, move between files) as text edits; `format`; `add` from the command line; account and payee renames; undo through the edit log | M2 |
| Diagnostics | Every error with its span, an explanation and machine-applicable fixes, in English and Chinese; `doctor` | M2 |
| Editor | Language server (diagnostics, completion of accounts, payees, currencies and tags, hover with balances, go to an account's open, rename, code actions from fixes, formatting, running balances inline, folding, outline); a tree-sitter grammar; extensions for VS Code, Zed and Neovim | M3 |
| Query | The typed query layer's interface, settled and versioned | M2 |
| Query | BQL, as beanquery; typed results; text, CSV, JSON, Excel | M4 |
| Reports | Balances, trial balance, balance sheet, income statement, cash flow, journal and register, holdings, capital gains, returns, net worth over time, budgets against actuals, statistics; any period, any currency | M4 |
| Lint | Configurable rules beyond validation (naming, missing assertions, stale prices, unused accounts) | M4 |
| Rava | The web interface, Rust server and browser front end: every report, the query console, documents, a source editor on the language server, quick entry, import review; also as a desktop app | M5 |
| Import | Bank and card statements (CSV, Excel, OFX, QIF, camt.053, PDF), rules for payee and account, duplicate detection, matching transfers, review before writing | M6 |
| Reconcile | Statement balances against the ledger, suggested balance assertions, unmatched entries | M6 |
| Prices | Exchange rates, stocks, funds and crypto from configured sources, scheduled, cached | M6 |
| Planning | Recurring and scheduled transactions, subscriptions, budgets, forecasts, goals | M7 |
| Documents | Receipts and statements linked to entries, text extracted for search and import | M7 |
| History | Git-aware: history and blame of entries, a semantic diff (what changed in balances between two commits), backup | M7 |
| Extensibility | WASM plugins in any language, sandboxed; a versioned library API; an HTTP/JSON API | M8 |
| Interfaces | CLI, terminal app, agent/MCP, WASM in the browser, natural-language entry through an agent, checked by the engine before writing | M8 |
| Interop | hledger and ledger import, export to plain Beancount (an `.adzuki` file without its extensions), CSV and Excel | M8 (constraint below) |
| Apps | Ledger X loads and checks through the core (loading, booking, validation, error mapping); editing stays on LedgerKit | M9a |
| Apps | Ledger X edits through the core (incremental engine and edit API) on iOS and macOS | M9b |

`.adzuki` extensions are added sparingly: each is written into `docs/extensions.md` before it is built, with what `adzuki export` makes of it, so that a ledger can always be handed back to Beancount.

## Foundation

Hard to change later, so settled and versioned in M2 before the tools are built on them; Rava, the language server and import are not started before the first five below are settled:

- **Incremental database:** files, parses, the load and every report as derived queries, invalidated by what changed (in the manner of salsa).
- **Identity:** each entry keeps an id across edits and reloads, for editing, undo, sync and the apps' selections.
- **Edits:** one API turns an intent (add, change, move, rename) into text edits on the lossless tree, formatted as `format` would; nothing writes text any other way.
- **Diagnostics:** one model (code, severity, spans, message key, fixes as edits), localized through a message catalog.
- **Queries and reports:** one typed query layer under BQL, the reports, Rava and the apps.
- **Plugins:** a WASM component interface, versioned, sandboxed, with no file or network access (nothing grants any yet).
- **APIs:** the Rust library first; the CLI, the language server, Rava's server, the FFI and WASM are thin layers on it, each versioned.

## Milestones

| | Scope | Done when |
|---|---|---|
| **M0** | Oracle dumper and comparer, corpus, workspace, lossless lexer, include discovery, FFI stub, CI with an XCFramework build | Oracle dumps the real ledger; lexer round-trips every file with no error tokens; `adzuki files` equals Python's `include`; XCFramework builds on CI |
| **M1a** | `core` (Decimal, Amount, Cost, Position, Inventory, Directive), parser to a lossless tree, loader (options, pushtag/pushmeta, plugin declarations), sort | Parse-only dumps match Python's `parser.parse_file` on the corpus |
| **M1b** | Interpolation, tolerance inference, booking (the methods of 3.2.3: STRICT, STRICT_WITH_SIZE, NONE, FIFO, LIFO, HIFO; AVERAGE only reports that it is not supported, as 3.2.3 does), validation, native plugins starting with `check_commodity`, `adzuki check` and `adzuki dump` | Full dumps match on the whole corpus; errors match by type, file and line |
| **M1** | Validator ships | Runs beside `bean-check` in the ledger repo's CI for 4 weeks with zero differences; real ledger under 50 ms, 100k entries under 1 s; unsupported features (Python plugins) are refused, never skipped |
| **M2** | The foundation ([foundation.md](foundation.md)), settled and versioned: incremental engine, entry identity, one edit API, the diagnostics model, the typed query layer's interface; `adzuki format`, `adzuki add`, `adzuki doctor` | `format` is idempotent and changes only whitespace (every corpus file loads equal before and after, under adzuki and Python), and formats the real ledger to a near-empty diff; generated edit sequences leave every untouched byte as it was and reload equal to a fresh load; one changed file of the real ledger rechecks in under 10 ms; the five interfaces documented in foundation.md with a version, and CI fails on an unversioned change to them |
| **M9a** | Ledger X loads and checks through adzuki: loading, booking, validation, error mapping (PRs #225, #228, #229); editing stays on LedgerKit's path. First: Beancount 3.2.3's answers for the 8 open tests, the demo ledgers through adzuki, the decimal boundary (how the adapter turns decimal strings into LedgerKit's `Double` and back, its rounding written down, with a differential test) | Ledger X's everyday load goes through adzuki; its errors agree with `bean-check` on the fixtures and demo ledgers; the real ledger under 100 ms on the iPhone, measured; the decimal test passes on every fixture amount |
| **M4** | `adzuki query` (BQL), typed results, `adzuki report`, `adzuki lint` | Query results and errors equal beanquery's on the corpus and on generated queries; report numbers equal beanquery's and Fava's |
| **M3** | Editor: `adzuki lsp`, tree-sitter grammar, VS Code / Zed / Neovim extensions, on M2's diagnostics and edit API | Daily use on the real ledger; every diagnostic and fix of M2 reachable in the editor; completions under 20 ms |
| **M6** | `adzuki import` (CSV, OFX, QIF first, then camt.053 and PDF, all in this milestone), rules, duplicate detection, review before writing; reconcile; `adzuki price` | Replaces the importers and price fetching used today on the real ledger |
| **M5** ([rava.md](rava.md)) | Rava, assembled from what exists: report pages on M4, the source editor on the language server, quick entry on M2's edit API | Every page Fava has shows Fava's numbers for the same ledger; the real ledger's pages render in under 100 ms |
| **M7** | Planning, history, documents: steps M7a to M7c in `docs/planning.md` | Each step's own |
| **M8** | In five steps (split 2026-12-24): **M8a** the versioned API over HTTP and `adzuki mcp` for agents (docs/api.md); **M8b** `docs/extensions.md`, WASM plugins (in `.adzuki` files only; a build without them refuses such a ledger) and export to plain Beancount; **M8c** hledger and ledger import; **M8d** the terminal app; **M8e** WASM in the browser and natural-language entry | M8a: over HTTP and MCP every report and query says what the command says, and writes change nothing but what was asked for. M8b: a plugin that gives every entry back leaves the dump as it was, and those that add, replace, remove and report equal the same in Python; Beancount reads each export as the same entries and errors, or it is refused with nothing written; an endless, greedy, broken or asking plugin is an error and changes nothing. M8a and M8b done 2026-12-24, on local `m8b`. M8c: `docs/convert.md`; random journals in each dialect either become ledgers whose every transaction Beancount reads with the dates, amounts and worth hledger or ledger gives it, or are refused with the place and no file left; what differs in ledger's own test journals is listed with its reason. Done 2026-12-24, on local `m8c`. M8d: `docs/terminal.md`; the rows of its reports have the amounts of Rava's pages on every oracle ledger; no number is cut at any width; through a pseudo-terminal, what is confirmed is written once, a changed entry is never written over, and the terminal is left as it was after quitting, a signal, Ctrl+Z and a closed window. Done 2026-12-25, on local `m8d`. M8e: `docs/browser.md`; in a browser with no server every page is the one `adzuki serve` gives, but for what docs/browser.md names; what is written outlives the browser and comes out in the download; nothing is asked of another address. That part done 2026-12-25, on local `m8e`; natural-language entry waits for a decision, as `adzuki mcp --write` already lets an agent do it with the engine's checks |
| **M9b** | Ledger X edits through the core: its incremental engine and edit API, through UniFFI | LedgerKit tests and fixtures pass; `sameTxn` round-trip and 59-column formatting unchanged; real ledger under 100 ms on iPhone; under 5 MB per architecture |
| **Ledger X's features** | Decided 2026-12-27, in seven steps: **1** the shared settings (docs/shared.md), **2** accounts, cards and prices (docs/accounts.md), **3** subscriptions and budgets (docs/planning.md), **4** the journal's search and calendar (docs/search.md), **5** claims with their documents, petty cash and payslips (docs/daily.md), **6** the overview, the payees and candles (docs/insight.md), **7** the rest: columns of a CSV chosen on the page, documents taken away and back, amounts hidden, card faces. Left out: what only a phone can do (Face ID, card numbers in the keychain, reminders), and storage other than GitHub | Each step against an independent reading, in both browsers' engines at a phone's and a desk's width |
| **M10** ([daily.md](daily.md)) | What a day's bookkeeping on the Mac still needs beside Rava: sync, Ledger X's subscriptions, claims, people, many entries at once | Each step's own |

## Architecture

```
cli · lsp · rava (server, http api, mcp) · ffi (Swift) · wasm
query · report · edit · diag · import · price · plugin host        (M2 onward)
                 │  load(root, &dyn FileSource) -> Ledger
engine   parse each file, following its includes → sort → book → plugins → validate
syntax   lossless lexer and parser, spans
core     types and errors; no IO, no global state
```

| Crate | Holds |
|---|---|
| `adzuki-core` | Spans, line index, `Decimal`, paths, the ledger types (`data`) |
| `adzuki-syntax` | Lexer, options, parser (LALR tables generated by bison from `grammar/beancount.y`, see `scripts/gen-parser-tables.py`) |
| `adzuki-engine` | `FileSource`, loading (`load_parsed`), then booking and validation. `fs` feature (default) adds `FsSource` |
| `adzuki-view` | What pages say without how they look: figures, accounts and reports as data, for Rava's pages and native apps. No words of a page, addresses or styles; reads no file |
| `adzuki-tui` | The terminal app, over Rava's pages without their HTML (docs/terminal.md) |
| `adzuki-web` | Rava as a WASM module for a browser with no server (docs/browser.md) |
| `adzuki-plugins` | Runs WASM plugins (wasmtime, needs Rust 1.98); only `adzuki-cli` has it, so the FFI refuses them |
| `adzuki-cli` | The `adzuki` command |
| `adzuki-ffi` | UniFFI bindings, static library for the XCFramework |
| `uniffi-bindgen` | Generates the Swift bindings; separate so the app never links the generator |

## What is left

All that is planned is built. Open, each waiting for something outside this repository:

| | What | Waits for |
|---|---|---|
| M1 | The last ten days of the four weeks beside `bean-check` | GitHub Actions running again in the ledger's repository |
| M3 | Daily use, and a look by hand in Zed | Use |
| M6 | The switch of the price workflow; the banks' importers and PDF profiles | A change in the ledger's repository; real statements |
| M8e | A real phone, and a real commit to GitHub from the browser version | A try with a repository of its own |

Entering in natural language is not built in: an agent does it through `adzuki mcp --write` (docs/api.md), and the engine checks what it writes. Decided 2026-12-27.

## M0 status

| Item | State |
|---|---|
| Oracle dumper and comparer | Done. Real ledger (8,795 entries) and Beancount's 4 example ledgers dump; the comparer catches an altered number and an added error |
| Lossless lexer | Lossless: round-trips with no error tokens on the real ledger, both demo ledgers and the 4 examples; proptest on arbitrary input. Token kinds, lines and values equal `lex_iter`'s on all of the above, 482 docstring ledgers and 400 random files |
| Include discovery | Done. `adzuki files` equals Python's `include` on all of the above and on edge cases (indented include, trailing text, missing and duplicate includes, hidden files under a glob), messages included |
| FFI | Done for macOS. Swift implements `FileSource`, Rust calls back into it; `ledger_files` now parses and returns the entry count and structured errors; statically linked smoke binary is 1.2 MB stripped |
| XCFramework (iOS) | Script and CI job written; not built locally (Homebrew Rust has no iOS targets) |
| Corpus | Examples fetched at the pinned commit; 482 docstring ledgers extracted (`oracle/extract_corpus.py`). Still to do: Ledger X's fixtures |

## M1a status

| Item | State |
|---|---|
| Ledger types, `Decimal` | Done. `Decimal` matches Python's default context on 9,000 generated vectors; equality and hashing are numeric, as in Python |
| Parser | Done. bison's tables from our own productions-only grammar, checked identical to Beancount 3.2.3's (`gen-parser-tables.py --check`); the driver is bison's documented algorithm, so error recovery is the same by construction. Every action of `grammar.py` and `grammar.y` |
| Options | Done, all 35 with Python's converters, aliases, deprecations and type changes |
| Loader | Done. Includes come from parsed options (directive and `option "include"`), breadth-first; encrypted files refused; `operating_currency` gathered |
| `adzuki dump --stage parse` | Matches Python on the real ledger, both demo ledgers, the 4 examples, all 482 docstring ledgers and 7,000 fuzzed ledgers (`oracle/fuzz_parse.py`, biased to clustered errors and truncation). Ledgers where Python crashes are skipped as undefined (deviations 4 and 6) |
| Lossless tree | Partial: every file keeps its full token list and every directive and posting its span; a syntax tree for the formatter and LSP is not built yet |
| Position, Inventory | Moved to M1b, where booking needs them |

## M1b status

| Item | State |
|---|---|
| Position, Inventory | Done. Python's dict order: an update keeps its place, zero removes, a new lot appends |
| Booking, interpolation, tolerances | Done. `adzuki dump --stage book` matches Python on the real ledger, both demo ledgers, the 4 examples, the 482 docstring ledgers and 12,000 fuzzed ledgers (`oracle/fuzz_book.py`: every method, partial, ambiguous and impossible reductions, two commodities, cost and price forms, the tolerance options; every booking error is hit). Error messages are plain text, not Python’s embedded reprs; the diff does not compare messages |
| Documents, pad, balance; `check_commodity`; validation | Done. The plugin pipeline is Python's (documents, the user's plugins, pad, balance; re-sorted after each; a failing plugin keeps its input); validation is the basic set |
| `adzuki check`, `adzuki dump --stage full` | Done. Full dumps match Python on the real ledger, both demo ledgers, the 4 examples, 480 of the 482 docstring ledgers (the other 2 crash Python), 3,300 fuzzed ledgers (`oracle/fuzz_full.py`: pads on parents, failing and tolerant balances, closes, duplicates, documents found on disk, currency constraints, `check_commodity` configurations, `raw` mode) and 5,400 with plugins (`oracle/fuzz_plugins.py`: one to four of the 18, right and wrong configurations, every plugin error hit) |
| Beancount's other plugins | Done. All 18 of 3.2.3's plugins are native, `auto` and `pedantic` as their module lists |
| Speed | Real ledger (30k lines): `adzuki check` 50 ms end to end, a full load 36 ms in-process (`cargo run --release --example time_load`); 91k entries from `bean-example`: 0.44 s. Inventories over 16 lots are indexed by key; decimal arithmetic stays in `u128` unless it overflows |

## M1 status

| Item | State |
|---|---|
| Speed | Met: see M1b's speed row |
| Beside `bean-check` | Ran from 2026-11-29. The ledger repo's `bean-check.yml` has an `adzuki` job: it checks adzuki out (public, so with no key), builds it, and runs `oracle/diff_corpus.py --stage full` on the ledger. First run: 1 match, 0 differ. Green on every run from 2026-11-30 to 2026-12-17, the last one that started. On 2026-12-26 the same comparison, run by hand with M10: 1 match, 0 differ. M2 to M10 were merged to `main` that day (PR #34) |

## M2 status

Merged to `main` 2026-12-26 with M3 to M10 (PR #34); details in [foundation.md](foundation.md).

- Done: text edits and span shifts; `adzuki format`; edit intents and `adzuki add`; the `Db` (in-memory files, parse reuse, entry ids); diagnostics with fixes in `adzuki check` (`--lang`, `--format beancount|json`, `--fix`); `adzuki doctor` (`context`, `linked`, `missing-open`, `list-options`, `roundtrip`).
- Checked against Python: formatting keeps every corpus ledger loading equal; `doctor context` equals `bean-doctor context`; loading itself unchanged (corpus diff at every stage).
- Done since: the typed query layer's interface (`adzuki-query`, equal to beanquery 0.2.0 on 13 plans) and the five interfaces versioned in `docs/interfaces.toml`, checked in CI.
- Done since: the reload target. After an edit to the latest transaction the real ledger rechecks in 8.7 ms (median; was 26 ms), from region re-parse, cached reads, shared entries and booking resumed from date checkpoints, all checked against fresh loads by a property test. An early-dated edit re-books from its date (19.7 ms for one in 2020).
- Done since: `move` and intents that name an entry by id (`Db::change_entry`, `delete_entry`, `move_entry`; the entry keeps its id).
- Done since: `adzuki doctor region`, equal to `bean-doctor region` on 60 random regions (at market value waits for M4's price table); `adzuki add` dates an entry today when `--date` is left out; the Db gate covers `apply`, `refresh`, wildcard includes and the id intents, and found five id bugs, fixed. M2's Done-when is met.

## M9a / M9b (Ledger X) status

Started first, as M2, then put after the standalone tools on 2026-11-29: the work below stays on Ledger X's branches and PRs, which change nothing users see, and the switch waits until the core is complete (M9), when it moves to the incremental engine and edit API. Reordered 2026-11-30: loading and checking (M9a) come right after M2, using this work; editing (M9b) stays last. Decided 2026-11-29:

| Question | Choice |
|---|---|
| Numbers | LedgerKit keeps `Double`; its adapter converts adzuki's decimal strings at the boundary. Moving LedgerKit to Decimal is separate work, after M2 |
| Errors | adzuki decides what is an error, so the app agrees with `bean-check`; LedgerKit maps the errors it knows to its own localized messages and one-tap fixes, and shows Beancount's text for the rest |
| Rollout | Side by side first: LedgerKit loads as today, adzuki loads too, and tests compare the two on Ledger X's fixtures; the switch comes once they agree |
| Distribution | A `v*` tag makes a GitHub release carrying `AdzukiFFI.zip` (the XCFramework and `Sources/adzuki_ffi.swift`) and its SHA-256; Ledger X pins tag and checksum and fetches it with a read-only token |

| Item | State |
|---|---|
| FFI | `load(root, source) -> Ledger`: every directive after the full load, its source range and lines, decimal strings, metadata, options and errors. UniFFI's generated Swift reads that slowly (real ledger: 191 ms, 147 ms of it in Swift), so `loadLedger` in `apple/AdzukiPacked.swift` reads the same `Ledger` from `load_packed`'s bytes, each string written once: 52 ms on an M-series Mac, 40 ms of it the load itself. The smoke test checks the two are equal on every kind of directive |
| Size | The engine adds 2.75 MB to Ledger X's stripped iOS arm64 binary (preview 77.4 against 77.3: 13.51 → 16.27 MB; the IPA grows 1.22 MB), under the 5 MB limit. About 3.6 MB on a stripped macOS arm64 binary |
| Release | `.github/workflows/release.yml`; v0.1.0 (no packed reader), v0.2.0 |
| Ledger X | PR #220 (`adzuki-parity`): `tools/adzuki/Parity`, a separate Swift package that loads LedgerKit's fixtures with both and lists differences in final balances, failing balance assertions and error lines; pinned to v0.2.0 by `tools/adzuki/release.json`, run by the `Adzuki Parity` workflow. First run: 12 differences, all LedgerKit departing from Beancount (6 causes). Decided not to fix them in LedgerKit: the switch replaces its parsing, booking and validation. Measured on Kerwin's iPhone with the real ledger (2026-11-29, preview 77.4, branch `adzuki-measure`, not merged): both read 16 files and 8,798 directives with no errors; adzuki 54 ms from memory (median of 5), 112 ms on its first run from the app's cache, which also pays the first file reads; LedgerKit 156 ms. PR #225 (`adzuki-adapter`): `loadLedgerAdzuki` builds LedgerKit's `Ledger` from adzuki's full load; entries keep the text as written (LedgerKit's parser stays for drafts, `checkText` and `EntryLocator`; only a posting with a cost or price has its line read again). A field-by-field test on 6 fixture sets has no unlisted differences; the listed ones are Beancount's answers, each checked with 3.2.0. CI big ledger: adapter 2.56 s (adzuki 1.45 s, conversion about 1.1 s) against LedgerKit 5.95 s. All 622 LedgerKit tests through the adapter: 21 fail, none in editing round-trips; they are error mapping (next step), Beancount's verified answers, and two Ledger X bugs bean-check would also report (a duplicate include on save, an unescaped backslash). PR #228: errors in the app's words (`AdzukiErrors`, `Said`), the pre-save check reports other errors on a balance directive, attachments just written count as in the repository; with all tests through adzuki 8 fail, each an answer to take from Beancount 3.2.3. PR #229: the conversion about 20% faster (CI big ledger 0.70 → 0.56 s over adzuki). A switch branch (`adzuki-switch`, local only) was begun and stopped. Left for the switch: Beancount 3.2.3 answers for those 8 tests, the demo ledgers through adzuki, timing on the phone |

M9b, started 2026-12-25 (branch `m9b` from `m8e`, Ledger X `adzuki-edit`):

- **What moved:** the edits of Ledger X's queue, as `adzuki_edit::lines` (`edit_lines`, `count_account`, `count_payee` in the FFI, 0.7.0). They name what they change by its text and line, not by an entry's id, because the queue is kept on the phone and applied again to whatever another device has pushed; an undo or a new order of a day covers a stretch of lines, not one entry. So the entry edits of `intent.rs` don't fit, and the rules are the app's, to the byte.
- **What stays in LedgerKit:** drafts, `formatTxn`, `orderedPostings`, `sameTxn`, and which file an entry goes to.
- **The engine:** the everyday rebuild and the check before a save share one `LedgerDb`.
- **Checked here:** Ledger X's 16 frozen answers for these edits; the Swift smoke test; the library grows by 0.17 MB over v0.6.0-m2 (stripped, macOS arm64); the real ledger after one amount changed: `load_delta` 8.8 ms, as in v0.6.0-m2.
- **Against v0.6.0-m2**, which Ledger X was measured with: 526 ledgers (its fixtures, the oracle's, the corpus) load to the same entries, errors and options. 40,000 random edits and texts: none panics.
- **On the Mac** the edits go through adzuki, but each change still reads the folder whole, before and after: not in the criteria, left for later.
- **In Ledger X** (2026-12-25, v0.7.0-m9, preview 82.1): all 655 LedgerKit tests pass, with 20,000 random edits giving the same text as the code this replaces. One count differs, for an account with no name, which the app never asks for.
- **Size:** the stripped iOS arm64 binary is 16.71 MB, 0.35 MB more than build 82 (v0.2.0) and 3.2 MB more than before adzuki (preview 77.3), other changes to the app included: under the 5 MB limit.
- **Accepted** on the iPhone 2026-12-25 and merged into Ledger X's `main` (PR #242, with #231); its core and interface tests pass. Not measured: the time a save takes on the iPhone (the limit is 100 ms).

## M4 status

Started 2026-12-01, on branch `m4` (from `m2`). Three steps, each with its own Done-when; together they are M4's. Done 2026-12-03:

- M4a: the catalog equal to beanquery's registries; `queries.bql`, `periods.bql`, `parse_errors.bql` and `fuzz_query.py` equal in typed dumps, errors, text, CSV, JSON and Excel, in CI.
- M4b: every report of the scope equal to Fava's or beanquery's (and, for capital gains, cash flow and returns, to the formula over beanquery's queries) on the example ledger, the corpus, the oracle's ledgers and the generated ledgers, in CI.
- M4c: each lint rule's fixtures where it fires, where it doesn't and where configuration turns it off or on, in CI.

| Step | Scope | Done when |
|---|---|---|
| **M4a** | BQL in `adzuki-query`: beanquery 0.2.0's tables, columns, functions and operators; the statements (`SELECT … FROM … WHERE … GROUP BY … ORDER BY … LIMIT`, `PIVOT BY`, `BALANCES`, `JOURNAL`, `PRINT`, `FROM` with `OPEN ON` / `CLOSE ON` / `CLEAR`, `#table`); `adzuki query` with text, CSV, JSON and Excel output | adzuki's catalog equals `oracle/query_catalog.py`'s dump of beanquery's own registries; `oracle/fuzz_query.py` (valid and invalid queries generated from that catalog) gives equal typed dumps (column names, types, rows) and equal errors (kind and position; message differences listed in deviations.md) on the corpus ledgers; the text output equals beanquery's printed output |
| **M4b** | `adzuki report`: balances, trial balance, balance sheet, income statement, cash flow, journal and register, holdings, capital gains, returns, net worth over time, budgets against actuals, statistics; any period, any currency | Each report's numbers equal Fava's (pinned in `oracle/`, read through its Python API) or beanquery's for the same ledger, on Beancount's example ledger and generated ledgers |
| **M4c** | `adzuki lint`: configurable rules beyond validation (naming, missing assertions, stale prices, unused accounts) | Each rule has a fixture where it fires and one where it does not; rules are off or on by configuration |

Progress (M4a):
- Catalog equal: `adzuki query --catalog` equals beanquery's own registries — 10 tables, 116 function and 91 operator signatures, every type by beanquery's name — checked in CI by `oracle/query_catalog.py --check`. Evaluation of the signatures past the first set is next (the compiler).
- Compiler and executor: `adzuki query LEDGER QUERY` and `--dump`; SELECT over all ten tables, subqueries, attributes, metadata, aggregates with implicit grouping, DISTINCT, ORDER BY, LIMIT, PIVOT BY, prices (`value`, `convert`, `getprice`). `oracle/queries.bql` (157 queries) equal to beanquery on Beancount's example ledger in CI (`oracle/query_diff.py`). Next: see below.
- BALANCES, JOURNAL, PRINT, and FROM's OPEN ON / CLOSE ON / CLEAR (the period summarized as Beancount does: transfers, conversions, opening balances). `oracle/queries.bql` (177 queries, example ledger) and `oracle/periods.bql` (19, on the fictional `oracle/ledgers/periods.beancount`) equal in CI. 
- Equal on generated queries: `oracle/fuzz_query.py` (valid and broken queries from the catalog, both ledgers, seed 1 in CI; seeds 1–11 run clean) and `oracle/parse_errors.bql` (2,000 queries broken at every token by `oracle/parse_errors.py`) give equal typed dumps and equal errors — kind, position and message — in CI (`query_diff.py --messages`). The reader puts a syntax error where beanquery's PEG does (its furthest failure); beanquery's language in full: literal lists, `ANY`/`ALL`, subqueries as values, `#`, quoted names. Deviations 13–18 in deviations.md.
- Text output: `adzuki query` prints a result as beanquery's shell does (`render_text` with its defaults; nothing for no rows), byte for byte, with each currency's precision from the ledger as Beancount's display context counts it (`display` in the dump, equal on the whole corpus). `query_diff.py --text` and `fuzz_query.py` compare it on every query file and on `oracle/ledgers/render.beancount` (precision options, costs with dates and labels, many commodities, non-ASCII text) in CI, and on `parse_errors.bql` (now 3,000 queries, non-ASCII mutations among them); error positions count characters, as beanquery's do, and `repr()` escapes what Python's `isprintable` rejects (`oracle/gen_printable.py` writes the table, CI checks it). Results with an `id` column are not compared, and set order is sorted on both sides (deviation 16). Only successful output is compared: in batch mode beanquery reports an error as a Python traceback. PRINT writes entries as Beancount's printer does (`adzuki_edit::print`; numbers at their own precision, thousands commas with `render_commas`, as beanquery's PRINT asks): `oracle/print_corpus.py` compares it on every corpus ledger (484 of 486 equal; Beancount fails on the other 2) and on the oracle's ledgers, `oracle/ledgers/print.beancount` among them (commas, every metadata type, flags, escapes, costs, custom values, non-ASCII accounts), in CI; entries a plugin inserts from a set are compared as a multiset (deviation 12). CSV (`adzuki query --format csv`) is beanquery's `render_csv`: the same cells, list items joined by commas, not padded to the column, quoted as Python's `csv.writer` quotes, `\r\n` line ends, the header also for no rows; every query file, `fuzz_query.py` and the commas ledger compare it byte for byte alongside the text, in CI. JSON (`--format json`) and Excel (`--format xlsx --output FILE`) are adzuki's own, defined in docs/query-formats.md: JSON keeps every value typed and every digit (decimals as exact JSON numbers); Excel writes numbers, amounts, dates and booleans as typed cells. Both are checked against beanquery's values: `query_diff.py --text` and `fuzz_query.py` read the JSON back into Python's objects and compare them as beanquery's own; `oracle/xlsx_diff.py` reads each workbook with openpyxl and checks every cell's kind, value and format (queries, periods, render and commas files, in CI). The compiler has unit tests of its own (`adzuki-query/src/compile_tests.rs`, no ledger, no Python): the source and period a plan reads, implicit and explicit grouping, ORDER BY by index, name or a hidden target, DISTINCT, LIMIT, PIVOT, column names and types, and errors with their kinds, character positions and beanquery's messages.

Progress (M4b; definitions in docs/reports.md):
- Trial balance, balances, balance sheet, income statement, an account's journal, net worth over time, interval totals, budgets, statistics, holdings, register, capital gains, cash flow and returns (`adzuki report trial-balance|balances|balance-sheet|income-statement|journal|net-worth|interval-totals|budgets|statistics|holdings|register|capital-gains|cash-flow|returns`; the last three as Kerwin defined them on 2026-12-03, each with beanquery's queries and a formula in Python as its oracle, intervals as Fava's; the balance sheet closes the period into Equity as Fava's `cap`, the income statement adds Fava's net profit). The trial balance is the template for the other reports, in the new `adzuki-report` crate: Fava's time filter syntax (absolute, ranges, fiscal years with Fava's `fiscal-year-end` option, and the relative forms around `--today`), the period's entries as Beancount's `clamp_opt`, Fava's tree, price map and conversions (at cost, at value, units, currency lists), every number as Fava's. `oracle/report_diff.py` compares each random period's range with Fava's `parse_date` and each report with Fava's (its serialised trees, with costs under `at_value`), number by number as text, the relative periods around the date of a random entry: equal on Beancount's example ledger, the corpus, the oracle's ledgers and every ledger `fuzz_full.py` and `fuzz_plugins.py` generate (seed 1, `--save`): 1,307 ledgers and 48,353 cases (3 undefined: Beancount or Fava fails on them), in CI; the oracle job takes about 22 minutes since the queries the last reports add (11 before). Balances are summed in Python's dict order, since 28-digit rounding shows the order in the last digit. Fava 1.31 is pinned in `oracle/`.

Progress (M4c; definitions in docs/lint.md):
- `adzuki lint LEDGER [--today DATE] [--format text|json]` in `adzuki-diag` (`lint` interface): L001 `account-names` (off until given a pattern), L002 `balance-assertions` (an Assets or Liabilities account with postings is asserted at least once, or within N days of its last posting), L003 `stale-prices` (a commodity held on `--today`, not an operating currency, priced within N days, 30 by default), L004 `unused-accounts` (open, not closed, named by no entry). Each is turned on, off or given its parameter by `custom "adzuki-lint" "RULE" "VALUE"` in the ledger; an option it can't read is itself a finding (L000). Each rule has unit tests where it fires, where it doesn't, and where the configuration turns it off (or, for L001, on). Findings exit 1; lint never changes `check`, and refuses a ledger not read in full (deviation 21, `tests/incomplete_ledger.rs`).

beanquery is GPL-2.0: it is the reference by behavior and documentation only; its code and test inputs are never copied in (test inputs, if used, are fetched at test time like Beancount's).

## Testing

- **Differential:** `oracle/dump.py` and `adzuki dump` emit the same format ([dump-format.md](dump-format.md)); `oracle/compare.py` reports differences. Deliberate ones are listed in [deviations.md](deviations.md).
- **Corpus:** Ledger X's fixtures (MIT); Beancount's own test inputs, fetched at a pinned commit into a cache at test time and never vendored; the real ledger, local only; generated ledgers (proptest).
- **Properties:** the lexer is lossless on any input (proptest); the parser, booking and the whole load are fuzzed against Python (`oracle/fuzz_parse.py`, `oracle/fuzz_book.py`, `oracle/fuzz_full.py`, `oracle/fuzz_plugins.py`).
- **Parser tables:** `uv run --no-project scripts/gen-parser-tables.py --check` regenerates `tables.rs` with bison ≥ 3.8 and checks the automaton against Beancount's grammar.
- **Apple:** CI builds the XCFramework on macOS and runs a Swift smoke test against it.

## Not planned

Running Python plugins (refused with an error; Beancount's own are native, others can be rewritten as WASM plugins), encrypted includes, Beancount v2 syntax quirks Python 3.2.3 rejects.

## Changelog

- 2026-11-30 — M2 `format`: acceptance changed from byte-for-byte agreement with bean-format to adzuki's own style (59-column alignment, whitespace-only changes). New acceptance: formatting must preserve the Python load result and be idempotent. Corpus: 484/486 pass; the other 2 cannot be loaded by Python itself. Rationale: own style matches Ledger X's 59-column convention.
