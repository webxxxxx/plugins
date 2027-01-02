"""Offline unit tests for `scripts/prepare_payload.py` — fetch, verify, flatten, place.

Run with:  python -m unittest discover tests/prebuild

Every case works against a throw-away repo root with tiny fixture archives and a
`file://` "public base"/release (see `prebuild_fixture.py`), so nothing here
touches the network or needs a credential. The seam is the CLI
(`scripts/prepare_payload.py --root <repo>`) plus the library helpers it is
built from.
"""

from __future__ import annotations

import json
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from prebuild_fixture import (  # noqa: E402  (tests/prebuild is on sys.path under discover)
    LINUX,
    MAC,
    PREPARE,
    SCRIPTS,
    WIN,
    WIN_NAME,
    WEB_NAME,
    Fixture,
)

sys.path.insert(0, str(SCRIPTS))
import prepare_payload as pp  # noqa: E402


class SecretMirrorTest(unittest.TestCase):
    def test_secret_api_domain_is_used_only_over_loopback(self):
        calls = []

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                length = int(self.headers.get("Content-Length", "0"))
                calls.append(self.rfile.read(length))
                body = json.dumps({"items": {"domain": "mirror.example"}}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format, *args):
                return

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            base = pp.secret_mirror_base(
                {
                    "PDFCRAFT_SECRET_API": "http://127.0.0.1:%d/api/v1/call"
                    % server.server_port,
                    "PDFCRAFT_SECRET_GROUP": "qiniu",
                },
                lambda message: None,
            )
            self.assertEqual(base, "http://mirror.example")
            self.assertEqual(len(calls), 1)
            self.assertIn(b'"name": "secret.get"', calls[0])
        finally:
            server.shutdown()
            server.server_close()
        self.assertIsNone(
            pp.secret_mirror_base(
                {"PDFCRAFT_SECRET_API": "http://remote.example/api/v1/call"},
                lambda message: None,
            )
        )


class FetchAndVerifyTest(unittest.TestCase):
    def test_windows_build_places_only_the_cli_and_flattens_the_web_site(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)

            # web 站摊平到 package/payload/web 根，ui.entry 就是根上的 index.html
            self.assertTrue((fx.web_dir / "index.html").is_file())
            self.assertTrue((fx.web_dir / "assets" / "app.js").is_file())
            self.assertTrue((fx.web_dir / "assets" / "app.css").is_file())
            self.assertTrue((fx.web_dir / "assets" / "font.woff2").is_file())
            self.assertTrue((fx.web_dir / "nested" / "deep" / "chunk.js").is_file())
            self.assertFalse(
                (fx.web_dir / "pdfcraft-web-0.23.2").exists(),
                "共享顶层目录必须被摊平掉，站点要落在 payload/web 根",
            )

            # 只落上游 CLI；GUI 与 portable.txt 不进 payload
            self.assertTrue((fx.bin_dir / "pdfcraft-cli.exe").is_file())
            self.assertFalse((fx.bin_dir / "pdfcraft.exe").exists(), "GUI 不进 payload")
            self.assertFalse(list(fx.root.rglob("portable.txt")), "portable.txt 不进 payload")
            self.assertIn("skipped", result.stderr)
            self.assertIn("pdfcraft.exe", result.stderr)

            # 归属文件随包
            self.assertTrue((fx.third_party_dir / "LICENSE-MIT").is_file())

    def test_linux_tarball_is_lifted_out_and_named_without_exe(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.prepare(LINUX)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertTrue((fx.bin_dir / "pdfcraft-cli").is_file())
            self.assertFalse((fx.bin_dir / "pdfcraft-cli.exe").exists())
            self.assertFalse((fx.bin_dir / "pdfcraft").exists(), "tar 里的 GUI 二进制不落位")
            self.assertTrue((fx.web_dir / "index.html").is_file())

    def test_macos_zip_places_the_cli_and_its_notice(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.prepare(MAC)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertTrue((fx.bin_dir / "pdfcraft-cli").is_file())
            self.assertTrue((fx.third_party_dir / "NOTICE").is_file())

    def test_root_absolute_index_references_are_rewritten_to_relative_and_logged(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr)
            html = (fx.web_dir / "index.html").read_text(encoding="utf-8")
            self.assertIn('href="./assets/app.css"', html)
            self.assertIn('src="./assets/app.js"', html)
            self.assertNotIn('src="/assets/app.js"', html)
            # 已经相对的引用与协议相对的 //host 引用都不该被改
            self.assertIn('href="./assets/font.woff2"', html)
            self.assertIn('href="//example.invalid/never"', html)
            self.assertIn("rewrote 2 root-absolute asset reference", result.stderr)

    def test_cache_hit_skips_the_network_entirely(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("prebuild cache hit", result.stderr)
            self.assertNotIn("fetched from qiniu mirror", result.stderr)
            self.assertNotIn("fallback to GitHub release", result.stderr)

    def test_the_mirror_is_fetched_anonymously_with_no_credentials_in_the_environment(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            mirror = Path(tmp) / "mirror"
            base = mirror / "prebuild" / "pdfcraft" / "v0.23.2"
            base.mkdir(parents=True)
            for source in (fx.web, fx.win):
                (base / source.name).write_bytes(source.read_bytes())

            result = fx.prepare(WIN, {"PDFCRAFT_PREBUILD_BASE": mirror.as_uri()})

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("fetched from qiniu mirror", result.stderr)
            self.assertNotIn("fallback to GitHub release", result.stderr)
            self.assertTrue((fx.web_dir / "index.html").is_file())

    def test_a_missing_mirror_object_falls_back_to_the_release_with_a_logged_line(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            mirror = Path(tmp) / "empty-mirror"
            mirror.mkdir()

            result = fx.prepare(WIN, {"PDFCRAFT_PREBUILD_BASE": mirror.as_uri()})

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("mirror miss", result.stderr)
            self.assertIn("fallback to GitHub release", result.stderr)
            self.assertTrue((fx.web_dir / "index.html").is_file())

    def test_no_mirror_base_is_logged_and_the_release_is_used(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("PDFCRAFT_PREBUILD_BASE is not set", result.stderr)

    def test_an_unknown_platform_is_reported_with_the_pinned_ones(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.prepare("riscv64gc-unknown-linux-gnu")

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("riscv64gc-unknown-linux-gnu", result.stderr)
            self.assertIn("prebuild.json", result.stderr)
            self.assertFalse(fx.web_dir.exists(), "报错时不落位")


class DigestRefusalTest(unittest.TestCase):
    def test_a_sha256_mismatch_places_nothing_and_lists_the_offender(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            cache = fx.stage_cache([WEB_NAME])
            # 缓存里的 web zip 被换成了别的字节：build 必须停下
            (cache / WEB_NAME).write_bytes(b"PK\x03\x04 tampered bytes")

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0, "摘要不符必须失败")
            self.assertIn("sha256 不符 %s" % WEB_NAME, result.stderr)
            self.assertIn("既不落位也不出包", result.stderr)
            self.assertFalse(fx.web_dir.exists(), "摘要不符时不许落位 web")
            self.assertFalse((fx.bin_dir / "pdfcraft-cli.exe").exists(), "摘要不符时不许落位 CLI")

    def test_a_size_mismatch_is_reported_too(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.rewrite_prebuild(lambda record: record["web"].__setitem__("size", record["web"]["size"] + 1))
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("size 不符 %s" % WEB_NAME, result.stderr)
            self.assertFalse(fx.web_dir.exists())

    def test_both_problems_are_listed_in_one_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)

            def mutate(record):
                record["web"]["size"] = 1
                record["cli"][0]["sha256"] = "0" * 64

            fx.rewrite_prebuild(mutate)
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("size 不符 %s" % WEB_NAME, result.stderr)
            self.assertIn("sha256 不符 %s" % WIN_NAME, result.stderr)

    def test_an_unpinned_sha256_is_refused_before_anything_is_placed(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.rewrite_prebuild(lambda record: record["web"].pop("sha256"))
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("没有给 %s 钉 sha256" % WEB_NAME, result.stderr)
            self.assertFalse(fx.web_dir.exists())

    def test_size_may_be_absent_and_then_only_sha256_is_checked(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)

            def mutate(record):
                record["web"].pop("size")
                record["cli"][0].pop("size")

            fx.rewrite_prebuild(mutate)
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("未钉 size，只校了 sha256", result.stderr)
            self.assertTrue((fx.web_dir / "index.html").is_file())


class PayloadClearTest(unittest.TestCase):
    def test_clearing_only_touches_the_upstream_cli_and_keeps_the_plugin_binary(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.bin_dir.mkdir(parents=True, exist_ok=True)
            plugin_binary = fx.bin_dir / "pdfcraft.exe"
            plugin_binary.write_bytes(b"MZ the plugin backend")
            stale_cli = fx.bin_dir / "pdfcraft-cli.exe"
            stale_cli.write_bytes(b"MZ stale upstream cli")
            stale_web = fx.web_dir / "stale.js"
            stale_web.parent.mkdir(parents=True, exist_ok=True)
            stale_web.write_bytes(b"stale")

            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertTrue(plugin_binary.is_file(), "插件后端二进制绝不能被清掉")
            self.assertEqual(plugin_binary.read_bytes(), b"MZ the plugin backend")
            self.assertFalse(stale_web.exists(), "旧的 web 树要被清掉")
            self.assertTrue((fx.bin_dir / "pdfcraft-cli.exe").is_file())
            self.assertIn("kept the plugin binary", result.stderr)

    def test_a_stale_linux_cli_is_cleared_when_building_for_windows(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.bin_dir.mkdir(parents=True, exist_ok=True)
            (fx.bin_dir / "pdfcraft-cli").write_bytes(b"stale posix cli")

            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse((fx.bin_dir / "pdfcraft-cli").exists())

    def test_stale_attribution_from_another_platform_is_cleared_too(self):
        # 换平台重建时上一份归档解出来的 LICENSE/NOTICE 副本必须走掉，
        # 否则这个平台的包里会带另一个平台归档里的归属文件。
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.third_party_dir.mkdir(parents=True, exist_ok=True)
            stale = fx.third_party_dir / "LICENSE-document.txt"
            stale.write_text("left over from another platform's archive", encoding="utf-8")

            result = fx.prepare(WIN)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse(stale.exists(), "上一平台解出的归属文件要清掉")
            self.assertTrue((fx.third_party_dir / "LICENSE-MIT").is_file(), "本平台归档里的归属文件仍要落位")
            self.assertIn("cleared previous attribution", result.stderr)


class WebEntryGuardTest(unittest.TestCase):
    def test_a_web_zip_without_index_html_is_refused_after_flattening(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(
                tmp,
                web_members={"pdfcraft-web-0.23.2/assets/app.js": "console.log('no entry');"},
            )
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("index.html", result.stderr)
            self.assertIn("ui.entry", result.stderr)

    def test_an_archive_without_the_cli_binary_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(
                tmp,
                win_members={"pdfcraft-0.23.2-windows-x64-portable/pdfcraft.exe": b"MZ gui only"},
            )
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("pdfcraft-cli.exe", result.stderr)

    def test_an_empty_web_zip_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp, web_members={"pdfcraft-web-0.23.2/": ""})
            fx.stage_cache([WEB_NAME, WIN_NAME])

            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("没有任何可落位的文件", result.stderr)


class SkipPrebuildTest(unittest.TestCase):
    def test_skip_writes_the_minimal_placeholder_page_and_fetches_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.bin_dir.mkdir(parents=True, exist_ok=True)
            (fx.bin_dir / "pdfcraft-cli.exe").write_bytes(b"stale cli")
            plugin_binary = fx.bin_dir / "pdfcraft.exe"
            plugin_binary.write_bytes(b"MZ plugin backend")

            result = fx.run(["--platform", WIN], {"PDFCRAFT_SKIP_PREBUILD": "1"})

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            index = fx.web_dir / "index.html"
            self.assertTrue(index.is_file(), "ui.entry 必须存在")
            html = index.read_text(encoding="utf-8")
            self.assertIn("WebASM 站未包含", html)
            self.assertIn("PDFCRAFT_SKIP_PREBUILD", html)
            self.assertNotIn("<script", html, "提示页不引入脚本/框架")
            self.assertNotIn("stylesheet", html, "提示页不引入 CSS 框架")
            self.assertFalse((fx.bin_dir / "pdfcraft-cli.exe").exists(), "跳过时不落上游 CLI")
            self.assertTrue(plugin_binary.is_file())
            self.assertNotIn("cache hit", result.stderr)
            self.assertNotIn("fallback", result.stderr)
            self.assertFalse(fx.cache_dir().exists(), "跳过时不下载任何资产")

    def test_skip_does_not_need_a_platform(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.run([], {"PDFCRAFT_SKIP_PREBUILD": "1"})

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((fx.web_dir / "index.html").is_file())


class MainContractTest(unittest.TestCase):
    def test_a_missing_platform_is_an_error_not_a_silent_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.run([])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("--platform", result.stderr)

    def test_a_missing_prebuild_json_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.prebuild_path.unlink()
            result = fx.prepare(WIN)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("prebuild.json", result.stderr)

    def test_a_failed_download_is_a_readable_error_not_a_traceback(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            # 没有缓存、镜像不存在、release 基址也不可达：取件必须落成一行可读错误
            fx.rewrite_prebuild(lambda record: record.__setitem__("release_base", (fx.tmpdir / "gone").as_uri()))

            result = fx.prepare(WIN, {"PDFCRAFT_PREBUILD_BASE": (fx.tmpdir / "no-mirror").as_uri()})

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("cannot download", result.stderr)
            self.assertNotIn("Traceback", result.stderr)
            self.assertFalse(fx.web_dir.exists())

    def test_the_script_uses_only_the_standard_library(self):
        text = PREPARE.read_text(encoding="utf-8")
        self.assertNotIn("import requests", text)
        self.assertNotIn("import qiniu", text)

    def test_it_shares_the_fetch_definitions_with_the_mirror_tool(self):
        text = PREPARE.read_text(encoding="utf-8")
        self.assertIn("import prebuild_mirror", text)
        self.assertIn("obtain_asset", text)
        # 取件基址只经环境变量来，仓库里不写域名
        self.assertNotIn("clouddn", text)
        self.assertNotIn("qnssl", text)


if __name__ == "__main__":
    unittest.main()
