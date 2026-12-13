#!/usr/bin/env python3
"""Catalog enrichment: the release row keeps its identity, the manifest adds
the display fields, and a version mismatch never borrows the wrong metadata.

Run from `tools/ci`: `python3 -m unittest -q test_catalog`.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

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


def release(tag: str, published: str, body: str = "", **extra: object) -> dict[str, object]:
    return {
        "tag_name": tag,
        "published_at": published,
        "body": body,
        "draft": False,
        "prerelease": False,
        **extra,
    }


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

    def test_a_category_is_copied_and_an_invalid_one_is_dropped(self) -> None:
        package = self.root / "plugins" / "demo" / "package"
        for value, expected in [
            ("network", "network"),
            ("Network", None),
            ("builtin", None),
            ("a" * 33, None),
        ]:
            (package / "manifest.json").write_text(
                json.dumps(manifest("1.0.0", {"category": value})), encoding="utf-8"
            )
            sources = catalog.load_sources(self.root)
            rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
            self.assertEqual(rows[0].get("category"), expected, value)

    def test_a_version_mismatch_carries_the_previous_row_forward(self) -> None:
        sources = catalog.load_sources(self.root)
        previous_row = row("demo", "0.9.0")
        previous_row.update({"desc": "旧版简介", "icon": "icons/demo-00000000.png", "category": "network"})
        previous = {catalog.row_key(previous_row): previous_row}

        # The checkout is at 1.0.0; the released row is the older 0.9.0.
        rows = catalog.enrich_rows([row("demo", "0.9.0")], sources, previous, self.icons)
        self.assertEqual(rows[0]["desc"], "旧版简介")
        self.assertEqual(rows[0]["icon"], "icons/demo-00000000.png")
        self.assertEqual(rows[0]["category"], "network")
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

    def test_the_changelog_groups_stable_plugin_releases_newest_first(self) -> None:
        changelog = catalog.collect_changelog(
            [
                release("demo-v1.0.0", "2026-11-01T00:00:00Z", "first"),
                release("demo-v1.2.0", "2026-11-03T00:00:00Z", "third"),
                release("demo-v1.1.0", "2026-11-02T00:00:00Z", "second"),
                release("other-v2.0.0", "2026-11-04T00:00:00Z", "other"),
            ]
        )
        self.assertEqual(sorted(changelog), ["demo", "other"])
        self.assertEqual([item["version"] for item in changelog["demo"]], ["1.2.0", "1.1.0", "1.0.0"])
        self.assertEqual(changelog["demo"][0]["notes"], "third")
        self.assertEqual(changelog["demo"][0]["released"], "2026-11-03T00:00:00Z")

    def test_the_changelog_skips_prereleases_drafts_and_tool_bundles(self) -> None:
        changelog = catalog.collect_changelog(
            [
                release("demo-v1.0.0", "2026-11-01T00:00:00Z", "stable"),
                release("demo-v1.1.0", "2026-11-02T00:00:00Z", "beta", prerelease=True),
                release("demo-v1.2.0", "2026-11-03T00:00:00Z", "draft", draft=True),
                release("v0.2.12", "2026-11-04T00:00:00Z", "tooling only"),
                release("demo-v1.2.0-rc1", "2026-11-05T00:00:00Z", "rc"),
            ]
        )
        self.assertEqual([item["version"] for item in changelog["demo"]], ["1.0.0"])

    def test_the_changelog_keeps_the_last_versions_and_trims_long_notes(self) -> None:
        releases = [
            release(f"demo-v1.{index}.0", f"2026-11-{index + 1:02d}T00:00:00Z", "x" * 9000)
            for index in range(8)
        ]
        by_plugin = catalog.collect_changelog(releases)
        entries = catalog.build_changelog("demo", by_plugin["demo"])["releases"]
        self.assertEqual(
            [item["version"] for item in entries],
            ["1.7.0", "1.6.0", "1.5.0", "1.4.0", "1.3.0"],
        )
        notes = entries[0]["notes"]
        self.assertLessEqual(len(notes), catalog.CHANGELOG_NOTES_LIMIT + 4)
        self.assertTrue(notes.endswith("..."))

    def test_link_only_notes_become_one_bullet_per_commit(self) -> None:
        queries: list[str] = []

        def fetch(url: str, token: str | None) -> object:
            queries.append(url)
            if "sha=demo-v1.0.0" in url:
                return [
                    {"sha": "sha-new", "commit": {"message": "feat: 加配置\n\n长正文"}},
                    {"sha": "sha-fix", "commit": {"message": "fix: 修崩溃"}},
                ]
            self.assertIn("sha=demo-v0.9.0", url)
            return [{"sha": "sha-old", "commit": {"message": "feat: 旧改动"}}]

        by_plugin = catalog.collect_changelog(
            [
                release("demo-v0.9.0", "2026-10-01T00:00:00Z", ""),
                release("demo-v1.0.0", "2026-11-01T00:00:00Z", "**Full Changelog**: https://github.com/o/r/compare/a...b"),
                release("demo-v1.1.0", "2026-11-02T00:00:00Z", "- 手写的说明"),
            ]
        )
        catalog.fill_compare_notes(by_plugin, "webxxxxx/plugins", None, fetch)
        # Only the link-only middle release is rebuilt: the newest has
        # hand-written notes and the oldest has no predecessor. The rebuild asks
        # for two path-filtered snapshots (the tag and the previous tag).
        self.assertEqual(len(queries), 2, "two snapshots for the one rebuilt entry")
        for url in queries:
            self.assertIn("path=plugins%2Fdemo", url)
        self.assertIn("sha=demo-v1.0.0", queries[0])
        self.assertIn("sha=demo-v0.9.0", queries[1])
        entries = catalog.build_changelog("demo", by_plugin["demo"])["releases"]
        self.assertEqual(entries[0]["notes"], "- 手写的说明")
        self.assertEqual(entries[1]["notes"], "- feat: 加配置\n- fix: 修崩溃")
        self.assertEqual(entries[2]["notes"], "", "the first release has nothing to compare against")

    def test_catalog_and_version_bump_commits_stay_out_of_the_notes(self) -> None:
        def fetch(url: str, token: str | None) -> object:
            if "sha=demo-v1.0.0" in url:
                return [{"sha": "sha-old", "commit": {"message": "feat(demo): 上一版"}}]
            return [
                {"sha": "sha-docs", "commit": {"message": "docs: update plugin list"}},
                {"sha": "sha-bump", "commit": {"message": "chore(release): demo v1.1.0"}},
                {"sha": "sha-a", "commit": {"message": "feat(demo): 真正的改动"}},
                {"sha": "sha-b", "commit": {"message": "feat(demo): 真正的改动"}},
                {"sha": "sha-c", "commit": {"message": "fix(demo): 另一处"}},
            ]

        by_plugin = catalog.collect_changelog(
            [
                release("demo-v1.0.0", "2026-11-01T00:00:00Z", ""),
                release("demo-v1.1.0", "2026-11-02T00:00:00Z", ""),
            ]
        )
        catalog.fill_compare_notes(by_plugin, "webxxxxx/plugins", None, fetch)
        notes = catalog.build_changelog("demo", by_plugin["demo"])["releases"][0]["notes"]
        self.assertEqual(notes, "- feat(demo): 真正的改动\n- fix(demo): 另一处")

    def test_a_generated_body_with_pull_requests_is_rebuilt_per_plugin(self) -> None:
        body = (
            "## What's Changed\n"
            "* feat(other): 别的插件 by @x in https://github.com/o/r/pull/1\n"
            "**Full Changelog**: https://github.com/o/r/compare/demo-v1.0.0...demo-v1.1.0"
        )

        def fetch(url: str, token: str | None) -> object:
            if "sha=demo-v1.1.0" in url:
                return [{"sha": "sha-demo", "commit": {"message": "feat(demo): 本插件"}}]
            return []

        by_plugin = catalog.collect_changelog(
            [
                release("demo-v1.0.0", "2026-11-01T00:00:00Z", ""),
                release("demo-v1.1.0", "2026-11-02T00:00:00Z", body),
            ]
        )
        catalog.fill_compare_notes(by_plugin, "webxxxxx/plugins", None, fetch)
        notes = catalog.build_changelog("demo", by_plugin["demo"])["releases"][0]["notes"]
        self.assertEqual(notes, "- feat(demo): 本插件")

    def test_the_core_changelog_keeps_svcd_releases_and_skips_plugin_tags(self) -> None:
        entries = catalog.collect_core_changelog(
            [
                release("v0.1.84", "2026-12-01T00:00:00Z", "**Full Changelog**: https://github.com/o/r/compare/v0.1.83...v0.1.84"),
                release("v0.1.85", "2026-12-02T00:00:00Z", "**Full Changelog**: https://github.com/o/r/compare/v0.1.84...v0.1.85"),
                release("plugin-store-v0.1.63", "2026-12-03T00:00:00Z", "plugin release"),
                release("v0.1.86-rc1", "2026-12-04T00:00:00Z", "rc", prerelease=True),
            ]
        )
        self.assertEqual([entry["version"] for entry in entries], ["0.1.85", "0.1.84"])
        self.assertEqual(entries[0]["previous_tag"], "v0.1.84")
        self.assertEqual(entries[1]["previous_tag"], "")

        def fetch(url: str, token: str | None) -> object:
            self.assertIn("/compare/v0.1.84...v0.1.85", url)
            return {
                "commits": [
                    {"commit": {"message": "feat: 新功能"}},
                    {"commit": {"message": "chore(release): bump version to 0.1.85"}},
                ]
            }

        catalog.fill_core_notes(entries, "webxxxxx/plugin-manager", None, fetch)
        self.assertEqual(entries[0]["notes"], "- feat: 新功能")
        document = catalog.build_changelog("svcd", entries)
        self.assertEqual(document["id"], "svcd")
        self.assertEqual(document["releases"][0]["version"], "0.1.85")

    def test_a_first_release_keeps_its_notes_and_asks_for_no_compare(self) -> None:
        def fetch(url: str, token: str | None) -> object:
            raise AssertionError("a first release has no previous tag")

        by_plugin = catalog.collect_changelog(
            [release("demo-v1.0.0", "2026-11-01T00:00:00Z", "**Full Changelog**: https://example.com/compare/a...b")]
        )
        catalog.fill_compare_notes(by_plugin, "webxxxxx/plugins", None, fetch)
        entries = catalog.build_changelog("demo", by_plugin["demo"])["releases"]
        self.assertIn("Full Changelog", entries[0]["notes"])

    def test_one_file_per_plugin_keeps_the_document_contract(self) -> None:
        by_plugin = catalog.collect_changelog(
            [release("demo-v1.0.0", "2026-11-01T00:00:00Z", "first")]
        )
        document = catalog.build_changelog("demo", by_plugin["demo"])
        self.assertEqual(document["schema"], 1)
        self.assertEqual(document["id"], "demo")
        self.assertEqual(
            document["releases"],
            [{"version": "1.0.0", "released": "2026-11-01T00:00:00Z", "notes": "first"}],
        )

    def test_changelogs_land_in_the_plugin_directories(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "demo").mkdir()
            (root / "old").mkdir()
            (root / "old" / "changelog.json").write_text("{}", encoding="utf-8")
            by_plugin = catalog.collect_changelog(
                [
                    release("demo-v1.0.0", "2026-11-01T00:00:00Z", "first"),
                    release("ghost-v1.0.0", "2026-11-02T00:00:00Z", "gone"),
                ]
            )
            written = catalog.write_changelogs(root, by_plugin)
            self.assertEqual(written, 1, "a plugin without a source directory is skipped")
            self.assertFalse((root / "ghost").exists())
            document = json.loads((root / "demo" / "changelog.json").read_text(encoding="utf-8"))
            self.assertEqual(document["id"], "demo")
            self.assertEqual(document["releases"][0]["version"], "1.0.0")
            # A plugin that no longer has releases loses its file.
            self.assertFalse((root / "old" / "changelog.json").exists())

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


class CoreCatalogFile(unittest.TestCase):
    """`docs/core.json` is a second file written after `index.json` from the
    same enriched rows: `index.json` keeps every row (the install flow reads
    it), the new file only carries the host-managed ones."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.docs = self.root / "docs"
        for name, version, kind in (
            ("demo", "1.0.0", "plugin"),
            ("mcp", "0.1.0", "core"),
        ):
            package = self.root / "plugins" / name / "package"
            package.mkdir(parents=True)
            (package / "manifest.json").write_text(
                json.dumps({**manifest(version), "id": name, "name": name, "icons": {}}),
                encoding="utf-8",
            )
            (self.root / "plugins" / name / "build.json").write_text(
                json.dumps({"kind": kind}), encoding="utf-8"
            )

    def tearDown(self) -> None:
        self.tmp.cleanup()

    @staticmethod
    def release(plugin: str, version: str) -> dict[str, object]:
        platform = "x86_64-unknown-linux-musl"
        return {
            "draft": False,
            "prerelease": False,
            "tag_name": f"{plugin}-v{version}",
            "published_at": "2026-12-01T00:00:00Z",
            "assets": [
                {
                    "name": f"{plugin}-{version}-{platform}.spk",
                    "size": 1024,
                    "browser_download_url": f"https://example.com/{plugin}-{version}-{platform}.spk",
                }
            ],
        }

    def run_main(self) -> None:
        releases = [self.release("demo", "1.0.0"), self.release("mcp", "0.1.0")]
        original = (catalog.iter_releases, catalog.fill_compare_notes)
        catalog.iter_releases = lambda repo, token: releases
        catalog.fill_compare_notes = lambda *args, **kwargs: None
        argv = sys.argv
        sys.argv = [
            "update_plugin_list.py",
            str(self.docs / "plugins.md"),
            "--repo",
            "webxxxxx/plugins",
            "--repo-root",
            str(self.root),
            "--json-output",
            str(self.docs / "index.json"),
            "--icons-dir",
            str(self.docs / "icons"),
            "--changelog-dir",
            str(self.root / "plugins"),
        ]
        try:
            catalog.main()
        finally:
            catalog.iter_releases, catalog.fill_compare_notes = original
            sys.argv = argv

    def test_main_writes_the_core_catalog_next_to_the_full_one(self) -> None:
        self.run_main()
        full = json.loads((self.docs / "index.json").read_text(encoding="utf-8"))
        core = json.loads((self.docs / "core.json").read_text(encoding="utf-8"))
        self.assertEqual({row["plugin"] for row in full["packages"]}, {"demo", "mcp"})
        self.assertEqual([row["plugin"] for row in core["packages"]], ["mcp"])
        # One generation, two files: a reader can tell they belong together.
        self.assertEqual(core["generated_at"], full["generated_at"])
        self.assertEqual(core["publisher"], full["publisher"])
        self.assertEqual(core["schema"], 1)
        self.assertTrue((self.docs / "plugins.md").is_file())

    def test_a_catalog_without_core_packages_still_writes_an_empty_list(self) -> None:
        (self.root / "plugins" / "mcp" / "build.json").unlink()
        self.run_main()
        core = json.loads((self.docs / "core.json").read_text(encoding="utf-8"))
        self.assertEqual(core["packages"], [])


class CheckoutOnlyRows(unittest.TestCase):
    def test_a_retired_package_drops_out_of_the_catalog(self) -> None:
        # Release assets outlive the package: plugin-store's old .spk files stay
        # on v0.2.15, so the generator has to follow the checkout or the retired
        # rows come back on the next regeneration.
        rows = [row("demo", "1.0.0"), row("plugin-store", "0.1.71")]
        kept = catalog.checkout_rows(rows, {"demo": {}})
        self.assertEqual([item["plugin"] for item in kept], ["demo"])


if __name__ == "__main__":
    unittest.main()

class CatalogKind(unittest.TestCase):
    """`kind` is a package fact the packaging descriptor owns, and it decides
    how the row is rendered and where the host installs it later."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        package = self.root / "plugins" / "demo" / "package"
        (package / "payload" / "icons").mkdir(parents=True)
        (package / "payload" / "icons" / "icon.png").write_bytes(PNG)
        (package / "manifest.json").write_text(json.dumps(manifest("1.0.0")), encoding="utf-8")
        self.plugin_dir = self.root / "plugins" / "demo"
        self.icons = self.root / "docs" / "icons"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def write_build(self, document: object) -> None:
        (self.plugin_dir / "build.json").write_text(json.dumps(document), encoding="utf-8")

    def test_a_plugin_without_a_descriptor_is_a_plugin(self) -> None:
        self.assertEqual(catalog.build_kind(self.plugin_dir), "plugin")
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertEqual(rows[0]["kind"], "plugin")

    def test_a_descriptor_marks_a_core_package(self) -> None:
        self.write_build({"kind": "core"})
        self.assertEqual(catalog.build_kind(self.plugin_dir), "core")
        sources = catalog.load_sources(self.root)
        rows = catalog.enrich_rows([row("demo", "1.0.0")], sources, {}, self.icons)
        self.assertEqual(rows[0]["kind"], "core")

    def test_the_release_core_list_overrides_the_descriptor(self) -> None:
        # The release CI signs `kind: core` from CORE_LIST, so the catalog has to
        # agree with the signed manifests rather than the checkout's build.json.
        with mock.patch.dict(os.environ, {"CORE_LIST": "other,mcp"}, clear=False):
            self.assertEqual(catalog.build_kind(self.plugin_dir), "plugin")
        with mock.patch.dict(os.environ, {"CORE_LIST": "demo"}, clear=False):
            self.assertEqual(catalog.build_kind(self.plugin_dir), "core")
        with mock.patch.dict(os.environ, {"CORE_LIST": ""}, clear=False):
            self.assertEqual(catalog.build_kind(self.plugin_dir), "plugin")

    def test_an_unknown_kind_falls_back_to_plugin(self) -> None:
        for document in ({"kind": "builtin"}, {"kind": 3}, ["core"], {}):
            self.write_build(document)
            self.assertEqual(catalog.build_kind(self.plugin_dir), "plugin", document)

    def test_a_row_without_a_source_keeps_the_default_kind(self) -> None:
        rows = catalog.enrich_rows([row("ghost", "1.0.0")], {}, {}, self.icons)
        self.assertEqual(rows[0]["kind"], "plugin")

    def test_the_download_table_marks_core_packages_and_keeps_type_last(self) -> None:
        rows = [
            {**row("demo", "1.0.0"), "kind": "plugin", "file": "demo.spk",
             "url": "https://example.com/demo.spk"},
            {**row("mcp", "0.2.0"), "plugin": "mcp", "kind": "core", "file": "mcp.spk",
             "url": "https://example.com/mcp.spk"},
        ]
        text = catalog.render_markdown("webxxxxx/plugins", rows)
        header = next(line for line in text.splitlines() if line.startswith("| 插件"))
        self.assertTrue(header.endswith("| 类型 |"), header)
        demo = next(line for line in text.splitlines() if "demo.spk" in line)
        mcp = next(line for line in text.splitlines() if "mcp.spk" in line)
        self.assertTrue(demo.endswith("| 插件 |"), demo)
        self.assertTrue(mcp.endswith("| 系统组件 |"), mcp)


class CheckoutIconsSurviveTheCatalog(unittest.TestCase):
    """A package icon the catalog can copy, or the store shows a placeholder.

    `icon_for` drops an icon above `MAX_ICON_BYTES` with nothing but a warning
    in the release log, so an oversized PNG ships and every row for that
    plugin renders the store's default window drawing. The store never sees
    the manifest's file, only the catalog copy, so a test in the checkout is
    the only place this is cheap to notice (photocraft 0.1.4: 305 KiB > 256
    KiB limit, first format wins so the smaller SVG was never tried).
    """

    def test_every_plugin_that_declares_an_icon_yields_one(self) -> None:
        project = ROOT / "plugins"
        with tempfile.TemporaryDirectory() as icons:
            for manifest_path in sorted(project.glob("*/package/manifest.json")):
                manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
                if not isinstance(manifest.get("icons"), dict):
                    continue
                plugin = str(manifest.get("id") or manifest_path.parent.parent.name)
                icon = catalog.icon_for(manifest_path.parent, manifest, Path(icons), plugin)
                self.assertIsNotNone(icon, f"{plugin}: 声明的图标超过目录上限或读不出来")

