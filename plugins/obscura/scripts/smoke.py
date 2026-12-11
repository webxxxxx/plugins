#!/usr/bin/env python3
"""End-to-end smoke test for the Obscura plugin.

This is a test harness only: the plugin itself is a native Rust binary and the
bundled Obscura engine, with no Python/Node dependency. The script starts a
local HTTP site, starts the plugin over its JSON-RPC stdio channel, calls
`crawl_files`, and checks the rendered/offline output.
"""

from __future__ import annotations

import json
import os
import select
import shutil
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
ENGINE = HERE / "out" / "obscura-cache" / "obscura"
FONT = HERE / "package" / "payload" / "fonts" / "NotoSansSC-VF.ttf"
WRAPPER = HERE / "target" / "release" / "obscura"

REDIRECTS = {
    "/redirect": "/a/b/sub.html",
    "/r1": "/r2",
    "/r2": "/r3",
    "/r3": "/r4",
    "/t1": "/t2",
    "/t2": "/t3",
    "/t3": "/t4",
    "/t4": "/r4",
}

PAGES = {
    "/": """<!doctype html><html><head><meta charset="utf-8"><title>smoke</title>
<link rel="stylesheet" href="/style.css"></head><body>
<div id="app">raw</div>
<script>document.getElementById('app').textContent='rendered-by-js'</script>
<a href="/a/">A</a><a href="/b.html">B</a><img src="/img/logo.svg">
</body></html>""",
    "/a/": """<!doctype html><html><head><meta charset="utf-8"></head><body>
<a href="/">home</a><a href="/c.html">C</a></body></html>""",
    "/b.html": """<!doctype html><html><body><p>b</p><a href="/">home</a></body></html>""",
    "/c.html": """<!doctype html><html><body><p>c</p></body></html>""",
    "/tall.html": """<!doctype html><html><body><div style="height:500px;background:#0f0">tall</div></body></html>""",
    "/cn.html": """<!doctype html><html><head><meta charset="utf-8"></head><body><p>中文标题：离线镜像</p></body></html>""",
    "/r4": """<!doctype html><html><head><meta charset="utf-8"></head><body><p>redirect target</p></body></html>""",
    "/a/b/sub.html": """<!doctype html><html><head><meta charset="utf-8">
<link rel="stylesheet" href="/style.css"></head><body><p>deep</p><img src="/img/logo.svg"></body></html>""",
    "/style.css": "body { background: url('/img/logo.svg'); }\n",
    "/img/logo.svg": '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#f00"/></svg>',
}

CONTENT_TYPES = {
    ".html": "text/html; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".svg": "image/svg+xml",
}


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):  # noqa: N802 - http.server API
        if self.path in REDIRECTS:
            self.send_response(302)
            self.send_header("Location", REDIRECTS[self.path])
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        body = PAGES.get(self.path)
        if body is None:
            self.send_error(404)
            return
        data = body.encode("utf-8")
        self.send_response(200)
        suffix = Path(self.path).suffix
        if not suffix or self.path.endswith("/"):
            suffix = ".html"
        self.send_header("Content-Type", CONTENT_TYPES.get(suffix, "text/plain"))
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_args):
        pass


class Plugin:
    def __init__(self, plugin_dir: Path):
        env = dict(os.environ)
        env.update(
            {
                "SVCD_PLUGIN_DIR": str(plugin_dir),
                "SVCD_PLUGIN_ID": "obscura",
                "SVCD_PLUGIN_VERSION": "0.1.0",
                "SVCD_TEMP_DIR": str(Path(plugin_dir) / "temp"),
            }
        )
        self.process = subprocess.Popen(
            [str(plugin_dir / "payload" / "bin" / "obscura")],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
            bufsize=1,
        )
        self.next_id = 0

    def call(self, name: str, arguments: dict, timeout: float = 35.0) -> dict:
        self.next_id += 1
        request = {
            "jsonrpc": "2.0",
            "id": self.next_id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }
        assert self.process.stdin is not None
        self.process.stdin.write(json.dumps(request) + "\n")
        self.process.stdin.flush()
        assert self.process.stdout is not None
        ready, _, _ = select.select([self.process.stdout], [], [], timeout)
        if not ready:
            raise AssertionError(f"{name} timed out after {timeout}s")
        line = self.process.stdout.readline()
        if not line:
            stderr = self.process.stderr.read() if self.process.stderr else ""
            raise AssertionError(f"plugin exited during {name}: {stderr}")
        message = json.loads(line)
        if "error" in message:
            raise AssertionError(f"{name} failed: {message['error']}")
        result = message.get("result", {})
        if result.get("isError"):
            text = "".join(part.get("text", "") for part in result.get("content", []))
            raise AssertionError(f"{name} failed: {text}")
        if "$blobPath" in result:
            return result
        text = "".join(part.get("text", "") for part in result.get("content", []))
        return json.loads(text)

    def close(self):
        if self.process.stdin:
            self.process.stdin.close()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def main() -> int:
    if not ENGINE.is_file():
        print(f"missing engine: {ENGINE}", file=sys.stderr)
        print("run `sh build.sh obscura 0.1.0 x86_64-unknown-linux-gnu` first", file=sys.stderr)
        return 2
    if not WRAPPER.is_file():
        print(f"missing wrapper: {WRAPPER}", file=sys.stderr)
        print("run `cargo build --release` first", file=sys.stderr)
        return 2
    if not FONT.is_file():
        print(f"missing font: {FONT}", file=sys.stderr)
        print("run `sh build.sh obscura 0.1.0 x86_64-unknown-linux-gnu` first", file=sys.stderr)
        return 2

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    port = server.server_address[1]
    work = Path(tempfile.mkdtemp(prefix="obscura-smoke-", dir=str(HERE / "out")))
    plugin_dir = work / "plugin"
    (plugin_dir / "payload" / "bin").mkdir(parents=True)
    (plugin_dir / "payload" / "fonts").mkdir(parents=True)
    (plugin_dir / "data").mkdir(parents=True)
    shutil.copy2(WRAPPER, plugin_dir / "payload" / "bin" / "obscura")
    shutil.copy2(ENGINE, plugin_dir / "payload" / "bin" / "obscura-engine")
    shutil.copy2(FONT, plugin_dir / "payload" / "fonts" / FONT.name)
    config = {
        "threads": 2,
        "queue_size": 16,
        "output_root": "mirrors",
        "max_pages": 20,
        "max_depth": 4,
        "page_timeout_secs": 30,
        "asset_timeout_secs": 10,
        "wait_until": "networkidle0",
        "wait_secs": 1,
        "sync_wait_secs": 20,
        "download_assets": True,
        "max_asset_bytes": 1024 * 1024,
        "max_total_mib": 64,
        "obscura_path": "payload/bin/obscura-engine",
        "allow_private_network": True,
    }
    (plugin_dir / "config").write_text(json.dumps(config), encoding="utf-8")

    plugin = Plugin(plugin_dir)
    try:
        result = plugin.call(
            "crawl_files",
            {"url": f"http://127.0.0.1:{port}/", "depth": 2},
        )
        assert result["complete"] is True, result
        assert result["state"] == "succeeded", result
        files = result["files"]
        assert files and all(Path(path).is_absolute() for path in files), files
        page_files = result["page_files"]
        index = Path(result["output_dir"]) / "index.html"
        html = index.read_text(encoding="utf-8")
        assert len(page_files) == 3, page_files
        assert "rendered-by-js" in html, html
        assert 'href="a/index.html"' in html, html
        assert "assets/css/" in html and "assets/img/" in html, html
        a_page = Path(result["output_dir"]) / "a" / "index.html"
        assert 'href="../index.html"' in a_page.read_text(encoding="utf-8")
        css = next(Path(path) for path in files if path.endswith(".css"))
        css_text = css.read_text(encoding="utf-8")
        assert "url(" in css_text and "http" not in css_text, css_text
        deep = plugin.call(
            "crawl_files",
            {"url": f"http://127.0.0.1:{port}/a/b/sub.html", "depth": 1},
        )
        assert deep["complete"] is True and deep["state"] == "succeeded", deep
        deep_file = Path(deep["output_dir"]) / "a" / "b" / "sub.html"
        assert deep_file.is_file(), deep
        deep_html = deep_file.read_text(encoding="utf-8")
        assert 'href="../../assets/css/' in deep_html, deep_html
        assert 'src="../../assets/img/' in deep_html, deep_html
        print("PASS  nested URL keeps its path and assets are relative")

        redirected = plugin.call(
            "crawl_files",
            {"url": f"http://127.0.0.1:{port}/redirect", "depth": 1},
        )
        assert redirected["complete"] is True, redirected
        assert redirected["final_url"].endswith("/a/b/sub.html"), redirected
        redirected_file = Path(redirected["output_dir"]) / "a/b/sub.html"
        assert redirected_file.is_file(), redirected
        print("PASS  start URL redirect is followed and saved at its final path")

        too_far = plugin.call(
            "crawl_files",
            {"url": f"http://127.0.0.1:{port}/t1", "depth": 1},
        )
        assert too_far["state"] == "failed", too_far
        assert any("重定向超过 3 次" in item["error"] for item in too_far["errors"]), too_far
        print("PASS  redirect limit is 3")

        viewport = plugin.call(
            "screenshot",
            {
                "url": f"http://127.0.0.1:{port}/",
                "mode": "viewport",
                "width": 800,
                "height": 300,
            },
        )
        assert viewport["mode"] == "viewport" and viewport["screens"] == 1, viewport
        assert len(viewport["files"]) == 1, viewport
        viewport_file = Path(viewport["files"][0])
        assert viewport_file.is_absolute() and viewport_file.is_file(), viewport
        assert viewport_file.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
        assert (viewport["width"], viewport["height"]) == (800, 300), viewport

        full = plugin.call(
            "screenshot",
            {
                "url": f"http://127.0.0.1:{port}/tall.html",
                "mode": "full",
                "width": 800,
                "height": 300,
            },
        )
        assert full["mode"] == "full" and full["screens"] == 1, full
        assert full["height"] >= 500, full

        chinese = plugin.call(
            "screenshot",
            {
                "url": f"http://127.0.0.1:{port}/cn.html",
                "mode": "viewport",
                "width": 800,
                "height": 300,
            },
        )
        assert chinese["font_dirs"], chinese
        assert chinese["font_dirs"][0].endswith("fonts"), chinese
        assert Path(chinese["files"][0]).is_file(), chinese

        scroll = plugin.call(
            "screenshot",
            {
                "url": f"http://127.0.0.1:{port}/tall.html",
                "mode": "scroll",
                "width": 640,
                "height": 200,
                "max_screens": 2,
            },
        )
        assert scroll["mode"] == "scroll" and scroll["screens"] == 2, scroll
        assert len(scroll["files"]) == 2, scroll
        for entry in scroll["slices"]:
            assert Path(entry["file"]).is_file(), entry
            assert (entry["width"], entry["height"]) == (640, 200), entry
            assert Path(entry["file"]).read_bytes().startswith(b"\x89PNG\r\n\x1a\n")

        site = plugin.call("download_site", {"job_id": result["job_id"]}, timeout=60)
        site_path = Path(site["$blobPath"])
        assert site_path.is_file() and site_path.read_bytes().startswith(b"PK"), site
        still = plugin.call("download_screenshots", {"files": viewport["files"]}, timeout=60)
        still_path = Path(still["$blobPath"])
        assert still_path.is_file() and still_path.read_bytes().startswith(b"\x89PNG"), still

        print("PASS  crawl_files returned", len(files), "absolute files")
        print("PASS  offline site zip and screenshot blob downloads")
        print("PASS  JavaScript rendered before saving")
        print("PASS  page links are relative and assets are in assets/{css,img}")
        print("PASS  screenshot viewport, full and scroll modes")
        print("PASS  Chinese screenshot loads the bundled font")
        return 0
    finally:
        plugin.close()
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
