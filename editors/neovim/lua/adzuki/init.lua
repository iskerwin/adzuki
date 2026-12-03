local M = {}

local root = vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':h:h:h')

--- Compiles the tree-sitter grammar (editors/tree-sitter-beancount) into this plugin's `parser/beancount.so`,
--- where Neovim finds it, with the C compiler `cc`.
function M.build_parser()
  local src = vim.fs.joinpath(root, '..', 'tree-sitter-beancount', 'src')
  local out = vim.fs.joinpath(root, 'parser', 'beancount.so')
  vim.fn.mkdir(vim.fs.dirname(out), 'p')
  local r = vim
    .system({
      'cc', '-shared', '-fPIC', '-O2', '-std=c11', '-I', src,
      vim.fs.joinpath(src, 'parser.c'), vim.fs.joinpath(src, 'scanner.c'), '-o', out,
    })
    :wait()
  if r.code ~= 0 then
    error('adzuki: building the parser failed: ' .. r.stderr)
  end
  return out
end

return M
