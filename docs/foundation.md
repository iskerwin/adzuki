# Foundation (M2)

What every tool from M2 on is built on: the editor, `query` and `report`, Rava, import and Ledger X. Settled here because it is hard to change once tools depend on it.

## Measured

The real ledger (16 files, 8,798 directives), `time_load`, release build on an M-series Mac:

| Stage | Time |
|---|---|
| Parse (lex, parse, includes) | 20.0 ms |
| Booking and interpolation | 8.2 ms |
| Plugins and validation | 9.0 ms |
| Full load | 37.2 ms |

Parsing is more than half, and it depends on one file's text only; booking runs in date order. That decides the incremental design below.

## Layers

```
cli · lsp · rava · ffi · wasm
edit intents (add, change, move, rename)  ·  format  ·  diagnostics  ·  doctor
Db: files → parses (cached by content) → load (re-booked from the earliest changed date) → identity
text edits and span shifts
syntax (tokens, directive and posting spans) · engine (book, plugins, validate) · core
```

Each layer uses only those below it. The command line, the language server, Rava's server and the FFI are thin layers over the Rust library.

## Text edits

- `TextEdit { file, range: start..end (bytes), text }`; a set of edits to one file never overlaps, and is applied from the end backwards.
- Every change anything makes to a ledger is a list of `TextEdit`s: a fix, a format, an edit intent, an import. Nothing writes a file any other way, so every change can be shown as a diff before it is written, undone, and sent over the language server unchanged.
- `shift(span, edits)` moves a span through edits: a span before an edit is kept, one after it moves by the edit's growth, one an edit touches is gone. That is how entries keep their identity across edits (below).

## Syntax

The lossless layer is the token stream (every byte in exactly one token, trivia included) with each directive's and posting's span. That is enough for edits, formatting and the language server; no second syntax tree is built. The LALR parser stays as it is: it is what makes `.bean` files read exactly as Python reads them. The tree-sitter grammar for editors (M3) is separate and never used to read a ledger.

## Format

adzuki's own style, not a copy of `bean-format`:

- Only whitespace changes: the tokens before and after are the same, so the ledger reads the same; a test checks every file of the corpus loads equal before and after, under adzuki and under Python 3.2.3.
- Posting lines indented 2 spaces, their metadata 4, a transaction's metadata 2.
- Plain amounts (a number, then a currency) right-aligned so the number's last digit is at a column, 59 by default (what Ledger X writes), counted in UTF-16 units as Ledger X counts; at least 2 spaces after a posting's account, 1 after a `balance` or `price` head; one space before the currency and one after it. Expressions and amounts with a tolerance are left as written.
- No trailing whitespace; the file ends with one newline.
- Nothing is reordered, nothing added or removed: no blank lines inserted, postings stay in their order, comments stay where they are.
- Idempotent; formatting a range touches no byte outside it.
- Configured in `adzuki.toml` beside the main file (`[format] amount_column = 59`), or `--amount-column`.

Done when: idempotent on the corpus and on generated ledgers; loads equal before and after; the real ledger formats to an empty or near-empty diff.

Status (2026-11-30): `adzuki format` (crate `adzuki-edit`). `oracle/fmt_corpus.py`: 484 of 486 corpus ledgers load equal under Python after formatting (363 of them changed), 2 Python can't load; idempotent on all. A property test checks the meaning tokens and idempotence on generated text. The real ledger: postings already match; 113 `balance` and `price` lines move to the column; Python loads it equal.

## Edit intents

`add`, `change`, `delete`, `move` (to another file), `rename_account`, `rename_payee`: each takes the ledger and an intent and returns `TextEdit`s, written in the format above.

- A new entry goes in the file the ledger's layout says (by year, by account folder, as configured), in date order, after the entries of its day; a new file gets an `include` unless a wildcard already reads it.
- Postings of a new entry are ordered expenses, income and equity first, then money in, then money out (Ledger X's order). An existing entry's postings are never reordered.
- Strings are escaped as Beancount reads them.
- `adzuki add` builds an entry from arguments (or prompts), checks it with the engine and writes it.

Done when: for generated sequences of intents on generated ledgers, every byte outside the edited entries is unchanged, and loading the result equals loading the expected ledger.

Status (2026-11-30): `adzuki_edit::intent` has `render`, `insert_dated`, `delete`, `change`, `rename_account` (children too, realigned) and `rename_payee`; `adzuki add` places a transaction by date in the main file or `--file 'journals/{year}.bean'`, adds an `include` for a new file unless a wildcard reads it, and refuses (without `--force`) when the load through an in-memory `Overlay` has errors the ledger didn't. Property tests: generated adds land after every entry dated on or before them and change no other entry; deletes leave the rest and no double gap; strings read back. `move_to_date` moves an entry to its place by date (a property test: every entry kept, the moved one in date order, no double gap). Through the Db, `change_entry`, `delete_entry` and `move_entry` (to its date's place in the same file or another) name an entry by `EntryId`, and the entry keeps its id across the edit, before and after the next load. Without `--date`, `adzuki add` dates the entry today (local time).

## Db and identity

```
Db
  files: path → parse (Arc: text, tokens, entries as Arc<Directive>)    clean ones are not read again
  booked: the sorted entries, booking's output and errors, checkpoints   resumed from the last one before a change
  ids: EntryId → span                                                    shifted by edits
```

- `Db::set_file(path, text)` and `Db::apply(edits)` mark that file changed; the next `load()` reads only changed files. A file read from the source stays as read until `refresh(path)` or `refresh_all()` (an editor calls them from its file watcher); include globs are kept until then too, except that a file new to the Db makes them be matched again. An edit that leaves the bytes as they were changes nothing.
- A changed file is re-parsed from its last parse (`adzuki_syntax::splice`): only the entries between the dated lines around the change are parsed, the rest is kept or moved. It falls back to the whole file after any parse error, for a string left open, and in files with `option`, `include`, `plugin` or push/pop lines.
- Booking keeps a checkpoint (inventories, unheld lots, error count) at the first date boundary after every 256 entries, and re-books from the last checkpoint before the first entry that differs from the last load. It re-books everything when the options or any `open`'s booking method change. Plugins and validation re-run over everything.
- `EntryId` is assigned on first load and kept across edits by shifting spans, from the text the ids were last relative to (as set, as a refresh found it, or as last read): an entry the edit doesn't touch keeps its id; an entry it replaces gets a new one, unless the edit came from an intent that names the entry it changes. One id names one entry: a padding transaction shares its `pad`'s span and gets none. Ids are not written into files.

Target (the plan's M2 criterion): after a one-file edit to the real ledger, `load()` in under 10 ms, parse of that file, booking, plugins and validation included.

Status (2026-11-30): met. `examples/time_db.rs` on the real ledger (8,812 entries, M-series Mac), the result's drop included:

| Edit, in the file of the latest transaction | Parse | Book | Full |
|---|---|---|---|
| Amount of the latest transaction changed | 3.5 ms | 4.7 ms | 8.7 ms (p90 8.8) |
| Comment appended | 3.6 ms | 4.7 ms | 8.9 ms |
| Entry dated 2020 inserted mid-file | 3.9 ms | 15.2 ms | 19.7 ms |
| Nothing changed | | | 8.6 ms |

An early-dated edit re-books from its date, so it costs more. Most of a recheck is now fixed cost: the plugins and validation over every entry (about 4.5 ms), copying the booked entries into them and dropping the last result (about 3 ms, since `Parsed` owns its entries). Lower needs `pad`, `balance` and validation resumed from checkpoints too.

Checks: a property test (`tests/db_edits.rs`) edits generated ledgers at random: whole entries, bytes inside entries, several ranges in one `apply`, stray quotes, options, the booking method, includes, a wildcard include and files it finds later, the plugin list, files changed on disk then `refresh`ed, `refresh_all`ed or set, and `change_entry`, `delete_entry` and `move_entry` (same file and another), with some edits chained before a load; loads at mixed stages, checkpoints every 1–5 entries. Every `Db::load` equals a fresh `load` (entries, errors, options, files, tokens); one id names one entry and `locate` finds it; an entry no edit touched keeps its id; the entry an intent named keeps its id where the intent put it, and a deleted one is gone. It catches each of a stale parse, a wrong checkpoint, a wrong line shift, a missing pin, a glob not matched again, ids not shifted (or shifted twice) on refresh, a no-op edit dropping ids, one id on two entries and a date misread, each planted on purpose. It found the last five in the Db. A second one checks every splice against a full parse. The corpus diff at each stage, the fuzzers and the real ledger against Python are unchanged.

For the apps, the FFI's `LedgerDb` keeps a Db between changes (`set_file`, `refresh`, `refresh_all`, `load`, `load_packed`); a property test (`adzuki-ffi/tests/ledger_db.rs`) checks every load packs to the bytes of a fresh `load_packed`. What an app pays per reload is more than the engine's: `examples/time_ledger_db.rs` on the real ledger, after one amount changed, gives 9.7 ms for the reload, 15.4 ms with the conversion to the FFI's `Ledger` and 21.1 ms packed (a full packed load: 92 ms). Pre-release `v0.3.0-m2` carries it for Ledger X to measure on the iPhone. `load_delta(base)` sends a load as the change from the last one an app holds: each directive, as converted, equal to that load's directive with the same entry id (a plugin's, in the same place among those) goes as its index there, so the app decodes only the rest (`loadLedger(since:)` in Swift). The comparison is of converted directives because the engine's compare decimals by value (`001` and `1.0` are equal there but are written differently); the property test checks each delta applied to the load before equals a fresh `load`, with edits that change lengths, add lines and entries, and deltas asked against a load no longer held. On the real ledger after one amount changed: 18.2 ms and 3 KB, against 20.2 ms and 1.2 MB packed whole. Pre-release `v0.4.0-m2`. From `v0.5.0-m2` a directive is converted again only when it changed: equal to the last load's with decimals compared as written (`decimal::exactly`; a balance's difference can turn from `1` to `1.00` when an amount in another file is rewritten, its own text unchanged) and its places at the same lines. Real ledger, one amount changed: `load_delta` 15.1 ms (nothing changed: engine 9.1, as a delta 13.8). From `v0.6.0-m2` the booked entries go to the plugins shared (`Arc<Directive>`, copied only where a plugin changes one) and a Db keeps each transaction's balance check while it is the same entry under the same options: `load_delta` 8.8 ms after one amount changed (nothing changed: engine 5.0). What is left in the engine is spread over steps of 0.3–1.4 ms each, the largest the balance plugin's running inventory.

`load_snapshot(base)` gives what `load_delta` gives and, made in the same step, a `LedgerSnapshot`: that load for good, which no later `set_file` or load changes, so that a check before a save never shows on a page. It shares its entries and texts with the Db. `LedgerSnapshot.statement` is a report of `adzuki-view` (the income statement, the balance sheet, the trial balance): the numbers Rava shows, with their text; a ledger with unread files gives an error that names them, never totals. From Swift on an M-series Mac with the real ledger (9,105 directives): the load takes as long as before (17 ms), the first page 19 ms, another month 8 ms (p95 13). It adds 1.25 MB to the stripped smoke test on macOS arm64 (4.32 → 5.57).

`statement_by_currency` is the same report for a narrow page, which shows one currency at a time: its page has a place
for every currency an account holds, not the operating ones alone, and `trees` has the accounts once more for each. An
account whose parts come to nothing is there at zero, as is one only there for those under it. `AccountPage.trees` is the
same of the accounts under one. Rava's pages don't use them.

`overview(query, language, today)` is the overview of a month or a year, and `waiting(settings, language, today)` what
there is to do and to look at today. Both take the text of `ledger-x.json` with each call, so that a notice marked as
looked at shows without another load; an entry is named by its file and line.

`accounts` is every account by group with what it holds and a card's unpaid bill; `journal` the entries of a period and
a search; `calendar` a month's days; `account` one account with its figures, charts, subaccounts and entries, or its
changes or balances by interval. A journal is asked for in parts (`first`, `most`, from the newest or with `oldest` the
oldest), since an app shows a screen at a time and a whole ledger's entries would cost more to send than to find. An
entry has what it is (`kind`, `category`) rather than Rava's words for it.

This work stays on branch `m2` until the side-by-side run ends (2026-12-27), and lands on `main` after it.

## Diagnostics

Wrap Beancount's errors; never replace them.

- For `.bean` files the error's kind, file, line and English message stay exactly Beancount's: `dump`, the oracle and `check` output don't change.
- On top: a stable code (`E0101` style), the precise span (the account, the amount, not only the line), labels on related spans (the open of a closed account, the earlier duplicate), the message in English and Chinese from a catalog, and fixes as `TextEdit`s with a title (declare the commodity, open the account, add the missing amount, quote the string).
- `adzuki check` prints them like a compiler, with the source line and a caret; `--format beancount` prints Beancount's lines, `--format json` everything.

Status (2026-11-30): crate `adzuki-diag`. 46 rules give a code, Chinese text and the exact place; errors no rule covers get a code by kind and Beancount's text. Fixes: open an unknown account (in the file that holds the opens, dated at first use), declare a missing commodity (at its first use; `check_commodity` reports at no line, so the place is found from the entries), set a failed balance to the amount it has, delete an unused pad. Labels show where an account was opened and closed. `adzuki check` prints them like a compiler (`--lang zh|en`, default from `LANG`), `--format beancount` prints bean-check's lines unchanged, `--format json` everything, `--fix` applies the safe fixes (an open or commodity needed in several places is written once, on the earliest date). On the corpus: 706 errors, 701 with a rule, 465 with a fix, none crash.

## Doctor

`adzuki doctor` explains a ledger: `context FILE:LINE` (the balances before and after an entry), `linked`, `missing-open` (the opens to add, as fixes), `roundtrip`, `list-options`, `region` (balances between two lines). New ones as they prove useful.

Status (2026-11-30): `context`, `linked`, `missing-open`, `list-options`, `roundtrip` (formats every file in memory and compares the canonical dump), in `adzuki_diag::doctor` so the editor and Rava can use them. `oracle/doctor_context.py`: the balances before and after 30 sampled transactions of Beancount's example ledger equal `bean-doctor context`'s, lots included. `region START:END` (or `FILE:START:END`, lines inclusive, `--cost` to sum lots at cost; Python's `--conversion value`, at market prices, waits for the price table of M4) lists the transactions there and each account's total; `oracle/doctor_region.py`: 60 random regions of the example ledger give `bean-doctor region`'s transactions, totals and net income (adzuki prints totals exactly, Python at the currency's usual precision).

## Query layer

`adzuki-query`: what BQL (M4), the reports, Rava and the apps run on. A `Query` reads a `Source` (`postings`, `entries`, with beanquery's columns and types), filters, projects through typed `Expr`essions (columns, literals, functions, operators, aggregates), groups when anything aggregates, orders and limits. `Query::columns` types the result before it runs; `run` gives a `Table` of typed `Value`s (null, bool, int, decimal, string, date, amount, position, inventory, set). BQL will be a parser to this.

Status (2026-11-30): the interface is settled (0.1.0) with the postings and entries sources and a first set of functions (`units`, `cost`, `number`, `currency`, `year`, `month`, `day`, `parent`, `leaf`, `root`, `abs`, `length`) and aggregates (`count`, `sum`, `first`, `last`, `min`, `max`); the running `balance` column. Since M4a (query 0.4.0) the plans are compiled from BQL text (`compile`, then `exec`); `oracle/query_diff.py` runs `oracle/queries.bql` through beanquery and adzuki on Beancount's example ledger and compares column names, types, rows and errors.

## Interfaces

The five interfaces above (engine, identity, edit, diagnostics, query) are recorded in `docs/interfaces.toml` with a version and a hash of their public surface; `scripts/check-interfaces.py` fails CI when a surface changes without a new version (`--bump NAME VERSION`). The engine interface covers the data model too (`adzuki-core`'s `data.rs`, the loader's `Parsed` and `SourceFile`), every public item but identity's; engine is 0.4.0 (`Parsed::display`: each currency's fractional digits as Beancount's display context counts them; 0.3.0: entries shared as `Arc<Directive>` from the Db through the plugins, which copy only one they change; 0.2.0: shared texts and tokens, `refresh`), identity 0.2.0 (the id-keeping intents), edit 0.3.0 (`print`: entries as ledger text, as Beancount's printer writes them; 0.2.0: `move_to_date`, `place_dated`, `entry_text`), diagnostics 0.1.0, query 0.8.0 (`render::json` and `render::cell_text`: docs/query-formats.md; 0.7.0: `render::csv`: a result as beanquery's CSV; `render.rs` now part of the recorded surface; 0.6.0: `render`: a result as beanquery's text; `compile::Error` spans count characters, as beanquery's positions do, no longer bytes; 0.5.0: `Value::List` holds any values; 0.4.0: `compile` and `exec`: BQL text to a typed plan, run over a ledger; the old plan types removed; 0.3.0: `catalog`: beanquery's tables, functions and operators with all its types, equal to `oracle/query_catalog.py`; 0.2.0: `bql`, BQL read into a syntax tree with spans). A struct's private fields don't count, and the check against `main` recomputes `main`'s surfaces from its own files.

## Order

1. Text edits and span shifts.
2. `format`.
3. Edit intents and `add`.
4. `Db`: parse cache, checkpoints, identity.
5. Diagnostics.
6. `doctor`.

Each step lands with tests against the oracle or the invariants above. Until the side-by-side run with `bean-check` ends (2026-12-27) this work is on the `m2` branch: the ledger repo's CI builds `main`, and its evidence must be about the engine as it was.
