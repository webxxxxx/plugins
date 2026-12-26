#!/bin/sh
# svcd-plugin.sh - shell 插件的协议壳。
#
# 控制通道是宿主 stdio 管线上的逐行 JSON-RPC 2.0。协议细节、就绪探测和
# MCP 结果形状都由本库负责，插件作者只需要写一个 handler：
#
#   handle() {
#     case "$1" in
#       uname) uname -a ;;
#       *)     return 1 ;;            # shell 会把它转成 isError
#     esac
#   }
#   svcd_plugin_serve handle
#
# handler 收到 $1 = 能力名、$2 = 原始 `arguments` JSON 对象。它打印到 stdout
# 的内容作为能力文本结果，stderr 直接进 svcd 日志（日志用 `echo ... >&2`）。
#
# svcd_plugin_serve 会接管协议通道：协议 stdin/stdout 移到私有描述符，公共
# stdin 变成 /dev/null、公共 stdout 指向 stderr。每次 handler 都在重新执行入口
# 脚本的子 shell 中运行，子 shell 关闭协议描述符、fd 4 指向临时通知文件，因此
# handler 与它启动的子进程都不能读取或污染宿主通道。
#
# 边界：这个协议壳用于包装输出文本的现有 CLI。POSIX sh 没有 JSON 解析器；
# 需要深入处理 `arguments` 的插件请改用 Rust。

# One frame may not exceed this many bytes (the host enforces the same limit).
SVCD_MAX_FRAME_BYTES=1048576

# 把 stdin 文本转义成 JSON 字符串字面量内容；CR 用变量传入，避免字面量换行破坏 sed。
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

# 向宿主推通知；宿主通过 SSE / WebSocket 镜像给 UI 订阅者。
# $1 = method，$2 = 原始 JSON 值形式的 params。
#
# 写到 fd 4：父 shell 里 fd 4 是私有协议输出；handler 子 shell 里它指向临时
# 通知文件，由父 shell 转交协议流。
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

# 运行协议循环，直到协议输入关闭或宿主要求停止。
svcd_plugin_serve() {
    _svcd_handler=$1
    trap 'exit 0' TERM INT
    # 票据只供 SDK 的 Peer 使用；shell 没有 Peer，启动时就从环境移除，
    # 避免 handler 及其子进程继承。
    unset SVCD_PLUGIN_TOKEN

    if [ "${SVCD_PLUGIN_ONESHOT:-}" = "1" ]; then
        _svcd_cap=${SVCD_PLUGIN_ONESHOT_CAP:-}
        _svcd_args_file=${SVCD_PLUGIN_ONESHOT_ARGS:-}
        _svcd_out_file=${SVCD_PLUGIN_ONESHOT_OUT:-}
        _svcd_meta_file=${SVCD_PLUGIN_ONESHOT_META:-}
        # 子 shell 不再进入单次模式；环境变量只用于这次调用。
        unset SVCD_PLUGIN_ONESHOT SVCD_PLUGIN_ONESHOT_CAP SVCD_PLUGIN_ONESHOT_ARGS SVCD_PLUGIN_ONESHOT_OUT SVCD_PLUGIN_ONESHOT_META
        SVCD_BLOB_PATH=""
        SVCD_BLOB_NAME=""
        SVCD_BLOB_MIME=""
        if [ -r "$_svcd_args_file" ]; then
            _svcd_args=$(cat "$_svcd_args_file")
        else
            _svcd_args='{}'
        fi
        if "$_svcd_handler" "$_svcd_cap" "$_svcd_args" > "$_svcd_out_file"; then
            _svcd_code=0
        else
            _svcd_code=$?
        fi
        {
            printf '%s\n' "$_svcd_code"
            printf '%s\n' "$SVCD_BLOB_PATH"
            printf '%s\n' "$SVCD_BLOB_NAME"
            printf '%s\n' "$SVCD_BLOB_MIME"
        } > "$_svcd_meta_file"
        return "$_svcd_code"
    fi

    # 协议描述符：4 = 回复/通知，5 = 请求。公共标准流改成惰性流，子进程和
    # 误打印都无害。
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

            # 在子 shell 中重新执行入口脚本：协议 fd 3/5 关闭、stdin 是 /dev/null、
            # fd 4 指向临时通知文件，handler 及其子进程从不持有宿主通道；
            # SVCD_PLUGIN_PID 让跨调用需要进程号时仍能拿到父 shell 的 pid。
            if SVCD_PLUGIN_ONESHOT=1 \
                SVCD_PLUGIN_ONESHOT_CAP="$_svcd_name" \
                SVCD_PLUGIN_ONESHOT_ARGS="$_svcd_args_file" \
                SVCD_PLUGIN_ONESHOT_OUT="$_svcd_out_file" \
                SVCD_PLUGIN_ONESHOT_META="$_svcd_meta_file" \
                SVCD_PLUGIN_PID="$$" \
                sh "$0" </dev/null >/dev/null 3<&- 4>"$_svcd_notify_file" 5<&-; then
                _svcd_child_code=0
            else
                _svcd_child_code=$?
            fi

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
            # 未知通知不需要回复。
            ;;
        *)
            [ -n "$_svcd_id" ] && svcd_reply_error "$_svcd_id" -32601 "method not found: $_svcd_method"
            ;;
        esac
    done
}

