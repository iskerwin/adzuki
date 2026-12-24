if vim.g.loaded_adzuki then
  return
end
vim.g.loaded_adzuki = true

vim.filetype.add({ extension = { beancount = 'beancount', bean = 'beancount', adzuki = 'beancount' } })

vim.lsp.enable('adzuki')

vim.api.nvim_create_user_command('AdzukiBuildParser', function()
  vim.notify('adzuki: built ' .. require('adzuki').build_parser())
end, { desc = 'Compile the Beancount tree-sitter grammar' })

vim.api.nvim_create_autocmd('FileType', {
  pattern = 'beancount',
  callback = function(ev)
    -- highlighting and folding from the grammar, once it is built
    if pcall(vim.treesitter.start, ev.buf, 'beancount') then
      vim.wo.foldmethod = 'expr'
      vim.wo.foldexpr = 'v:lua.vim.treesitter.foldexpr()'
      vim.wo.foldlevel = 99
    end
  end,
})
