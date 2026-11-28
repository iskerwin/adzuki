# Plan

adzuki is a Beancount engine in Rust. One core serves the command line, Ledger X on iOS and macOS, and later Python (Fava) and WASM. Python Beancount 3.2.3 is the specification: every result is diffed against it.

## Decisions

| Item | Choice |
|---|---|
| Language | Rust, Cargo workspace |
| License | Apache-2.0. Beancount (GPL-2.0) and rustledger (GPL-3.0) are reimplemented from behavior and documentation only; their code and test ledgers are never copied in |
| Reference | `beancount==3.2.3`, pinned in `oracle/uv.lock` |
| Apps | Ledger X on iOS and macOS through UniFFI and an XCFramework (M2 is in scope) |
| Numbers | Decimal, never floating point, including across the FFI (decimal strings) |
| File access | `FileSource` trait; the app implements it, because includes are found while loading |
| Syntax tree | Lossless, with spans, from the first commit: formatting, LSP and Ledger X's edit round-trip need it |

## Milestones

| | Scope | Done when |
|---|---|---|
| **M0** | Oracle dumper and comparer, corpus, workspace, lossless lexer, include discovery, FFI stub, CI with an XCFramework build | Oracle dumps the real ledger; lexer round-trips every file with no error tokens; `adzuki files` equals Python's `include`; XCFramework builds on CI |
| **M1a** | `core` (Decimal, Amount, Cost, Position, Inventory, Directive), parser to a lossless tree, loader (options, pushtag/pushmeta, plugin declarations), sort | Parse-only dumps match Python's `parser.parse_file` on the corpus |
| **M1b** | Interpolation, tolerance inference, booking (all seven of 3.2.3: STRICT, STRICT_WITH_SIZE, NONE, AVERAGE, FIFO, LIFO, HIFO), validation, native plugins starting with `check_commodity`, `adzuki check` and `adzuki dump` | Full dumps match on the whole corpus; errors match by type, file and line |
| **M1** | Validator ships | Runs beside `bean-check` in the ledger repo's CI for 4 weeks with zero differences; real ledger under 50 ms, 100k entries under 1 s; unsupported features (Python plugins) are refused, never skipped |
| **M2** | Ledger X uses adzuki for parsing, booking and validation on iOS and macOS | LedgerKit tests and fixtures pass; `sameTxn` round-trip and 59-column formatting unchanged; real ledger loads under 100 ms on iPhone; XCFramework under 5 MB per slice |
| **M3** | BQL, Python bindings (PyO3) for Fava, WASM | bean-query results and Fava's test suite pass on adzuki |

## Architecture

```
cli · ffi (Swift) · py (later) · wasm (later)
                 │  load(root, &dyn FileSource) -> Ledger
engine   discover → parse → sort → book → plugins → validate
syntax   lossless lexer and parser, spans
core     types and errors; no IO, no global state
```

| Crate | Holds |
|---|---|
| `adzuki-core` | Spans, line index; from M1a the ledger types |
| `adzuki-syntax` | Lexer, parser, lossless tree |
| `adzuki-engine` | `FileSource`, include discovery, then booking and validation. `fs` feature (default) adds `FsSource` |
| `adzuki-cli` | The `adzuki` command |
| `adzuki-ffi` | UniFFI bindings, static library for the XCFramework |
| `uniffi-bindgen` | Generates the Swift bindings; separate so the app never links the generator |

## M0 status

| Item | State |
|---|---|
| Oracle dumper and comparer | Done. Real ledger (8,795 entries) and Beancount's 4 example ledgers dump; the comparer catches an altered number and an added error |
| Lossless lexer | Lossless: round-trips with no error tokens on the real ledger, both demo ledgers and the 4 examples; proptest on arbitrary input. Token kinds are **not yet verified**: M1a diffs them against `beancount.parser.lexer.lex_iter` |
| Include discovery | Done. `adzuki files` equals Python's `include` on all of the above and on edge cases (indented include, trailing text, missing and duplicate includes, hidden files under a glob), messages included |
| FFI | Done for macOS. Swift implements `FileSource`, Rust calls back into it; statically linked smoke binary is 1.2 MB stripped |
| XCFramework (iOS) | Script and CI job written; not built locally (Homebrew Rust has no iOS targets) |
| Corpus | Examples fetched at the pinned commit. Still to do: extract Beancount's docstring ledgers, add Ledger X's fixtures |

## Testing

- **Differential:** `oracle/dump.py` and `adzuki dump` emit the same format ([dump-format.md](dump-format.md)); `oracle/compare.py` reports differences. Deliberate ones are listed in [deviations.md](deviations.md).
- **Corpus:** Ledger X's fixtures (MIT); Beancount's own test inputs, fetched at a pinned commit into a cache at test time and never vendored; the real ledger, local only; generated ledgers (proptest).
- **Properties:** the lexer and parser are lossless on any input; fuzzing on the parser.
- **Apple:** CI builds the XCFramework on macOS and runs a Swift smoke test against it.

## Not planned

Python plugins (refused with an error; common ones get native versions), encrypted includes, Beancount v2 syntax quirks Python 3.2.3 rejects.
