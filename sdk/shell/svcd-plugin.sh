#!/bin/sh
# svcd-plugin.sh - the protocol shell for shell plugins.
#
# The control channel is newline-delimited JSON-RPC 2.0 on the host's stdio
# pipes. This library owns everything the protocol demands, so a plugin author
# writes one handler and nothing else:
#
#   handle() {
#     case "$1" in
#       uname) uname -a ;;
#       *)     return 1 ;;            # the shell reports isError for you
#     esac
#   }
#   svcd_plugin_serve handle
#
# The handler receives $1 = capability name and $2 = the raw `arguments` JSON
# object. Whatever it prints on stdout becomes the capability's text result;
# its stderr goes straight to svcd's log, so log with `echo ... >&2`.
#
# svcd_plugin_serve claims the protocol channel: protocol stdin/stdout are
# moved to private descriptors, public stdin becomes /dev/null and public
# stdout points at stderr. Each handler runs in a re-executed child shell with
# the protocol descriptors closed and a temp notification file on fd 4, so
# handler output and subprocesses cannot read or corrupt the host channel.
#
# Scope: this shell is for wrapping existing CLIs whose output is text. There is
# no JSON parser in POSIX sh; a plugin that needs to dig into `arguments` beyond
# a flat string field should be written in Rust instead.

# One frame may not exceed this many bytes (the host enforces the same limit).
SVCD_MAX_FRAME_BYTES=1048576

# Escape stdin text for use inside a JSON string literal.
svcd_json_escape() {
    _svcd_cr=$(printf '\r')
    LC_ALL=C sed -e 's/\\/\\\\/g' \
                   -e 's/"/\\"/g' \
                   -e 's/	/\\t/g' \
                   -e "s/$_svcd_cr/\\\\r/g" |
    LC_ALL=C awk 'BEGIN { ORS = "" } { if (NR > 1) printf "\\n"; printf "%s", $0 }'
}

# The FIRST string field named $2. The dispatcher needs this for `name`: the
# capability name comes before the handler arguments, which may carry their own
# `"name"` field (a file's display name, for instance).
svcd_field_first() {
    printf '%s\n' "$1" | LC_ALL=C awk -v key="\"$2\"" '
        {
            at = index($0, key)
            if (at == 0) exit
            rest = substr($0, at + length(key))
            sub(/^[ \t]*:[ \t]*"/, "", rest)
            sub(/".*$/, "", rest)
            gsub(/\\\\/, "\\", rest)
            gsub(/\\"/, "\"", rest)
            print rest
            exit
        }'
}

# First string field named $2 in the frame $1. The frames we parse are flat, so
# a greedy match on the last occurrence is acceptable and documented. Escaped
# backslashes and quotes are decoded, because Windows paths arrive as `D:\\…`.
svcd_field() {
    printf '%s\n' "$1" |
        LC_ALL=C sed -n 's/.*"'"$2"'"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' |
        head -n 1 |
        LC_ALL=C sed -e 's/\\\\/\\/g' -e 's/\\"/"/g'
}

# First raw (unquoted) field named $2, for `id` and numbers.
svcd_raw_field() {
    printf '%s\n' "$1" | LC_ALL=C sed -n 's/.*"'"$2"'"[[:space:]]*:[[:space:]]*\([^,}]*\).*/\1/p' | head -n 1
}

svcd_reply_result() {
    [ -z "$1" ] && return 0
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$1" "$2" >&4
}

svcd_reply_error() {
    [ -z "$1" ] && return 0
    _svcd_message=$(printf '%s' "$3" | svcd_json_escape)
    printf '{"jsonrpc":"2.0","id":%s,"error":{"code":%s,"message":"%s"}}\n' "$1" "$2" "$_svcd_message" >&4
}

# Push a notification to the host; it mirrors it to UI subscribers over SSE and
# WebSocket. $1 = method, $2 = params as a raw JSON value.
#
# Writes to fd 4. In the parent shell fd 4 is the private protocol output; in a
# handler child it is the temp notification file relayed by the parent.
svcd_notify() {
    printf '{"jsonrpc":"2.0","method":"%s","params":%s}\n' "$1" "$2" >&4
}

# Override this to feed `svc status`.
svcd_status() {
    printf 'running'
}

# Read one flat key from the user-editable config copy.
svcd_config_get() {
    [ -n "${SVCD_CONFIG:-}" ] && [ -f "${SVCD_CONFIG}" ] || return 0
    svcd_field "$(cat "${SVCD_CONFIG}")" "$1"
}

# Seconds since the epoch, for uptime counters.
svcd_now() {
    date +%s
}

# Print every integer stored under `"key": <n>` in a JSON file, one per line.
# Shell has no JSON parser; this is the one array-shaped read we support, and it
# covers `manifest.json`'s partNumber list.
svcd_json_numbers() {
    LC_ALL=C awk -v key="\"$2\"" '
        {
            rest = $0
            while ((at = index(rest, key)) > 0) {
                rest = substr(rest, at + length(key))
                sub(/^[ \t]*:[ \t]*/, "", rest)
                if (match(rest, /^[0-9]+/) > 0) {
                    print substr(rest, 1, RLENGTH)
                    rest = substr(rest, RLENGTH + 1)
                } else {
                    rest = substr(rest, 2)
                }
            }
        }' "$1"
}

# Serve the protocol until stdin closes or the host asks us to stop.
svcd_plugin_serve() {
    _svcd_handler=$1
    trap 'exit 0' TERM INT

    if [ "${SVCD_PLUGIN_ONESHOT:-}" = "1" ]; then
        _svcd_cap=${SVCD_PLUGIN_ONESHOT_CAP:-}
        _svcd_args_file=${SVCD_PLUGIN_ONESHOT_ARGS:-}
        _svcd_out_file=${SVCD_PLUGIN_ONESHOT_OUT:-}
        _svcd_meta_file=${SVCD_PLUGIN_ONESHOT_META:-}
        unset SVCD_PLUGIN_ONESHOT SVCD_PLUGIN_ONESHOT_CAP SVCD_PLUGIN_ONESHOT_ARGS SVCD_PLUGIN_ONESHOT_OUT SVCD_PLUGIN_ONESHOT_META
        SVCD_BLOB_PATH=""
        SVCD_BLOB_NAME=""
        SVCD_BLOB_MIME=""
        if [ -r "$_svcd_args_file" ]; then
            _svcd_args=$(cat "$_svcd_args_file")
        else
            _svcd_args='{}'
        fi
        "$_svcd_handler" "$_svcd_cap" "$_svcd_args" > "$_svcd_out_file"
        _svcd_code=$?
        {
            printf '%s\n' "$_svcd_code"
            printf '%s\n' "$SVCD_BLOB_PATH"
            printf '%s\n' "$SVCD_BLOB_NAME"
            printf '%s\n' "$SVCD_BLOB_MIME"
        } > "$_svcd_meta_file"
        return "$_svcd_code"
    fi

    # Protocol descriptors: 4 = replies/notifications, 5 = requests. The public
    # standard streams become inert so children and stray prints are harmless.
    exec 4>&1
    exec 5<&0
    exec 0</dev/null
    exec 1>&2

    while IFS= read -r _svcd_frame <&5 || [ -n "$_svcd_frame" ]; do
        [ -z "$_svcd_frame" ] && continue

        _svcd_method=$(svcd_field "$_svcd_frame" method)
        _svcd_id=$(svcd_raw_field "$_svcd_frame" id)

        case "$_svcd_method" in
        svcd.ping)
            svcd_reply_result "$_svcd_id" '{"ok":true}'
            ;;
        svcd.status)
            _svcd_summary=$(svcd_status | svcd_json_escape)
            svcd_reply_result "$_svcd_id" "{\"summary\":\"$_svcd_summary\",\"details\":{}}"
            ;;
        svcd.shutdown)
            svcd_reply_result "$_svcd_id" 'null'
            exit 0
            ;;
        tools/call)
            _svcd_name=$(svcd_field_first "$_svcd_frame" name)
            _svcd_args=$(printf '%s\n' "$_svcd_frame" |
                LC_ALL=C sed -n 's/.*"arguments"[[:space:]]*:[[:space:]]*\({.*}\).*/\1/p' | head -n 1)
            [ -z "$_svcd_args" ] && _svcd_args='{}'

            _svcd_base="${SVCD_TEMP_DIR:-${TMPDIR:-/tmp}}/svcd-reply.$$"
            _svcd_out_file="$_svcd_base.out"
            _svcd_args_file="$_svcd_base.args"
            _svcd_meta_file="$_svcd_base.meta"
            _svcd_notify_file="$_svcd_base.notify"
            printf '%s' "$_svcd_args" > "$_svcd_args_file"
            : > "$_svcd_notify_file"
            rm -f "$_svcd_out_file" "$_svcd_meta_file"

            # Re-exec this entry script in a child shell. Protocol descriptors
            # 3/5 are closed, stdin is /dev/null, and fd 4 is a temp file: the
            # handler (and anything it spawns) never owns the host channel.
            SVCD_PLUGIN_ONESHOT=1 \
            SVCD_PLUGIN_ONESHOT_CAP="$_svcd_name" \
            SVCD_PLUGIN_ONESHOT_ARGS="$_svcd_args_file" \
            SVCD_PLUGIN_ONESHOT_OUT="$_svcd_out_file" \
            SVCD_PLUGIN_ONESHOT_META="$_svcd_meta_file" \
                sh "$0" </dev/null >/dev/null 3<&- 4>"$_svcd_notify_file" 5<&-
            _svcd_child_code=$?

            cat "$_svcd_notify_file" >&4

            if [ -r "$_svcd_meta_file" ]; then
                _svcd_code=$(sed -n '1p' "$_svcd_meta_file")
                SVCD_BLOB_PATH=$(sed -n '2p' "$_svcd_meta_file")
                SVCD_BLOB_NAME=$(sed -n '3p' "$_svcd_meta_file")
                SVCD_BLOB_MIME=$(sed -n '4p' "$_svcd_meta_file")
            else
                _svcd_code=$_svcd_child_code
                SVCD_BLOB_PATH=""
                SVCD_BLOB_NAME=""
                SVCD_BLOB_MIME=""
            fi
            _svcd_out=$(cat "$_svcd_out_file" 2>/dev/null)
            rm -f "$_svcd_out_file" "$_svcd_args_file" "$_svcd_meta_file" "$_svcd_notify_file"

            if [ -n "$SVCD_BLOB_PATH" ]; then
                svcd_reply_result "$_svcd_id" \
                    "{\"\$blobPath\":\"$(printf '%s' "$SVCD_BLOB_PATH" | svcd_json_escape)\",\"name\":\"$(printf '%s' "${SVCD_BLOB_NAME:-blob}" | svcd_json_escape)\",\"mimeType\":\"$(printf '%s' "${SVCD_BLOB_MIME:-application/octet-stream}" | svcd_json_escape)\"}"
                continue
            fi

            _svcd_text=$(printf '%s' "$_svcd_out" | svcd_json_escape)
            if [ "$_svcd_code" = "0" ]; then
                svcd_reply_result "$_svcd_id" \
                    "{\"content\":[{\"type\":\"text\",\"text\":\"$_svcd_text\"}],\"isError\":false}"
            else
                svcd_reply_result "$_svcd_id" \
                    "{\"content\":[{\"type\":\"text\",\"text\":\"$_svcd_text\"}],\"isError\":true}"
            fi
            ;;
        '')
            # A notification we do not know about: no reply is expected.
            ;;
        *)
            [ -n "$_svcd_id" ] && svcd_reply_error "$_svcd_id" -32601 "method not found: $_svcd_method"
            ;;
        esac
    done
}

