"""Contract tests for the pinned `prebuild.json` (offline, no network).

`prebuild.json` pins the upstream PdfCraft v0.23.2 assets: which release files
map to which cargo target triple, and the sha256 the release publishes for each
of them. These cases lock the shape the mirror/build tooling relies on and make
sure no digest is invented or left blank.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
PREBUILD = REPO / "prebuild.json"
SCRIPTS = REPO / "scripts"

PINNED_VERSION = "v0.23.2"
PINNED_RELEASE_BASE = "https://github.com/storytold/pdfcraft/releases/download/v0.23.2"

# The four platforms the plugin ships (operator decision: win-linux-mac).
PLATFORMS = {
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
}

# Asset names as measured on the upstream release page for v0.23.2.
# Windows portable zip only (we lift pdfcraft-cli.exe out of it), the CLI-only
# Linux tarball, the macOS *universal* CLI zip, and the WebASM static site.
WINDOWS_ASSET = "pdfcraft-0.23.2-windows-x64-portable.zip"
LINUX_ASSET = "pdfcraft-cli-0.23.2-linux-x86_64.tar.gz"
MACOS_ASSET = "pdfcraft-cli-0.23.2-macos-universal.zip"
WEB_ASSET = "pdfcraft-web-0.23.2.zip"

HEX = set("0123456789abcdef")


def load_prebuild() -> dict:
    return json.loads(PREBUILD.read_text(encoding="utf-8"))


class PrebuildShapeTest(unittest.TestCase):
    def setUp(self):
        self.prebuild = load_prebuild()

    def test_it_pins_the_upstream_version_and_release_base(self):
        self.assertEqual(self.prebuild["version"], PINNED_VERSION)
        self.assertEqual(self.prebuild["release_base"], PINNED_RELEASE_BASE)

    def test_the_sums_asset_and_its_own_digest_are_pinned(self):
        self.assertEqual(self.prebuild["sums_asset"], "SHA256SUMS.txt")
        digest = self.prebuild["sums_sha256"]
        self.assertEqual(len(digest), 64)
        self.assertTrue(set(digest) <= HEX, "sums_sha256 不是小写十六进制")

    def test_every_cli_entry_pins_a_name_platforms_and_a_real_sha256(self):
        entries = self.prebuild["cli"]
        self.assertIsInstance(entries, list)
        self.assertTrue(entries)
        seen = set()
        for entry in entries:
            self.assertNotIn(entry["name"], seen, "资产名重复：%s" % entry["name"])
            seen.add(entry["name"])
            self.assertTrue(entry["platforms"], "%s 没有平台" % entry["name"])
            digest = entry["sha256"]
            self.assertEqual(len(digest), 64, entry["name"])
            self.assertTrue(set(digest) <= HEX, "%s 的 sha256 不是小写十六进制" % entry["name"])
            if "size" in entry:
                self.assertIsInstance(entry["size"], int)
                self.assertGreater(entry["size"], 0)

    def test_the_web_asset_is_pinned_too(self):
        web = self.prebuild["web"]
        self.assertEqual(web["name"], WEB_ASSET)
        self.assertEqual(len(web["sha256"]), 64)
        self.assertTrue(set(web["sha256"]) <= HEX)
        if "size" in web:
            self.assertIsInstance(web["size"], int)
            self.assertGreater(web["size"], 0)

    def test_the_four_shipped_platforms_are_each_covered_exactly_once(self):
        covered = {}
        for entry in self.prebuild["cli"]:
            for platform in entry["platforms"]:
                self.assertNotIn(
                    platform,
                    covered,
                    "%s 被多个资产覆盖：%s / %s" % (platform, covered.get(platform), entry["name"]),
                )
                covered[platform] = entry["name"]
        self.assertEqual(set(covered), PLATFORMS)

    def test_the_asset_names_are_the_measured_upstream_ones(self):
        by_platform = {
            platform: entry["name"]
            for entry in self.prebuild["cli"]
            for platform in entry["platforms"]
        }
        self.assertEqual(by_platform["x86_64-pc-windows-msvc"], WINDOWS_ASSET)
        self.assertEqual(by_platform["x86_64-unknown-linux-gnu"], LINUX_ASSET)
        # Upstream ships one *universal* macOS CLI zip: both darwin triples share it.
        self.assertEqual(by_platform["x86_64-apple-darwin"], MACOS_ASSET)
        self.assertEqual(by_platform["aarch64-apple-darwin"], MACOS_ASSET)

    def test_no_desktop_gui_or_musl_asset_is_pinned(self):
        names = [entry["name"] for entry in self.prebuild["cli"]] + [self.prebuild["web"]["name"]]
        for name in names:
            for forbidden in (".msi", ".dmg", ".AppImage", ".deb", ".rpm", ".flatpak", "musl", "riscv", "aarch64-linux"):
                self.assertNotIn(forbidden, name, "不该钉桌面/ musl 资产：%s" % name)
        platforms = {p for entry in self.prebuild["cli"] for p in entry["platforms"]}
        self.assertFalse([p for p in platforms if "musl" in p or "armv7" in p])


class DerivedManifestTest(unittest.TestCase):
    """`prebuild_mirror.py manifest` must agree with prebuild.json, field by field."""

    def _manifest(self):
        env = {key: value for key, value in os.environ.items() if not key.startswith("QINIU_")}
        env["PYTHONIOENCODING"] = "utf-8"
        env["PYTHONDONTWRITEBYTECODE"] = "1"  # 跑完仓库里不留 __pycache__
        result = subprocess.run(
            [sys.executable, str(SCRIPTS / "prebuild_mirror.py"), "manifest"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout)

    def test_the_derived_manifest_mirrors_the_pinned_assets(self):
        prebuild = load_prebuild()
        manifest = self._manifest()

        self.assertEqual(manifest["schema"], 1)
        self.assertEqual(manifest["prefix"], "prebuild/pdfcraft")
        self.assertEqual(manifest["version"], prebuild["version"])
        self.assertEqual(manifest["tag"], prebuild["version"])
        self.assertEqual(manifest["source"], "https://github.com/storytold/pdfcraft")
        self.assertEqual(manifest["releaseUrl"], prebuild["release_base"] + "/")

        expected = {prebuild["web"]["name"]: prebuild["web"]["sha256"]}
        for entry in prebuild["cli"]:
            expected[entry["name"]] = entry["sha256"]
        expected[prebuild["sums_asset"]] = prebuild["sums_sha256"]

        got = {entry["name"]: entry["sha256"] for entry in manifest["files"]}
        self.assertEqual(got, expected)
        self.assertEqual(len(manifest["files"]), len(expected), "清单里有重复条目")

        roles = {entry["name"]: entry["role"] for entry in manifest["files"]}
        self.assertEqual(roles[prebuild["web"]["name"]], "web")
        self.assertEqual(roles[prebuild["sums_asset"]], "sums")
        for entry in prebuild["cli"]:
            self.assertEqual(roles[entry["name"]], "cli")

    def test_size_stays_out_of_the_manifest_when_prebuild_json_does_not_pin_it(self):
        prebuild = load_prebuild()
        manifest = self._manifest()
        by_name = {entry["name"]: entry for entry in manifest["files"]}
        for entry in [prebuild["web"]] + list(prebuild["cli"]):
            pinned_size = entry.get("size")
            if pinned_size is None:
                self.assertNotIn("size", by_name[entry["name"]])
            else:
                self.assertEqual(by_name[entry["name"]]["size"], pinned_size)


if __name__ == "__main__":
    unittest.main()
