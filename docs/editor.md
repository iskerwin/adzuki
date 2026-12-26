# Editor (M3)

`adzuki lsp` is a language server over stdio, a thin layer on the Rust library like the CLI: diagnostics and fixes
from `adzuki-diag`, edits as `TextEdit`s from `adzuki-edit`, balances from `adzuki-report` and `adzuki-query`, the
ledger held by the engine's `Db` with the editor's unsaved buffers as overlays. It never writes a file: every fix,
format and rename goes back to the editor as edits to apply.

## Decisions

| | Decision |
|---|---|
| Protocol library | `lsp-server` and `lsp-types` (rust-analyzer's, MIT or Apache-2.0): synchronous, a channel per direction, no async runtime; the engine is synchronous and fast enough that a request is answered on the main loop |
| Positions | Negotiated `positionEncoding`: UTF-8 when the client offers it, else UTF-16 (the protocol's default). adzuki's spans are bytes; conversion is per line, tested on Chinese text and on an emoji (a UTF-16 surrogate pair) |
| Unsaved text | `didOpen` and `didChange` set the file's text in the `Db` (`Db::set_file`); `didClose` goes back to the file on disk (`Db::unset_file`); a saved buffer reads as the disk does, so `didSave` changes nothing. Watched files that change on disk are read again (`Db::refresh`). Every request answers from the next `load()`, which reloads only changed files |
| Partial ledgers | A file or include that can't be read is a diagnostic on the name its `include` gives, and a plugin that can't be imported on its `plugin` directive's, in `adzuki check` too (`adzuki-diag` places them); while there is one, hovers and inlay balances say the ledger is incomplete instead of showing short totals (deviation 21) |
| Tree-sitter grammar | Written for adzuki from Beancount's documented grammar; a published grammar is used only under MIT or Apache-2.0, with its notice kept, never GPL |
| Extensions | VS Code, Zed and Neovim, each starting `adzuki lsp`; built and packaged in CI. Publishing them (marketplace tokens, registry pull requests) is Kerwin's |

## Steps

Each step has its own Done-when; together they are M3's, with Kerwin's acceptance last.

| Step | Scope | Done when |
|---|---|---|
| **M3a** | The server: initialize and shutdown, open/change/close, diagnostics, code actions from fixes, formatting | An in-process JSON-RPC harness drives the server. Every `adzuki-diag` code is listed by a test that needs a fixture reaching it, with its fix, through the server (a new code without one fails the test). Diagnostics equal `adzuki check --format json` on the fixtures, the oracle ledgers and the corpus; formatting equals `adzuki format`; positions are right in UTF-8 and UTF-16 on Chinese and emoji fixtures |
| **M3b** | Completion (accounts, payees, currencies, tags, links), hover with balances, go to an account's `open`, rename, running balances as inlay hints, folding, outline | Hover and inlay numbers equal `adzuki report balances` and `register` for the same day (both checked against Fava and beanquery); a rename reloads equal to the ledger renamed by hand, and leaves every other byte as it was; completion answers under 20 ms on a generated 100,000-entry fictional ledger in CI, and on the real ledger (read only; only the milliseconds are recorded) |
| **M3c** | Tree-sitter grammar; VS Code, Zed and Neovim extensions | The grammar parses the whole corpus with no `ERROR` or `MISSING` node wherever Beancount parses cleanly, its directives' kinds and spans equal adzuki's; each extension has a smoke test in CI that starts the server and receives a diagnostic |
| **Acceptance** | Daily use on the real ledger | Kerwin uses it on the real ledger and accepts it, as with Ledger X's phone acceptance |

## Progress

**M3a** (branch `m3a`): `adzuki lsp` (crate `adzuki-lsp`). `tests/server.rs` drives it message by message: encodings,
open/change/close, quick fixes, formatting, an unread include. `tests/codes.rs` opens `tests/codes/CODE.beancount`
for every code `adzuki_diag::codes()` lists, 66 fictional fixtures: the code is published, the diagnostics are
check's, and each fix comes back as a quick fix with its edits; a code without a fixture fails it. Four codes have
none: the fallbacks E0200, E0400 and E0600, which only a message no rule knows takes, and every booking, pad and
document message adzuki has today has a rule; `adzuki-diag` tests them with such a message. `oracle/lsp_diff.py`
compares the server's diagnostics with `adzuki check --format json` and its formatting with `adzuki format` on the
corpus, the generated cases, the oracle ledgers and the fixtures, in CI: 1,376 ledgers, all equal, none skipped. A code with a fix must have one, against a list kept in the test.

**M3b** (branch `m3b`):
- Completion of accounts (opened ones, by component prefixes: `Ex:Fo`), payees (most used first), currencies,
  tags and links, by what the text before the cursor is completing. A name written once and equal to what is being
  typed is that text, not offered; at most 200 names, marked incomplete when there are more.
- Hover on an account: its own balance in units at the end of the day of the entry under the cursor, as
  `report balances` shows it for the period that ends that day. Inlay hints: each posting's running balance in
  units, its account and those under it, as `report register --account` shows it at that row. Both say nothing
  but that the ledger is incomplete while a file is unread (deviation 21).
- Go to definition: an account's `open`, a currency's `commodity`. Rename: an account and those under it, in every
  file the ledger loads; only the accounts' bytes change (no re-alignment), so strings and comments that name it
  stay as they are.
- Folding: org-style `*` sections and each entry over several lines. Outline: the sections, nested by level.

- Typing: the server takes incremental changes and keeps each open document's text and line starts as they
  change. A change doesn't load the ledger. Completion answers at once from the text and the last load's names. The
  load and its diagnostics wait for 50 ms of quiet; a request that reads the ledger (hover, hints, definition,
  rename, code actions, folding) loads it first if it changed.

Evidence:
- `tests/balances.rs` compares every posting's hint with the register's typed rows, and each account's hover with
  the balances report on twelve days. It covers the oracle ledgers and code fixtures, and in CI the corpus, its
  examples and the generated cases: 14,932 hints and 27,761 hovers. A posting booked against several lots gets the
  balance after all of them; lots are kept and folded as the register folds them, so the scale matches
  (`lots-scale.beancount`).
- `tests/server.rs` drives each request.
- `oracle/lsp_bench.py` (in CI) times each keystroke on a generated 100,000-entry ledger, from the change (two
  incremental edits) to the completion's answer. The slowest was 4.6 ms here against a limit of 20 ms. On the real
  ledger (read only) it was 3.6 ms.

**M3c, the grammar** (branch `m3c-grammar`): `editors/tree-sitter-beancount`.
- Every token comes from `src/scanner.c`, a port of adzuki's lexer, which is Beancount's flex lexer: the same
  tokens at the same places, indents, org-style lines and error tokens included, whatever the parser expects.
  The rules follow `grammar/beancount.y`. The generated parser is committed, and CI regenerates it with
  tree-sitter-cli 0.27.2 and fails on any difference.
- Done-when evidence: `tests/corpus.rs` reads each ledger with the grammar and with adzuki's parser. It covers the
  oracle ledgers, the code fixtures, and in CI the corpus, its examples and the generated parse, full and plugin
  cases.
  - Wherever adzuki finds no lexer or syntax error, the tree has no `ERROR` or `MISSING` node. Locally that is
    1,311 corpus ledgers and the 2,000 cases of seeds 1 to 5.
  - Where no rule raised an error either, the entries are adzuki's, kind for kind and span for span (from the
    date to the last line's newline): 21,913 entries in the corpus.
  - The directives without a date (`option`, `include`, `plugin`, `pushtag` and the like) aren't entries in
    adzuki's output, so they are counted, not compared.
  - `tests/nodes.rs` checks that the grammar reads a ledger as its entries and fails on what Beancount rejects.
- The language is named `beancount`, like other Beancount grammars; an editor that also has one of those uses
  whichever it is configured with.

**M3c, Neovim** (branch `m3c-neovim`): `editors/neovim`, for Neovim 0.11 and later. It sets the filetype for
`.beancount`, `.bean` and `.adzuki`, starts `adzuki lsp` (`lsp/adzuki.lua`), and gives highlighting and folding from the grammar
once `:AdzukiBuildParser` compiles it. The smoke test runs in CI (`editors` job) with Neovim 0.12.6, headless: it
opens a fictional ledger with an unopened account and waits for the server's diagnostic and the grammar's tree. It
fails when the server doesn't start.

**M3c, VS Code** (branch `m3c-vscode`): `editors/vscode`, a plain-JavaScript client (vscode-languageclient 11.0.0)
and a small TextMate grammar for highlighting, since VS Code doesn't use tree-sitter. The smoke test runs VS Code
1.147.0 under `xvfb-run` in CI's `editors` job (`@vscode/test-electron`). It opens a fictional ledger with an
unopened account and waits for the server's diagnostic. It fails when the server doesn't start.

**M3c, Zed** (branch `m3c-zed`): `editors/zed`, which starts `adzuki lsp`, reads the root ledger from
`lsp.adzuki.initialization_options`, and takes the grammar from this repository (`path` in `extension.toml`).
- The Done-when's smoke test isn't met as written: Zed loads an extension only from its UI (`zed: install dev
  extension`) and has no headless mode. CI checks what Zed would load instead:
  - the extension builds for `wasm32-wasip2`, as Zed builds it;
  - the grammar at the commit `extension.toml` pins equals the grammar tested here;
  - Zed's queries compile against the grammar, and its highlights are the grammar's (`tests/nodes.rs`).
- Whether Zed starts the server and shows the diagnostic is checked by hand, in Zed.
