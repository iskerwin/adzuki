# adzuki for VS Code

Starts `adzuki lsp` for `.beancount` and `.bean` files, with basic highlighting. Settings: `adzuki.path` (the
binary, default `adzuki` on `PATH`) and `adzuki.ledger` (the root ledger; empty: the first file opened).

`npm test` downloads VS Code 1.147.0 and checks that the server's diagnostic arrives (`ADZUKI` names the binary;
`VSCODE_PATH` may name a VS Code already downloaded).
