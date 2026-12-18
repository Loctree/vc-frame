# Sourced into both built-in editors. Arguments belong to the original pane.
composer_pane=$1
composer_session=$2
composer_socket=$3

composer_is_peer_send() {
    IFS="$(printf ' \t')" read -r command recipient body <<EOF
$1
EOF
    [ "$command" = /x9bus ] && [ -n "$recipient" ] || return 1
    case "$body" in
        \"*|\'*) return 0 ;;
        *) return 1 ;;
    esac
}

composer_send() (
    if [ -z "$composer_pane" ] || [ -z "$composer_session" ]; then
        printf '%s\n' 'No source terminal is associated with this Composer.' >&2
        return 1
    fi
    # A Composer message uses the existing binding, never a startup ticket.
    unset X9BUS_LAUNCH_TICKET
    set -- --composer-send "$1" --composer-frame "$composer_session" --composer-pane "$composer_pane"
    if [ -n "$composer_socket" ]; then
        set -- "$@" --composer-socket-dir "$composer_socket"
    fi
    x9bus "$@" >/dev/null
)

composer_keep_draft() {
    printf '\nMessage was not sent. Draft saved in %s\n' "$1" >&2
    if [ -t 0 ]; then
        printf 'Press Enter to close Composer.\n' >&2
        IFS= read -r unused || true
    fi
}
