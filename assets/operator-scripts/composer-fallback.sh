# Minimal editor for Unix hosts without Bash.
set -eu
draft_file="$(mktemp "${TMPDIR:-/tmp}/vc-composer.XXXXXX")"
vimrc="$(mktemp "${TMPDIR:-/tmp}/vc-composer-vimrc.XXXXXX")"
trap 'rm -f -- "$draft_file" "$vimrc"' EXIT
printf '%s\n' 'set number laststatus=0 nowrap textwidth=0' 'nnoremap <silent> <F2> :set wrap! wrap?<CR>' >"$vimrc"
if [ "${VC_COMPOSER_CARET:-1}" != 0 ]; then
    printf '%s\n' 'let &t_SI = "\e[6 q"' 'let &t_SR = "\e[4 q"' 'let &t_EI = "\e[4 q"' >>"$vimrc"
fi
"${EDITOR:-vim}" -N -u "$vimrc" "$draft_file"
if [ "${VC_COMPOSER_CARET:-1}" != 0 ]; then
    printf '\033[0 q'
fi
[ -s "$draft_file" ] || exit 0
draft="$(cat -- "$draft_file")"
if composer_is_peer_send "$draft"; then
    if ! composer_send "$draft"; then
        unsent_draft=$draft_file
        draft_file=
        composer_keep_draft "$unsent_draft"
        exit 1
    fi
    exit 0
fi
vc-frame action toggle-floating-panes || true
vc-frame action write-chars "$draft"
