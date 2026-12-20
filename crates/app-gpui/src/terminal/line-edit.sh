# Loaded only by OreoTerm's per-session startup wrapper. Mark the end of
# primary prompts without sending the input buffer or changing key bindings.
_ms_edit_token=${OREOTERM_EDIT_TOKEN-}
unset OREOTERM_EDIT_TOKEN
_ms_edit_seq=0
_ms_edit_suffix=
_ms_edit_prompt() {
    local marker
    PS1=${PS1%"$_ms_edit_suffix"}
    _ms_edit_suffix=
    (( ++_ms_edit_seq ))
    marker=$'\033]2;OreoTerm/edit/'"$_ms_edit_token/$_ms_edit_seq"$'\007'
    if [[ -n ${ZSH_VERSION-} ]]; then
        [[ -o promptpercent && -o zle && -o multibyte &&
            $(bindkey '^B') == *' backward-char' &&
            $(bindkey '^F') == *' forward-char' &&
            $(bindkey '^H') == *' backward-delete-char' ]] || return 0
        _ms_edit_suffix="%{$marker%}"
    else
        [[ -o emacs &&
            $(bind -q backward-char) == *'"\C-b"'* &&
            $(bind -q forward-char) == *'"\C-f"'* &&
            $(bind -q backward-delete-char) == *'"\C-h"'* ]] || return 0
        _ms_edit_suffix="\[$marker\]"
    fi
    PS1+=$_ms_edit_suffix
}
if [[ -n $_ms_edit_token ]]; then
    if [[ -n ${ZSH_VERSION-} ]]; then
        add-zsh-hook precmd _ms_edit_prompt
    else
        PROMPT_COMMAND+="; _ms_edit_prompt"
    fi
fi
