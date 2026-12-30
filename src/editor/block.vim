set nocompatible nomodeline noswapfile noundofile nobackup nowritebackup
set laststatus=0 noshowmode noshowcmd noruler shortmess+=I
set backspace=indent,eol,start expandtab tabstop=4 shiftwidth=4
set mouse= ignorecase smartcase ttimeout ttimeoutlen=15 timeoutlen=260
set encoding=utf-8 background=dark termguicolors
set t_RV= t_u7= t_RB= t_RF= t_RC=
let &fillchars="eob: "
syntax enable
execute "silent file " . fnameescape($PTV_BLOCK_DIR . "/block.md")
setlocal buftype=acwrite bufhidden=wipe filetype=markdown
highlight Normal guifg=#cddae4 guibg=NONE
highlight Visual guibg=#375878
let s:dir = $PTV_BLOCK_DIR
let s:epoch = 0
let s:closed = 1
function! s:emit(event) abort
  call writefile([json_encode(a:event)], s:dir.'/events', 'a')
endfunction
function! s:load() abort
  let s:epoch += 1
  let path = s:dir.'/'.s:epoch
  let lines = readfile(path, 'b')
  call delete(path)
  setlocal undolevels=-1
  silent %delete _
  call setline(1, lines)
  setlocal undolevels=1000 nomodified
  delmarks!
  call cursor(1, 1)
  let s:closed = 0
  let s:last_j = []
  redraw!
  call s:emit(['ready',s:epoch])
endfunction
function! s:submit(leave, action) abort
  if s:closed
    call s:emit(['read'])
    return
  endif
  call s:emit(['save',a:leave,a:action,getline(1,'$')])
  if readfile(s:dir.'/reply', '', 1) !=# ['ok']
    if !a:leave
      throw 'Could not save block'
    endif
    return
  endif
  let s:closed = a:leave
  setlocal nomodified
endfunction
function! s:write(name) abort
  if a:name ==# expand('%:p')
    call s:submit(0,'')
  elseif writefile(getline(1,'$'),a:name) != 0
    throw 'Could not write block copy'
  endif
endfunction
function! s:yank() abort
  if v:event.operator ==# 'y'
    call s:emit(['yank',join(v:event.regcontents,"\n").(v:event.regtype ==# 'V' ? "\n" : '')])
  endif
endfunction
function! s:mode() abort
  let s:last_j = []
  let kind = mode()
  call s:emit(['mode', kind ==# 'i' ? 'insert' : kind ==# 'R' ? 'replace' : kind =~# "^[vV\<C-V>]" ? 'visual' : kind ==# 'c' ? 'cmdline' : 'normal'])
endfunction
function! s:j() abort
  let s:last_j = [reltime(), line('.'), col('.')]
endfunction
function! s:k() abort
  let prev = s:last_j
  let s:last_j = []
  return !empty(prev) && reltimefloat(reltime(prev[0])) <= 0.26 && line('.') == prev[1] && col('.') == prev[2] ? "\<BS>\<Esc>" : 'k'
endfunction
augroup ptv
  autocmd!
  autocmd VimEnter * call s:emit(['init'])
  autocmd BufWriteCmd <buffer> call s:write(expand('<afile>:p'))
  autocmd TextYankPost <buffer> call s:yank()
  autocmd ModeChanged * call s:mode()
augroup END
nnoremap <silent> <F12> <Cmd>call <SID>load()<CR>
" Vim 8.2 matches a literal Esc mapping before decoding cursor and function keys.
nnoremap <silent> <F10> <Cmd>call <SID>submit(1,'')<CR>
noremap! <F10> <Esc>
xnoremap <F10> <Esc>
onoremap <F10> <Esc>
nnoremap <silent> q <Cmd>call <SID>submit(1,'')<CR>
inoremap <silent> j j<Cmd>call <SID>j()<CR>
inoremap <expr> k <SID>k()
for s:key in ['h','j','k','l','e']
  let s:action = s:key ==# 'e' ? 'editor' : s:key
  for s:m in ['n','x','i']
    execute s:m.'noremap <silent> <F11>'.s:key.' '.(s:m ==# 'n' ? '' : '<Esc>').'<Cmd>call <SID>submit(1,"'.s:action.'")<CR>'
  endfor
endfor
