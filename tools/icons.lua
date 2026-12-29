vim.opt.rtp:prepend("ref-repos/nvim-web-devicons")
local dev = require("nvim-web-devicons")
dev.setup {variant="dark"}
local rows = {}
local function add(kind,key,v)
 table.insert(rows,table.concat({kind,key,v.icon,v.color},'\t'))
end
for key,v in pairs(dev.get_icons_by_filename()) do add('file',key,v) end
for key,v in pairs(dev.get_icons_by_extension()) do add('ext',key,v) end
add('file','',dev.get_default_icon())
table.sort(rows)
vim.fn.writefile(rows,'assets/icons.tsv')
