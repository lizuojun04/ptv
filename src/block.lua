vim.o.termguicolors = true
vim.o.laststatus = 0
vim.o.showmode = false
vim.o.showcmd = false
vim.o.ruler = false
vim.o.timeoutlen = 260
vim.o.mouse = ''
vim.o.modeline = false
vim.o.swapfile = false
vim.o.undofile = false
vim.o.backspace = 'indent,eol,start'
vim.o.fillchars = 'eob: '
vim.o.tabstop = 4
vim.o.shiftwidth = 4
vim.o.expandtab = true
vim.o.ignorecase = true
vim.o.smartcase = true
-- The initial buffer can still be re-read by startup after UI attach.
vim.cmd('enew!')
local initial_lines, initial_epoch, initial_syntax, theme = ...
local b = vim.api.nvim_get_current_buf()
vim.bo[b].buftype = "acwrite"
vim.bo[b].bufhidden = "wipe"
vim.api.nvim_buf_set_name(b,"ptv://block.md")
vim.cmd(theme)
-- A paste or a fast key repeat can cross the editor boundary before the
-- parent consumes the previous RPC. Never submit that buffer a second time.
local closed = false
local function submit(leave, action)
  if closed then
    vim.rpcnotify(1, 'ptv.read')
    return
  end
  closed = leave
  local failure = vim.rpcrequest(1, 'ptv.edit', vim.api.nvim_buf_get_lines(b,0,-1,false), leave, action or '')
  if failure then
    closed = false
    if not leave then error(failure) end
    return
  end
  vim.bo[b].modified = false
end
-- Buffer-local mappings use the RPC-era API shared with Ubuntu 22.04.
function _G.ptv_write()
  local name = vim.fn.expand('<afile>')
  if name == vim.api.nvim_buf_get_name(b) then
    submit(false)
  else
    if vim.fn.writefile(vim.api.nvim_buf_get_lines(b, 0, -1, false), name) ~= 0 then
      error('Could not write block')
    end
  end
end
function _G.ptv_yank()
  local event = vim.v.event
  if event.operator == 'y' then
    vim.rpcnotify(1, 'ptv.yank', table.concat(event.regcontents, '\n') .. (event.regtype == 'V' and '\n' or ''))
  end
end
function _G.ptv_leave(action)
  vim.cmd('stopinsert')
  submit(true, action)
end
vim.cmd([[
  autocmd BufWriteCmd <buffer> lua ptv_write()
  autocmd TextYankPost <buffer> lua ptv_yank()
]])
local function map(modes, key, rhs)
  for mode in modes:gmatch('.') do
    vim.api.nvim_buf_set_keymap(b, mode, key, rhs, {noremap=true, silent=true})
  end
end
map('n', '<Esc>', '<Cmd>lua ptv_leave()<CR>')
for _,action in ipairs({'h','j','k','l','editor'}) do
  local key = action == 'editor' and '<C-e>' or '<M-'..action..'>'
  map('inx', key, "<Cmd>lua ptv_leave('"..action.."')<CR>")
end
map('n', 'q', '<Cmd>lua ptv_leave()<CR>')

-- A burst can contain both keys before the line or cursor is updated.
-- Observe the input stream, not the text before the cursor.
local clock = (vim.uv or vim.loop).hrtime
local ns = vim.api.nvim_create_namespace("ptv.chord")
vim.on_key(function(key)
  _G.ptv_j = key == 'j' and vim.fn.mode() == 'i' and clock() or nil
end, ns)
local escape = vim.api.nvim_replace_termcodes('<BS><Esc>',true,false,true)
function _G.ptv_k()
  local j = _G.ptv_j
  _G.ptv_j = nil
  if j and clock() - j <= 260000000 then return escape end
  return 'k'
end
vim.api.nvim_buf_set_keymap(b, 'i', 'k', 'v:lua.ptv_k()', {noremap=true,expr=true})
-- Reuse the syntax engine, but never let undo reach another block.
function _G.ptv_open(lines, epoch, syntax)
  if vim.fn.mode() ~= 'n' then vim.cmd('silent! normal! '..string.char(27)) end
  closed = false
  _G.ptv_j = nil
  if vim.bo[b].filetype ~= syntax then vim.bo[b].filetype = syntax end
  vim.bo[b].undolevels = -1
  vim.api.nvim_buf_set_lines(b,0,-1,false,lines)
  vim.bo[b].undolevels = 1000
  vim.bo[b].modified = false
  vim.cmd('delmarks!')
  vim.api.nvim_win_set_cursor(0,{1,0})
  vim.cmd('redraw')
  vim.rpcnotify(1, 'ptv.ready', epoch)
end
ptv_open(initial_lines, initial_epoch, initial_syntax)
