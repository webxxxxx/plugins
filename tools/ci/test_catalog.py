#!/usr/bin/env python3
"""Catalog enrichment: the release row keeps its identity, the manifest adds
the display fields, and a version mismatch never borrows the wrong metadata.

Run from `tools/ci`: `python3 -m unittest -q test_catalog`.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / ".github" / "scripts" / "update_plugin_list.py"
SPEC = importlib.util.spec_from_file_location("update_plugin_list", SCRIPT)
assert SPEC and SPEC.loader
catalog = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(catalog)

PNG = b"\x89PNG\r\n\x1a\n" + b"\x00" * 32


def row(plugin: str, version: str, platform: str = "x86_64-unknown-linux-musl") -> dict[str, object]:
    return {
        "plugin": plugin,
        "version": version,
        "platform": platform,
        "device": "",
        "file": f"{plugin}-{version}-{platform}.spk",
        "size": 1024,
        "url": f"https://example.com/{plugin}-{version}-{platform}.spk",
        "published_at": "2026-11-28T00:00:00Z",
    }


def manifest(version: str, extras: dict[str, object] | None = None) -> dict[str, object]:
    value: dict[str, object] = {
        "schema": 1,
        "id": "demo",
        "name": "演示插件",
        "version": version,
        "desc": "一句话简介",
        "platform": "x86_64-unknown-linux-musl",
        "protocol": 2,
        "exec": {"path": "payload/bin/demo"},
        "icons": {"png": "payload/icons/icon.png"},
        "author": {"name": "张三", "url": "https://example.com/zhang"},
        "homepage": "https://example.com/demo",
        "detailUrl": "https://example.com/demo/README.md",
        "license": "MIT",
        "files": [],
    }
    value.update(extras or {})
    return value


class CatalogEnrichment(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        package = self.root / "plugins" / "demo" / "package"
        (package / "payload" / "icons").mkdir(parents=True)
        (package / "payload" / "icons" / "icon.png").write_bytes(PNG)
        (package / "manifest.json").write_text(json.dumps(manifest("1.0.0")), encoding="utf-8")
        self.icons = self.root / "docs" / "icons"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_a_matching_manifest_adds_display_fields_and_a_content_addressed_icon(self) -> None:
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)

        self.assertEqual(len(rows), 1)
        item = rows[0]
        self.assertEqual(item["plugin"], "demo")
        self.assertEqual(item["id"], "demo")
        self.assertEqual(item["name"], "演示插件")
        self.assertEqual(item["desc"], "一句话简介")
        self.assertEqual(item["author"], {"name": "张三", "url": "https://example.com/zhang"})
        self.assertEqual(item["homepage"], "https://example.com/demo")
        self.assertEqual(item["detailUrl"], "https://example.com/demo/README.md")
        self.assertEqual(item["license"], "MIT")
        self.assertEqual(item["ui"], False)
        self.assertEqual(item["publisher"]["vendorId"], "webxxxxx")

        icon = item["icon"]
        self.assertTrue(icon.startswith("icons/demo-"), icon)
        self.assertTrue((self.root / "docs" / icon).is_file())
        # Same bytes -> same name, so a re-run does not churn the repository.
        again = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertEqual(again[0]["icon"], icon)

    def test_a_declared_ui_marks_the_row_for_the_ui_default_icon(self) -> None:
        package = self.root / "plugins" / "demo" / "package"
        (package / "manifest.json").write_text(
            json.dumps(
                manifest("1.0.0", {"ui": {"type": "web", "entry": "index.html"}})
            ),
            encoding="utf-8",
        )
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertEqual(rows[0]["ui"], True)

    def test_headerless_ui_is_not_a_ui_surface(self) -> None:
        package = self.root / "plugins" / "demo" / "package"
        (package / "manifest.json").write_text(
            json.dumps(manifest("1.0.0", {"ui": {"type": "headerless"}})),
            encoding="utf-8",
        )
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertEqual(rows[0]["ui"], False)

    def test_a_version_mismatch_carries_the_previous_row_forward(self) -> None:
        sources = catalog.load_sources(self.root)
        previous_row = row("demo", "0.9.0")
        previous_row.update({"desc": "旧版简介", "icon": "icons/demo-00000000.png"})
        previous = {catalog.row_key(previous_row): previous_row}

        # The checkout is at 1.0.0; the released row is the older 0.9.0.
        rows = catalog.enrich_rows([row("demo", "0.9.0")], sources, previous, self.icons)
        self.assertEqual(rows[0]["desc"], "旧版简介")
        self.assertEqual(rows[0]["icon"], "icons/demo-00000000.png")
        self.assertNotIn("homepage", rows[0])

    def test_a_row_without_a_manifest_keeps_only_the_release_facts(self) -> None:
        rows = catalog.enrich_rows([row("demo", "1.0.0")], {}, {}, self.icons)
        item = rows[0]
        self.assertNotIn("icon", item)
        self.assertNotIn("name", item)
        self.assertEqual(item["publisher"]["vendorId"], "webxxxxx")

    def test_an_icon_outside_the_package_is_rejected(self) -> None:
        package = self.root / "plugins" / "demo" / "package"
        (package / "manifest.json").write_text(
            json.dumps(manifest("1.0.0", {"icons": {"png": "../../secret.png"}})),
            encoding="utf-8",
        )
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertNotIn("icon", rows[0])

    def test_an_svg_icon_is_the_fallback_when_no_png_is_declared(self) -> None:
        package = self.root / "plugins" / "demo" / "package"
        (package / "payload" / "web").mkdir(parents=True)
        (package / "payload" / "web" / "icon.svg").write_bytes(
            b'<svg xmlns="http://www.w3.org/2000/svg"></svg>'
        )
        (package / "manifest.json").write_text(
            json.dumps(
                manifest("1.0.0", {"icons": {"svg": "payload/web/icon.svg"}})
            ),
            encoding="utf-8",
        )
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertTrue(rows[0]["icon"].startswith("icons/demo-"), rows[0]["icon"])
        self.assertTrue(rows[0]["icon"].endswith(".svg"))

    def test_an_svg_icon_is_hashed_after_lf_normalisation(self) -> None:
        package = self.root / "plugins" / "demo" / "package"
        (package / "payload" / "web").mkdir(parents=True)
        source = b'<svg xmlns="http://www.w3.org/2000/svg">\r\n</svg>\r\n'
        (package / "payload" / "web" / "icon.svg").write_bytes(source)
        (package / "manifest.json").write_text(
            json.dumps(manifest("1.0.0", {"icons": {"svg": "payload/web/icon.svg"}})),
            encoding="utf-8",
        )

        rows = catalog.enrich_rows(
            [row("demo", "1.0.0")], catalog.load_sources(self.root), {}, self.icons
        )
        normalised = source.replace(b"\r\n", b"\n")
        expected = f"icons/demo-{hashlib.sha256(normalised).hexdigest()[:8]}.svg"
        self.assertEqual(rows[0]["icon"], expected)
        self.assertEqual((self.root / "docs" / expected).read_bytes(), normalised)

        # A Windows checkout (CRLF) and a Linux checkout (LF) name the same
        # file; the second run must not add a duplicate.
        again = catalog.enrich_rows(
            [row("demo", "1.0.0")], catalog.load_sources(self.root), {}, self.icons
        )
        self.assertEqual(again[0]["icon"], expected)
        self.assertEqual(len(list(self.icons.iterdir())), 1)

    def test_icons_no_row_references_are_pruned(self) -> None:
        self.icons.mkdir(parents=True, exist_ok=True)
        stale = self.icons / "demo-00000000.svg"
        stale.write_bytes(b"<svg/>")
        note = self.icons / "README.txt"
        note.write_text("not an icon", encoding="utf-8")

        rows = catalog.enrich_rows(
            [row("demo", "1.0.0")], catalog.load_sources(self.root), {}, self.icons
        )
        self.assertFalse(stale.exists())
        self.assertTrue(note.exists())
        self.assertTrue((self.root / "docs" / rows[0]["icon"]).is_file())

    def test_author_allows_spaces_but_not_control_characters(self) -> None:
        self.assertEqual(
            catalog.author_field({"author": {"name": "Jane Doe"}}), {"name": "Jane Doe"}
        )
        self.assertIsNone(catalog.author_field({"author": {"name": "a\nb"}}))
        self.assertIsNone(catalog.author_field({"author": {"name": "   "}}))

    def test_the_document_and_markdown_keep_their_contract(self) -> None:
        rows = catalog.enrich_rows([row("demo", "1.0.0")], {}, {}, self.icons)
        document = catalog.build_document(rows, "webxxxxx/plugins")
        self.assertEqual(document["schema"], 1)
        self.assertEqual(document["packages"], rows)
        self.assertEqual(document["publisher"]["vendorId"], "webxxxxx")

        markdown = catalog.render_markdown("webxxxxx/plugins", rows)
        self.assertIn("| 插件 | 版本 | 平台 | 大小 | 下载地址 |", markdown)
        self.assertIn("| demo | 1.0.0 |", markdown)
        self.assertIn("[demo-1.0.0-", markdown)


if __name__ == "__main__":
    unittest.main()
