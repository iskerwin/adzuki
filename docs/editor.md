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
| Unsaved text | `didOpen` and `didChange` set the file's text in the `Db` (`Db::set_file`); `didClose` and `didSave` go back to the file on disk. Every request answers from the next `load()`, which reloads only changed files |
| Partial ledgers | A file or include that can't be read is a diagnostic on its `include` line; while there is one, hovers and inlay balances say the ledger is incomplete instead of showing short totals (deviation 21) |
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
