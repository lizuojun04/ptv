lua local dir=vim.env.PTV_UI_DIR
vim.env.PTV_UI_DIR=nil
if vim.fn.has('nvim-0.9')==0 then return end
vim.api.nvim_create_autocmd('UIEnter',{once=true,nested=true,callback=function()
  local f=assert(io.open(dir..'/file','rb'))
  local name=f:read('*a')
  f:close()
  vim.fn.writefile({},dir..'/attached')
  vim.cmd('argedit '..vim.fn.fnameescape(name))
end})
if vim.fn.exists(':detach')==2 then
  vim.api.nvim_create_autocmd('VimLeavePre',{callback=function()
    if vim.v.dying==0 and vim.v.exiting==0 and #vim.api.nvim_list_uis()==1 then vim.cmd.detach() end
  end})
end
vim.fn.writefile({},dir..'/ready')
