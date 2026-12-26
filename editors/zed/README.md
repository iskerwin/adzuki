# adzuki for Zed

Install with `zed: install dev extension` and this folder (Zed builds it; Rust from rustup, or the
`wasm32-wasip2` target installed). `adzuki` must be on `PATH`. In Zed's settings:

```json
"lsp": { "adzuki": { "initialization_options": { "ledger": "/path/to/main.beancount" } } }
```

names the root ledger; without it the first file opened is the root. `lsp.adzuki.binary.path` names another
binary. Zed fetches the grammar from `extension.toml`'s repository at its `rev`, so that commit must be one Zed can
fetch.
