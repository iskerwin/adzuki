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

Status (2026-11-30): `adzuki_edit::intent` has `render`, `insert_dated`, `delete`, `change`, `rename_account` (children too, realigned) and `rename_payee`; `adzuki add` places a transaction by date in the main file or `--file 'journals/{year}.bean'`, adds an `include` for a new file unless a wildcard reads it, and refuses (without `--force`) when the load through an in-memory `Overlay` has errors the ledger didn't. Property tests: generated adds land after every entry dated on or before them and change no other entry; deletes leave the rest and no double gap; strings read back. Not yet: `move`, intents that name an entry by id (they wait for the Db), today as the default date.

## Db and identity

```
Db
  files: path → (text, content hash)
  parses: content hash → Parsed           (reused while the text is the same)
  load: entries, errors, balances          (rebuilt on change)
  ids: EntryId → span                      (shifted by edits)
```

- `Db::set_file(path, text)` and `Db::apply(edits)` invalidate that file's parse only; the next `load()` re-parses changed files and reuses the rest.
- Booking keeps checkpoints of inventories and balances by date. A change re-books from the earliest date it touches (plus the dates of any entry it removed); entries before it keep their booked form. Plugins and validation re-run over everything (linear, 9 ms on the real ledger).
- `EntryId` is assigned on first load and kept across edits by shifting spans: an entry the edit doesn't touch keeps its id; an entry it replaces gets a new one, unless the edit came from an intent that names the entry it changes. Ids are not written into files.

Target (the plan's M2 criterion): after a one-file edit to the real ledger, `load()` in under 10 ms, parse of that file, booking, plugins and validation included.

Status (2026-11-30): `adzuki_engine::Db` holds files in memory over any `FileSource` (`set_file`, `apply`), reuses the parse of every file whose text is unchanged (one file id per path for the Db's life), and gives each entry an `EntryId` kept across edits around it, including whole-buffer syncs (diffed by common prefix and suffix). Its result equals a fresh `load` (checked on the real ledger after an edit, `examples/time_db.rs`).

Measured on the real ledger: first load 78 ms (it keeps a copy of each parse), after a one-file change 29–33 ms, unchanged 25–27 ms. Not yet at the target. What remains, in order:
1. Directives shared, not cloned: the cached parses are copied into every load (about 6 ms); booking and the plugins take `Vec<Directive>` by value.
2. Booking from a checkpoint: snapshots of the booker's state (balances, unheld lots) every N entries; re-book from the last one before the first entry that differs. A change to an `open`'s booking method re-books everything.
3. Validation and the plugins per account where they allow it (9 ms now).

Profiled after a one-file change to the real ledger (2026-11-30): parse of the changed file 4.4 ms, copying the other parses about 3.2, sort 0.4, ids 0.6, booking 9.2, plugins 5.0 (`balance` 2.2, `pad` 1.6, `check_commodity` 0.9), validation 3.2; about 26 ms. Under 10 ms needs all of: re-parsing only the edited region, no copies (shared directives through booking and every op), booking, `pad` and `balance` resumed from date checkpoints, and validation within its 3 ms. An edit to an early date still re-books from there.

Each must keep `load`'s results byte for byte (the corpus diff and fuzzers), so they wait until the side-by-side run ends, and land on `main` after it.

## Diagnostics

Wrap Beancount's errors; never replace them.

- For `.bean` files the error's kind, file, line and English message stay exactly Beancount's: `dump`, the oracle and `check` output don't change.
- On top: a stable code (`E0101` style), the precise span (the account, the amount, not only the line), labels on related spans (the open of a closed account, the earlier duplicate), the message in English and Chinese from a catalog, and fixes as `TextEdit`s with a title (declare the commodity, open the account, add the missing amount, quote the string).
- `adzuki check` prints them like a compiler, with the source line and a caret; `--format beancount` prints Beancount's lines, `--format json` everything.

Status (2026-11-30): crate `adzuki-diag`. 46 rules give a code, Chinese text and the exact place; errors no rule covers get a code by kind and Beancount's text. Fixes: open an unknown account (in the file that holds the opens, dated at first use), declare a missing commodity (at its first use; `check_commodity` reports at no line, so the place is found from the entries), set a failed balance to the amount it has, delete an unused pad. Labels show where an account was opened and closed. `adzuki check` prints them like a compiler (`--lang zh|en`, default from `LANG`), `--format beancount` prints bean-check's lines unchanged, `--format json` everything, `--fix` applies the safe fixes (an open or commodity needed in several places is written once, on the earliest date). On the corpus: 706 errors, 701 with a rule, 465 with a fix, none crash.

## Doctor

`adzuki doctor` explains a ledger: `context FILE:LINE` (the balances before and after an entry), `linked`, `missing-open` (the opens to add, as fixes), `roundtrip`, `list-options`, `region` (balances between two lines). New ones as they prove useful.

Status (2026-11-30): `context`, `linked`, `missing-open`, `list-options`, `roundtrip` (formats every file in memory and compares the canonical dump), in `adzuki_diag::doctor` so the editor and Rava can use them. `oracle/doctor_context.py`: the balances before and after 30 sampled transactions of Beancount's example ledger equal `bean-doctor context`'s, lots included. `region` waits for the query layer (M4).

## Query layer

`adzuki-query`: what BQL (M4), the reports, Rava and the apps run on. A `Query` reads a `Source` (`postings`, `entries`, with beanquery's columns and types), filters, projects through typed `Expr`essions (columns, literals, functions, operators, aggregates), groups when anything aggregates, orders and limits. `Query::columns` types the result before it runs; `run` gives a `Table` of typed `Value`s (null, bool, int, decimal, string, date, amount, position, inventory, set). BQL will be a parser to this.

Status (2026-11-30): the interface is settled (0.1.0) with the postings and entries sources and a first set of functions (`units`, `cost`, `number`, `currency`, `year`, `month`, `day`, `parent`, `leaf`, `root`, `abs`, `length`) and aggregates (`count`, `sum`, `first`, `last`, `min`, `max`); the running `balance` column. `oracle/query_check.py`: 13 plans, each paired with its BQL, give beanquery 0.2.0's column names, types and rows on Beancount's example ledger and on the real ledger. The other tables (balances, prices, …), the remaining functions and the parser are M4.

## Interfaces

The five interfaces above (engine, identity, edit, diagnostics, query) are recorded in `docs/interfaces.toml` with a version and a hash of their public surface; `scripts/check-interfaces.py` fails CI when a surface changes without a new version (`--bump NAME VERSION`). All five are 0.1.0.

## Order

1. Text edits and span shifts.
2. `format`.
3. Edit intents and `add`.
4. `Db`: parse cache, checkpoints, identity.
5. Diagnostics.
6. `doctor`.

Each step lands with tests against the oracle or the invariants above. Until the side-by-side run with `bean-check` ends (2026-12-27) this work is on the `m2` branch: the ledger repo's CI builds `main`, and its evidence must be about the engine as it was.
