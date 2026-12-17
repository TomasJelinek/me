# Midnight Explorer's terminal wrapper. This source is constant: user data (the shell,
# a submitted command, an executable's path, a program and its arguments) arrives only
# as data, MODE FIELD..., either in the private request file named by the only argument
# or as positional arguments. A request file holds a header line and one line per
# field, every byte written as a three-digit octal escape; it is deleted once read.
# Only a submitted command is evaluated, because the user submitted it.
_me_fail() {
    printf 'Midnight Explorer cannot start this terminal: %s\nPress Enter to close it.' \
        "$1" >&2
    IFS= read -r _me_field
    exit 1
}
if [ "$#" = 1 ]; then
    _me_request=$1
    _me_valid=
    set --
    if [ -f "$_me_request" ] && [ -r "$_me_request" ]; then
        while IFS= read -r _me_field; do
            if [ -z "$_me_valid" ]; then
                [ "$_me_field" = midnight-terminal-request-1 ] || break
                _me_valid=header
                continue
            fi
            case $_me_field in
                *[!\\0-7]*)
                    _me_valid=
                    break
                    ;;
            esac
            # Only escapes reach printf's format, so no conversion is ever read.
            _me_field=$(printf "${_me_field}x")
            set -- "$@" "${_me_field%x}"
            _me_valid=data
        done <"$_me_request"
    fi
    rm -f -- "$_me_request"
    [ "$_me_valid" = data ] || _me_fail 'its request is missing or damaged.'
fi
_me_mode=$1
shift
case $_me_mode:$# in
    shell:1) ;;
    command:2)
        _me_command=$1
        _me_terminal_shell=$2
        set --
        eval "$_me_command"
        set -- "$_me_terminal_shell"
        ;;
    program:2)
        # The executable runs directly, so the kernel honors its shebang.
        _me_terminal_shell=$2
        "$1"
        set -- "$_me_terminal_shell"
        ;;
    run:0) _me_fail 'its request names no program.' ;;
    run:*) exec "$@" ;;
    *) _me_fail 'its request is not understood.' ;;
esac
