# Only wrap interactive OpenSSH logins. Leave user functions, aliases, remote
# commands, tunnels and custom multiplexing options alone.
if [ -n "${OREOTERM_CONTROL:-}" ] && [ "$(command -v ssh)" = /usr/bin/ssh ]; then
    _oreo_login() {
        while [ "$#" -gt 1 ]; do
            case "$1" in
                -p|-i|-l|-J|-F) shift 2 ;;
                -A|-a|-t|-v|-4|-6|-p[0-9]*) shift ;;
                *) return 1 ;;
            esac
        done
        [ "$#" = 1 ] && [ "${1#-}" = "$1" ]
    }
    function ssh {
        if [ -t 0 ] && [ -t 1 ] && [ ! -e "$OREOTERM_CONTROL" ] && _oreo_login "$@"; then
            if [ -n "$BASH_VERSION" ]; then _ms_emit cmd "ssh $*"; fi
            command ssh -oControlMaster=yes -oControlPersist=no -S "$OREOTERM_CONTROL" "$@"
        else
            command ssh "$@"
        fi
    }
fi
