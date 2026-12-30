#!/usr/bin/env python3
"""scripts/test_*.py 共用的测试夹具（Python 3.8+，只用标准库）。

放在一处是为了让 `test_prepare_payload.py` 与 `test_upload_prebuild.py` 共用同一套
本地 HTTP 服务、摘要工具与环境清理，别再各写一份。
"""

import hashlib
import http.server
import os
import socketserver
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
# 两个脚本都会 import `prepare_payload`，测试用同一个 sys.path 口径
if HERE not in sys.path:
    sys.path.insert(0, HERE)


def sha256_bytes(payload):
    return hashlib.sha256(payload).hexdigest()


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_text(path):
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


class ServedDirectory(object):
    """把临时目录挂到本地 HTTP 上，并记录收到的请求。"""

    def __init__(self, root):
        self.root = root
        self.requests = []
        self._server = None
        self._thread = None

    def __enter__(self):
        outer = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=outer.root, **kwargs)

            def do_GET(self):
                outer.requests.append(self.path)
                super().do_GET()

            def log_message(self, *args):
                pass

        self._server = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Handler)
        self._thread = threading.Thread(target=self._server.serve_forever)
        self._thread.daemon = True
        self._thread.start()
        return self

    def __exit__(self, *exc):
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(timeout=5)
        return False

    @property
    def base(self):
        host, port = self._server.server_address[0], self._server.server_address[1]
        return "http://%s:%d/" % (host, port)

    def hits(self, suffix):
        return [path for path in self.requests if path.endswith(suffix)]


def clean_env(**extra):
    """去掉本机可能带的 ZWORD_*/QINIU_* 变量，保证用例不靠环境偶然通过。"""
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith("ZWORD_") and not k.startswith("QINIU_")
    }
    env.update(extra)
    return env
