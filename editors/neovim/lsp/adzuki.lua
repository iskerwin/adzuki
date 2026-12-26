-- adzuki's language server, for `vim.lsp.enable('adzuki')` (Neovim 0.11 and later).
-- `vim.g.adzuki_ledger` names the root ledger; without it, the first file opened is the root.
return {
  cmd = { vim.g.adzuki_path or 'adzuki', 'lsp' },
  filetypes = { 'beancount' },
  root_markers = { '.git' },
  init_options = { ledger = vim.g.adzuki_ledger },
}
