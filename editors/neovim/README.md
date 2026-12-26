# adzuki for Neovim

Neovim 0.11 or later. Add this folder to `runtimepath`, for example with lazy.nvim:

```lua
{ dir = '~/Developer/adzuki/editors/neovim' }
```

`adzuki` must be on `PATH` (or set `vim.g.adzuki_path`). `.beancount`, `.bean` and `.adzuki` files get the language server;
`vim.g.adzuki_ledger` names the root ledger, else the first file opened is the root. `:AdzukiBuildParser`
compiles the tree-sitter grammar for highlighting and folding (needs `cc`).
