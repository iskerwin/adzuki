-- nvim --headless -u NONE -l test/smoke.lua: loads the plugin, builds the parser, opens a fictional ledger with
-- an unopened account, and waits for adzuki's diagnostic and the grammar's tree. Exits 1 if either doesn't come.
local plugin = vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':h:h')
vim.opt.runtimepath:prepend(plugin)
vim.cmd('filetype on')
vim.g.adzuki_path = assert(os.getenv('ADZUKI'), 'ADZUKI names the binary')
vim.cmd.runtime('plugin/adzuki.lua')
require('adzuki').build_parser()

local dir = vim.fn.tempname()
vim.fn.mkdir(dir, 'p')
local ledger = dir .. '/main.beancount'
vim.fn.writefile({
  '2024-01-01 open Assets:Cash',
  '2024-01-02 * "Lunch"',
  '  Expenses:Food  12 CNY',
  '  Assets:Cash',
}, ledger)
vim.cmd.edit(ledger)

local function fail(why)
  io.stderr:write('smoke: ' .. why .. '\n')
  os.exit(1)
end
if vim.bo.filetype ~= 'beancount' then
  fail('filetype is ' .. vim.bo.filetype)
end
if not vim.wait(20000, function()
  return #vim.diagnostic.get(0) > 0
end, 100) then
  fail('no diagnostic from adzuki')
end
local d = vim.diagnostic.get(0)[1]
local tree = vim.treesitter.get_parser(0, 'beancount'):parse()[1]
if tree:root():has_error() or tree:root():named_child(1):type() ~= 'transaction' then
  fail('the grammar read ' .. tree:root():sexpr())
end
io.stdout:write(('smoke: line %d: %s; tree-sitter: %s\n'):format(d.lnum + 1, d.message, tree:root():named_child(1):type()))
os.exit(0)
