#!/bin/sh
# shell 协议壳接管测试夹具：handler 读 stdin 应得到 EOF，子进程/自身 stdout 不污染协议。
set -u
. "$(dirname "$0")/../svcd-plugin.sh"

handle() {
    case "$1" in
        echo) printf 'hello' ;;
        read)
            IFS= read -r _line || true
            printf 'read:%s' "${_line:-eof}"
            ;;
        token)
            if [ -z "${SVCD_PLUGIN_TOKEN:-}" ]; then printf 'token:absent'; else printf 'token:present'; fi
            ;;
        spawn)
            sh -c 'echo child-stdout-noise'
            printf 'spawned'
            ;;
        *) return 1 ;;
    esac
}

svcd_plugin_serve handle
