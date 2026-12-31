"""Tests for scripts/prepare_payload.py.

Run with:  python -m unittest discover -s scripts/tests -p "test_*.py"

These tests sit on the public seam of the prebuild pipeline: the CLI entry point
(`prepare_payload.main`) plus the module's documented helpers. Every asset is a
local fixture reached over a `file://` base, so nothing here touches the network.
"""

import hashlib
import io
import json
import os
import struct
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import prepare_payload as pp  # noqa: E402

VERSION = "v0.20.0"
PLATFORM = "x86_64-pc-windows-msvc"
WEB_INDEX = """<!DOCTYPE html>
<html><head>
<link rel="icon" href="./wordcraft.app.ico"/>
<script type="module" src="./app-ABC.js"></script>
</head><body><canvas id="wordcraft_canvas"></canvas></body></html>
"""


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def make_ico(pngs):
    """A real .ico container holding PNG entries (what the upstream web zip ships)."""
    header = struct.pack("<HHH", 0, 1, len(pngs))
    offset = 6 + 16 * len(pngs)
    entries = b""
    blobs = b""
    for png in pngs:
        entries += struct.pack("<BBBBHHII", 0, 0, 0, 0, 1, 32, len(png), offset + len(blobs))
        blobs += png
    return header + entries + blobs


def tiny_png(tag):
    """A minimal PNG-looking blob (magic + tag); the extractor only checks the magic."""
    return b"\x89PNG\r\n\x1a\n" + tag


BIG_ICON_PNG = tiny_png(b"256x256" + b"x" * 200)


def make_web_zip(path, index_html=WEB_INDEX, top="wordcraft-web-0.20.0", with_ico=True):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(f"{top}/", b"")
        z.writestr(f"{top}/index.html", index_html)
        z.writestr(f"{top}/app-ABC.js", b"console.log('wordcraft');\n")
        if with_ico:
            z.writestr(f"{top}/wordcraft.app.ico", make_ico([tiny_png(b"16x16"), BIG_ICON_PNG]))
        z.writestr(f"{top}/snippets/eframe-1234/inline0.js", b"export {};\n")
    return path


def make_cli_zip(path, binary="wordcraft-cli.exe", top="wordcraft-0.20.0-windows-x64-portable"):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(f"{top}/", b"")
        z.writestr(f"{top}/{binary}", b"MZ fake wordcraft cli")
        z.writestr(f"{top}/wordcraft.exe", b"MZ fake wordcraft desktop")
        z.writestr(f"{top}/NOTICE", b"notice\n")
    return path


def make_cli_tar(path, binary="wordcraft-cli", top="wordcraft-0.20.0-linux-x86_64"):
    with tarfile.open(path, "w:gz") as tf:
        for name, data, mode in (
            (f"{top}/bin/{binary}", b"\x7fELF fake wordcraft cli", 0o755),
            (f"{top}/bin/wordcraft", b"\x7fELF fake wordcraft desktop", 0o755),
            (f"{top}/share/README", b"docs\n", 0o644),
        ):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = mode
            tf.addfile(info, io.BytesIO(data))
    return path


class Fixture:
    """A throwaway repo root plus mirror/release asset trees."""

    def __init__(self, tmpdir, platform=PLATFORM, web_index=WEB_INDEX):
        self.root = Path(tmpdir) / "repo"
        self.root.mkdir(parents=True)
        self.mirror = Path(tmpdir) / "mirror"
        self.release = Path(tmpdir) / "release"
        for base in (self.mirror, self.release):
            (base / "prebuild" / "wordcraft" / VERSION).mkdir(parents=True, exist_ok=True)
        self.platform = platform
        self.logs = []

        if platform == "x86_64-unknown-linux-gnu":
            cli_name, cli_path = "wordcraft-0.20.0-linux-x86_64.tar.gz", make_cli_tar(
                Path(tmpdir) / "cli.tar.gz"
            )
        else:
            cli_name, cli_path = "wordcraft-0.20.0-windows-x64-portable.zip", make_cli_zip(
                Path(tmpdir) / "cli.zip"
            )
        web_name, web_path = "wordcraft-web-0.20.0.zip", make_web_zip(
            Path(tmpdir) / "web.zip", index_html=web_index
        )

        self.web_entry = {
            "name": web_name,
            "sha256": sha256_of(web_path),
            "size": web_path.stat().st_size,
        }
        self.cli_entry = {
            "platforms": [platform],
            "name": cli_name,
            "sha256": sha256_of(cli_path),
            "size": cli_path.stat().st_size,
        }
        self.prebuild = {
            "version": VERSION,
            "release_base": self.release.as_uri(),
            "sums_asset": "SHA256SUMS.txt",
            "sums_sha256": None,
            "web": self.web_entry,
            "cli": [self.cli_entry],
        }
        self.publish(web_path, cli_path)

    def publish(self, web_path, cli_path, mirror=True, release=True):
        pairs = ((Path(web_path), self.web_entry["name"]), (Path(cli_path), self.cli_entry["name"]))
        for path, asset_name in pairs:
            if mirror:
                dst = self.mirror / "prebuild" / "wordcraft" / VERSION / asset_name
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_bytes(path.read_bytes())
            if release:
                dst = self.release / asset_name
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_bytes(path.read_bytes())

    def write_prebuild(self, prebuild=None):
        path = self.root / "prebuild.json"
        path.write_text(json.dumps(prebuild or self.prebuild, indent=2), encoding="utf-8")
        return path

    def write_sums(self, entries):
        lines = "".join(f"{digest}  {name}\n" for name, digest in sorted(entries.items()))
        sums = self.release / "SHA256SUMS.txt"
        sums.parent.mkdir(parents=True, exist_ok=True)
        sums.write_bytes(lines.encode("utf-8"))
        return hashlib.sha256(lines.encode("utf-8")).hexdigest()

    def env(self, **extra):
        env = {
            "WORDCRAFT_PREBUILD_BASE": self.mirror.as_uri(),
            "WORDCRAFT_RELEASE_BASE": self.release.as_uri(),
        }
        env.update(extra)
        return env

    def run(self, *args, **env_extra):
        return pp.main(
            ["--root", str(self.root), "--platform", self.platform, *args],
            env=self.env(**env_extra),
            log=self.logs.append,
        )

    # --- payload inspection helpers ---
    @property
    def web_dir(self):
        return self.root / "package" / "payload" / "web"

    @property
    def bin_dir(self):
        return self.root / "package" / "payload" / "bin"

    def cache_dir(self):
        return self.root / ".cache" / "prebuild" / VERSION


class PrepareWebAndCliTest(unittest.TestCase):
    def test_web_zip_members_are_flattened_to_the_payload_root(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()

            self.assertEqual(fx.run(), 0)

            self.assertTrue((fx.web_dir / "index.html").is_file())
            self.assertTrue((fx.web_dir / "app-ABC.js").is_file())
            self.assertTrue((fx.web_dir / "snippets" / "eframe-1234" / "inline0.js").is_file())
            self.assertFalse((fx.web_dir / "wordcraft-web-0.20.0").exists())

    def test_platform_cli_lands_beside_the_plugin_binary_without_clobbering_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()
            (fx.bin_dir).mkdir(parents=True, exist_ok=True)
            (fx.bin_dir / "wordcraft.exe").write_bytes(b"plugin backend")
            (fx.bin_dir / "wordcraft-cli.exe").write_bytes(b"stale cli")
            (fx.web_dir).mkdir(parents=True, exist_ok=True)
            (fx.web_dir / "stale.txt").write_text("stale", encoding="utf-8")

            self.assertEqual(fx.run(), 0)

            self.assertEqual((fx.bin_dir / "wordcraft.exe").read_bytes(), b"plugin backend")
            self.assertEqual((fx.bin_dir / "wordcraft-cli.exe").read_bytes(), b"MZ fake wordcraft cli")
            self.assertFalse((fx.web_dir / "stale.txt").exists())
            # the desktop launcher inside the portable zip is not a CLI asset
            self.assertFalse((fx.bin_dir / "wordcraft").exists())

    def test_linux_tar_gz_cli_is_extracted_by_member_name(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp, platform="x86_64-unknown-linux-gnu")
            fx.write_prebuild()

            self.assertEqual(fx.run(), 0)

            self.assertTrue((fx.bin_dir / "wordcraft-cli").is_file())
            self.assertFalse((fx.bin_dir / "wordcraft").exists())
            self.assertFalse((fx.bin_dir / "wordcraft-cli.exe").exists())


class PrepareVerificationTest(unittest.TestCase):
    def test_sha256_mismatch_aborts_before_touching_the_payload(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.prebuild["web"]["sha256"] = "0" * 64
            fx.write_prebuild()
            fx.web_dir.mkdir(parents=True, exist_ok=True)
            (fx.web_dir / "stale.txt").write_text("keep me", encoding="utf-8")

            self.assertNotEqual(fx.run(), 0)

            self.assertTrue((fx.web_dir / "stale.txt").exists())
            self.assertFalse((fx.bin_dir / "wordcraft-cli.exe").exists())
            self.assertTrue(any("sha256" in line for line in fx.logs))

    def test_size_mismatch_aborts_before_touching_the_payload(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.prebuild["cli"][0]["size"] = fx.prebuild["cli"][0]["size"] + 1
            fx.write_prebuild()

            self.assertNotEqual(fx.run(), 0)

            self.assertFalse(fx.bin_dir.exists())
            self.assertTrue(any("size" in line for line in fx.logs))


class PrepareCacheAndMirrorTest(unittest.TestCase):
    def test_cache_hit_skips_every_download(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()
            cache = fx.cache_dir()
            cache.mkdir(parents=True, exist_ok=True)
            for name in (fx.web_entry["name"], fx.cli_entry["name"]):
                src = fx.mirror / "prebuild" / "wordcraft" / VERSION / name
                (cache / name).write_bytes(src.read_bytes())
            # wipe both remote trees: a cache hit must not need either
            for base in (fx.mirror, fx.release):
                for path in (base).rglob("*.zip"):
                    path.unlink()

            self.assertEqual(fx.run(), 0)

            self.assertTrue((fx.web_dir / "index.html").is_file())
            self.assertFalse(any("fallback" in line.lower() for line in fx.logs))

    def test_missing_cache_downloads_from_the_mirror_first(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()

            self.assertEqual(fx.run(), 0)

            self.assertFalse(any("fallback" in line.lower() for line in fx.logs))
            self.assertTrue((fx.cache_dir() / fx.web_entry["name"]).is_file())

    def test_mirror_miss_falls_back_to_the_release_base_and_says_so(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()
            for path in (fx.mirror).rglob("*.zip"):
                path.unlink()

            self.assertEqual(fx.run(), 0)

            fallback_lines = [line for line in fx.logs if "fallback" in line.lower()]
            self.assertTrue(fallback_lines, fx.logs)
            self.assertTrue(any(fx.release.as_uri() in line for line in fallback_lines))
            self.assertTrue((fx.web_dir / "index.html").is_file())


class IndexHtmlReferenceTest(unittest.TestCase):
    def test_absolute_asset_references_are_rewritten_to_relative_ones(self):
        absolute_index = (
            '<!DOCTYPE html><html><head>'
            '<script type="module" src="/app-ABC.js"></script>'
            '<link rel="icon" href="/wordcraft.app.ico"/></head>'
            '<body><canvas id="wordcraft_canvas"></canvas></body></html>\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp, web_index=absolute_index)
            fx.write_prebuild()

            self.assertEqual(fx.run(), 0)

            html = (fx.web_dir / "index.html").read_text(encoding="utf-8")
            self.assertIn('src="./app-ABC.js"', html)
            self.assertIn('href="./wordcraft.app.ico"', html)
            self.assertNotIn('src="/app-ABC.js"', html)
            self.assertTrue(any("index.html" in line for line in fx.logs))

    def test_protocol_relative_references_are_left_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp, web_index='<script src="//cdn.example.com/x.js"></script>')
            fx.write_prebuild()

            self.assertEqual(fx.run(), 0)

            html = (fx.web_dir / "index.html").read_text(encoding="utf-8")
            self.assertIn('src="//cdn.example.com/x.js"', html)

    def test_relative_index_html_needs_no_rewrite(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()

            self.assertEqual(fx.run(), 0)

            self.assertEqual((fx.web_dir / "index.html").read_text(encoding="utf-8"), WEB_INDEX)
            self.assertFalse(any("rewrote" in line.lower() for line in fx.logs), fx.logs)


class SkipPrebuildTest(unittest.TestCase):
    def test_skip_prebuild_writes_a_standalone_hint_page(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()

            self.assertEqual(fx.run(WORDCRAFT_SKIP_PREBUILD="1"), 0)

            index = fx.web_dir / "index.html"
            self.assertTrue(index.is_file())
            html = index.read_text(encoding="utf-8")
            self.assertIn("prebuild", html.lower())
            self.assertIn("WORDCRAFT_SKIP_PREBUILD", html)
            self.assertNotIn("<script", html.lower())
            self.assertFalse(any(fx.web_dir.rglob("*.wasm")))
            self.assertFalse((fx.bin_dir / "wordcraft-cli.exe").exists())

    def test_skip_prebuild_needs_no_network_at_all(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()
            for base in (fx.mirror, fx.release):
                for path in (base).rglob("*.zip"):
                    path.unlink()

            self.assertEqual(fx.run(WORDCRAFT_SKIP_PREBUILD="1"), 0)
            self.assertFalse(fx.cache_dir().exists())


class PinPrebuildTest(unittest.TestCase):
    def _unpinned(self, fx):
        prebuild = json.loads(json.dumps(fx.prebuild))
        for entry in (prebuild["web"], prebuild["cli"][0]):
            entry["sha256"] = None
            entry["size"] = None
        return prebuild

    def test_pin_records_digests_that_match_the_upstream_sums(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            sums_sha = fx.write_sums(
                {
                    fx.web_entry["name"]: fx.web_entry["sha256"],
                    fx.cli_entry["name"]: fx.cli_entry["sha256"],
                }
            )
            prebuild = self._unpinned(fx)
            prebuild["sums_sha256"] = sums_sha
            path = fx.write_prebuild(prebuild)

            self.assertEqual(fx.run("--pin"), 0)

            written = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(written["web"]["sha256"], fx.web_entry["sha256"])
            self.assertEqual(written["web"]["size"], fx.web_entry["size"])
            self.assertEqual(written["cli"][0]["sha256"], fx.cli_entry["sha256"])
            self.assertEqual(written["cli"][0]["size"], fx.cli_entry["size"])
            self.assertFalse((fx.web_dir).exists())

    def test_pin_refuses_to_write_when_an_asset_digest_is_wrong(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            sums_sha = fx.write_sums(
                {
                    fx.web_entry["name"]: fx.web_entry["sha256"],
                    fx.cli_entry["name"]: "f" * 64,
                }
            )
            prebuild = self._unpinned(fx)
            prebuild["sums_sha256"] = sums_sha
            path = fx.write_prebuild(prebuild)
            before = path.read_text(encoding="utf-8")

            self.assertNotEqual(fx.run("--pin"), 0)

            self.assertEqual(path.read_text(encoding="utf-8"), before)
            self.assertTrue(any("cli" in line or fx.cli_entry["name"] in line for line in fx.logs))

    def test_pin_refuses_when_the_sums_file_itself_is_not_the_pinned_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_sums({fx.web_entry["name"]: fx.web_entry["sha256"]})
            prebuild = self._unpinned(fx)
            prebuild["sums_sha256"] = "a" * 64
            path = fx.write_prebuild(prebuild)
            before = path.read_text(encoding="utf-8")

            self.assertNotEqual(fx.run("--pin"), 0)

            self.assertEqual(path.read_text(encoding="utf-8"), before)
            self.assertTrue(any("SHA256SUMS" in line for line in fx.logs))


class _FakeSecretResponse:
    status = 200

    def __init__(self, payload):
        self.raw = json.dumps(payload).encode("utf-8")

    def read(self, limit):
        return self.raw[:limit]

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False


class _FakeSecretOpener:
    def __init__(self, payload):
        self.response = _FakeSecretResponse(payload)
        self.request = None

    def open(self, request, timeout=None):
        self.request = request
        return self.response


class HostSecretLookupTest(unittest.TestCase):
    def test_bare_domain_uses_http_and_only_domain_leaves_the_helper(self):
        opener = _FakeSecretOpener(
            {
                "id": "qiniu",
                "ak": "FAKE-AK",
                "sk": "FAKE-SK",
                "items": {"domain": "cdn.example.test", "ak": "FAKE-AK", "sk": "FAKE-SK"},
            }
        )
        logs = []
        with mock.patch.object(pp.urllib.request, "build_opener", return_value=opener):
            base = pp.secret_mirror_base({}, logs.append)

        self.assertEqual(base, "http://cdn.example.test")
        self.assertEqual(opener.request.get_method(), "POST")
        self.assertEqual(opener.request.get_header("X-svcd-csrf"), "1")
        body = json.loads(opener.request.data.decode("utf-8"))
        self.assertEqual(body, {"name": "secret.get", "arguments": {"id": "qiniu"}})
        self.assertFalse(any("FAKE-AK" in line or "FAKE-SK" in line for line in logs))

    def test_explicit_scheme_is_kept(self):
        opener = _FakeSecretOpener({"items": {"domain": "https://cdn.example.test/"}})
        with mock.patch.object(pp.urllib.request, "build_opener", return_value=opener):
            base = pp.secret_mirror_base({}, [].append)
        self.assertEqual(base, "https://cdn.example.test")

    def test_remote_secret_api_is_rejected_before_any_request(self):
        logs = []
        with mock.patch.object(pp.urllib.request, "build_opener") as build:
            base = pp.secret_mirror_base(
                {"WORDCRAFT_SECRET_API": "https://example.test/api/v1/call"}, logs.append
            )
        self.assertIsNone(base)
        build.assert_not_called()
        self.assertTrue(any("loopback" in line for line in logs))

    def test_main_uses_secret_domain_when_prebuild_base_is_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()
            env = fx.env()
            env.pop("WORDCRAFT_PREBUILD_BASE")
            with mock.patch.object(pp, "secret_mirror_base", return_value=fx.mirror.as_uri()) as lookup:
                code = pp.main(
                    ["--root", str(fx.root), "--platform", fx.platform],
                    env=env,
                    log=fx.logs.append,
                )
            self.assertEqual(code, 0)
            lookup.assert_called_once()
            self.assertTrue((fx.web_dir / "index.html").is_file())
            self.assertFalse(any("fallback" in line.lower() for line in fx.logs))


class UnsupportedPlatformTest(unittest.TestCase):
    def test_unknown_platform_is_reported_not_guessed(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.write_prebuild()

            code = pp.main(
                ["--root", str(fx.root), "--platform", "riscv64-unknown-linux-gnu"],
                env=fx.env(),
                log=fx.logs.append,
            )

            self.assertNotEqual(code, 0)
            self.assertTrue(any("riscv64-unknown-linux-gnu" in line for line in fx.logs))


if __name__ == "__main__":
    unittest.main()
