let g:markdown_fenced_languages = [
      \ 'python', 'py=python', 'sh', 'bash=sh', 'rust', 'rs=rust', 'c', 'cpp', 'go',
      \ 'javascript', 'js=javascript', 'typescript', 'ts=typescript',
      \ 'json', 'yaml', 'yml=yaml', 'toml', 'lua']
call filter(g:markdown_fenced_languages, 'filereadable($VIMRUNTIME."/syntax/".matchstr(v:val, "[^=]*$").".vim")')
syntax enable
" Setting the filetype again reloads every fenced language for block.md.
if &l:syntax !=# 'markdown'
  setlocal filetype=markdown
endif
setlocal conceallevel=0

highlight Normal guifg=#cddae4 guibg=NONE gui=NONE
highlight Visual guibg=#375878 gui=NONE
highlight Comment guifg=#7995ab gui=italic
highlight Constant guifg=#f2bd84 gui=NONE
highlight String guifg=#84deaf gui=NONE
highlight Number guifg=#f2bd84 gui=NONE
highlight Statement guifg=#e08ba0 gui=NONE
highlight! link Keyword Statement
highlight! link Conditional Statement
highlight Function guifg=#95bffa gui=NONE
highlight Identifier guifg=#82cfca gui=NONE
highlight Type guifg=#7adbc6 gui=NONE
highlight PreProc guifg=#c6b6ef gui=NONE
highlight Special guifg=#f2bd84 gui=NONE
highlight Operator guifg=#7adbc6 gui=NONE
highlight Delimiter guifg=#89a1b6 gui=NONE
highlight pythonBuiltin guifg=#74d6c1 gui=NONE
highlight! link pythonInclude PreProc
highlight! link pythonStatement Statement
highlight pythonFunction guifg=#95bffa gui=bold

highlight markdownH1 guifg=#c0d9ff gui=bold
highlight markdownH2 guifg=#95bffa gui=bold
highlight markdownH3 guifg=#e08ba0 gui=bold
highlight markdownH4 guifg=#a8c8df gui=bold
highlight markdownH5 guifg=#94adca gui=bold
highlight markdownH6 guifg=#8ea7b8 gui=bold
highlight markdownBold guifg=#74d6c1 gui=bold
highlight markdownItalic guifg=#c6b6ef gui=italic
highlight markdownBoldItalic guifg=#74d6c1 gui=bold,italic
highlight markdownStrike guifg=#89a1b6 gui=NONE
highlight markdownCode guifg=#22b0bf guibg=NONE gui=NONE
highlight markdownCodeBlock guifg=#b8ccdc gui=NONE
highlight markdownLinkText guifg=#99c7fc gui=underline
highlight markdownUrl guifg=#89a1b6 gui=NONE
highlight markdownListMarker guifg=#84deaf gui=bold
highlight markdownBlockquote guifg=#74d6c1 gui=bold
highlight PtvMark guifg=#6c8ba2 gui=NONE
highlight! link markdownHeadingDelimiter PtvMark
highlight! link markdownLinkTextDelimiter PtvMark
highlight! link markdownLinkDelimiter PtvMark
highlight! link markdownBoldDelimiter PtvMark
highlight! link markdownItalicDelimiter PtvMark
highlight! link markdownBoldItalicDelimiter PtvMark
highlight! link markdownStrikeDelimiter PtvMark
highlight! link markdownCodeDelimiter PtvMark
highlight! link markdownError Normal

syntax match PtvChecked /\%(^\s*\%([-*+]\|\d\+[.)]\)\s\+\)\@<=\[x\]\ze\%(\s\|$\)/
syntax match PtvPending /\%(^\s*\%([-*+]\|\d\+[.)]\)\s\+\)\@<=\[ \]\ze\%(\s\|$\)/
highlight! link PtvChecked markdownListMarker
highlight! link PtvPending markdownUrl
