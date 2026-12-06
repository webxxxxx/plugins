#!/usr/bin/env python3
"""The Qiniu index is rebuilt from the bucket listing; the display fields come
from the catalog (or the previous index). These checks pin that merge so a
mirror run cannot strip a name, icon or detail URL a row already had.

Run from `tools/ci`: `python3 -m unittest -q test_qiniu_catalog`.
"""

from __future__ import annotations

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / ".github" / "scripts" / "sync_qiniu.py"
SPEC = importlib.util.spec_from_file_location("sync_qiniu", SCRIPT)
assert SPEC and SPEC.loader
mirror = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mirror)


def catalog_row() -> dict[str, object]:
    return {
        "plugin": "demo",
        "version": "1.0.0",
        "platform": "x86_64-unknown-linux-gnu",
        "device": None,
        "id": "demo",
        "name": "演示",
        "desc": "一句话",
        "ui": True,
        "author": {"name": "张三"},
        "publisher": {"name": "webxxxxx"},
        "homepage": "https://example.com/demo",
        "detailUrl": "https://example.com/demo/README.md",
        "license": "MIT",
        "category": "tools",
        "icon": "icons/demo-abc.svg",
        "size": 1024,
        "url": "https://example.com/demo-1.0.0.spk",
    }


class IconPrune(unittest.TestCase):
    def test_only_unreferenced_icons_under_the_prefix_are_removed(self) -> None:
        icons = [{"key": "icons/demo-new.svg"}]
        existing = [
            "icons/demo-new.svg",
            "icons/demo-old.svg",
            "index.json",
            "demo-1.0.0.spk",
        ]
        self.assertEqual(
            mirror.stale_icon_keys(existing, icons),
            ["icons/demo-old.svg"],
        )


class QiniuCatalogMerge(unittest.TestCase):
    def test_display_fields_are_extracted_by_release_identity(self) -> None:
        catalog = mirror.catalog_from_document({"packages": [catalog_row()]})
        key = ("demo", "1.0.0", "x86_64-unknown-linux-gnu", "")
        self.assertIn(key, catalog)
        self.assertEqual(catalog[key]["name"], "演示")
        self.assertEqual(catalog[key]["icon"], "icons/demo-abc.svg")
        # Identity, size and URL stay the bucket's; they are not display fields.
        self.assertNotIn("size", catalog[key])
        self.assertNotIn("url", catalog[key])

    def test_malformed_rows_are_ignored(self) -> None:
        catalog = mirror.catalog_from_document(
            {"packages": [{"plugin": "demo"}, "not an object", {"version": "1.0.0"}]}
        )
        self.assertEqual(catalog, {})

    def test_the_index_merges_the_catalog_into_matching_rows(self) -> None:
        root_items = [
            {
                "key": "demo-1.0.0-x86_64-unknown-linux-gnu.spk",
                "fsize": 1024,
                "putTime": 0,
            },
            {
                "key": "other-1.0.0-x86_64-unknown-linux-gnu.spk",
                "fsize": 2048,
                "putTime": 0,
            },
        ]
        catalog = mirror.catalog_from_document({"packages": [catalog_row()]})
        document = json.loads(
            mirror.render_index(
                root_items, "https://dl.example.com", "webxxxxx/plugins", {}, catalog
            )
        )
        self.assertEqual(document["packages"][0]["name"], "演示")
        self.assertEqual(document["packages"][0]["icon"], "icons/demo-abc.svg")
        self.assertEqual(document["packages"][0]["ui"], True)
        # The category is what the store's category filter reads; losing it in
        # the merge silently broke the filter (the bar showed, nothing matched).
        self.assertEqual(document["packages"][0]["category"], "tools")
        self.assertEqual(document["packages"][0]["url"], "https://dl.example.com/demo-1.0.0-x86_64-unknown-linux-gnu.spk")
        # A package with no catalog row still lists with the facts a name carries.
        self.assertNotIn("name", document["packages"][1])

    def test_the_core_index_keeps_only_core_rows_from_the_same_listing(self) -> None:
        root_items = [
            {"key": "demo-1.0.0-x86_64-unknown-linux-gnu.spk", "fsize": 1024, "putTime": 0},
            {"key": "mcp-0.1.0-x86_64-unknown-linux-gnu.spk", "fsize": 2048, "putTime": 0},
            {"key": "core.json", "fsize": 32, "putTime": 0},
        ]
        core_row = {
            **catalog_row(),
            "plugin": "mcp",
            "version": "0.1.0",
            "kind": "core",
            "name": "MCP 出站客户端",
        }
        catalog = mirror.catalog_from_document({"packages": [catalog_row(), core_row]})
        core = json.loads(
            mirror.render_core_index(
                root_items, "https://dl.example.com", "webxxxxx/plugins", {}, catalog
            )
        )
        self.assertEqual([row["plugin"] for row in core["packages"]], ["mcp"])
        self.assertEqual(core["packages"][0]["name"], "MCP 出站客户端")
        self.assertEqual(core["base_url"], "https://dl.example.com")
        self.assertEqual(core["sums_url"], "https://dl.example.com/SHA256SUMS")
        # `index.json` is untouched: it still lists every package, and neither
        # catalog file becomes a root "key".
        index = json.loads(
            mirror.render_index(
                root_items, "https://dl.example.com", "webxxxxx/plugins", {}, catalog
            )
        )
        self.assertEqual({row["plugin"] for row in index["packages"]}, {"demo", "mcp"})
        self.assertEqual(index["keys"], [])

    def test_a_catalog_without_core_rows_makes_an_empty_core_index(self) -> None:
        catalog = mirror.catalog_from_document({"packages": [catalog_row()]})
        core = json.loads(
            mirror.render_core_index(
                [{"key": "demo-1.0.0-x86_64-unknown-linux-gnu.spk", "fsize": 1024, "putTime": 0}],
                "https://dl.example.com",
                "webxxxxx/plugins",
                {},
                catalog,
            )
        )
        self.assertEqual(core["packages"], [])
        self.assertEqual(core["schema"], 1)

    def test_a_previous_index_keeps_its_display_fields_without_a_catalog(self) -> None:
        previous = {"packages": [catalog_row()]}
        catalog = mirror.catalog_from_document(previous)
        document = json.loads(
            mirror.render_index(
                [{"key": "demo-1.0.0-x86_64-unknown-linux-gnu.spk", "fsize": 1024, "putTime": 0}],
                "https://dl.example.com",
                "webxxxxx/plugins",
                {},
                catalog,
            )
        )
        self.assertEqual(document["packages"][0]["name"], "演示")
        self.assertEqual(document["packages"][0]["detailUrl"], "https://example.com/demo/README.md")

    def test_icons_are_uploaded_under_their_own_prefix(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "demo-abc.svg").write_bytes(b"<svg></svg>")
            (root / "demo-def.png").write_bytes(b"\x89PNG")
            (root / "notes.txt").write_bytes(b"no")
            uploads = mirror.collect_icons(root)
        self.assertEqual(
            sorted(upload["key"] for upload in uploads),
            ["icons/demo-abc.svg", "icons/demo-def.png"],
        )

    def test_a_changelog_is_never_archived_as_a_version(self) -> None:
        # `changelog/` is a prefix, so plan_moves (which only looks at the root)
        # never archives one behind another.
        self.assertNotIn("changelog.json", mirror.ROOT_METADATA)
        moves, leftovers = mirror.plan_moves(
            ["changelog/demo.json", "demo-1.0.0-x86_64-unknown-linux-musl.spk"], [], "v0.2.13"
        )
        self.assertEqual(moves, [])
        # The root package is untouched by this plan; the prefixed changelog is
        # not even a candidate, so it is neither moved nor reported.
        self.assertEqual(leftovers, ["demo-1.0.0-x86_64-unknown-linux-musl.spk"])

    def test_each_plugin_directory_becomes_one_changelog_key(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "demo").mkdir()
            (root / "demo" / "changelog.json").write_text('{"schema": 1}', encoding="utf-8")
            (root / "other").mkdir()
            (root / "other" / "changelog.json").write_text('{"schema": 1}', encoding="utf-8")
            (root / "other" / "README.md").write_text("no", encoding="utf-8")
            uploads = mirror.collect_changelog(root)
        self.assertEqual(
            sorted(upload["key"] for upload in uploads),
            ["changelog/demo.json", "changelog/other.json"],
        )
        self.assertTrue(all(upload["version"] == "" for upload in uploads))
        self.assertEqual(mirror.collect_changelog(None), [])
        self.assertEqual(mirror.collect_changelog(Path(directory) / "missing"), [])

    def test_changelog_keys_no_plugin_sources_are_stale(self) -> None:
        uploads = [{"key": "changelog/demo.json", "path": Path("x"), "version": "", "size": 1}]
        existing = ["changelog/demo.json", "changelog/gone.json", "icons/demo.svg"]
        self.assertEqual(mirror.stale_changelog_keys(existing, uploads), ["changelog/gone.json"])

    def test_the_svcd_changelog_lands_next_to_the_plugin_files(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "svcd.json"
            path.write_text('{"schema": 1}', encoding="utf-8")
            uploads = mirror.collect_core_changelog(path)
        self.assertEqual([upload["key"] for upload in uploads], ["changelog/svcd.json"])
        self.assertEqual(uploads[0]["version"], "")
        # A plugin changelog with the same id must not make svcd's key stale.
        self.assertEqual(
            mirror.stale_changelog_keys(["changelog/demo.json", "changelog/svcd.json"], uploads),
            ["changelog/demo.json"],
        )
        self.assertEqual(mirror.collect_core_changelog(None), [])
        self.assertEqual(mirror.collect_core_changelog(Path(directory) / "missing"), [])

    def test_an_unreadable_catalog_is_empty_not_fatal(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "plugins.json"
            path.write_text("{not json", encoding="utf-8")
            self.assertEqual(mirror.load_catalog(path), {})


if __name__ == "__main__":
    unittest.main()
