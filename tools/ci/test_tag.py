#!/usr/bin/env python3
"""`tag.py all` releases every plugin, not just plugin-tools.

A full release is the only thing that rebuilds every plugin, so it is also the
only chance to give each package a new version. When `all` bumped just
`plugin-tools`, every plugin was rebuilt under its old version number: the store
and the catalog key on that number, so nobody could tell the new builds from the
old ones, and fresh metadata (a description, an icon) never reached the catalog.

The version lines are independent per plugin, so `all` only takes a bump word and
works it out from each plugin's own current version. `plan()` is pure apart from
reading files and `git ls-files`; the latter is stubbed here so the test needs no
repository.
"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

import tag  # noqa: E402


def write(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(body.encode("utf-8"))


def manifest(version: str) -> str:
    return json.dumps({"version": version}, indent=2) + "\n"


class PlanTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)

        # 模块级的 ROOT 和走 git 的 tracked() 都换掉：这里只要版本计划本身。
        self._saved = (tag.ROOT, tag.tracked)
        tag.ROOT = self.root
        tag.tracked = lambda path: True
        self.addCleanup(self._restore)

        write(
            self.root / "tools/cli/Cargo.toml",
            '[package]\nname = "plugin-tools"\nversion = "0.2.10"\n',
        )
        write(
            self.root / "tools/cli/Cargo.lock",
            '[[package]]\nname = "plugin-tools"\nversion = "0.2.10"\n',
        )
        for name, version in (("ddns", "0.1.12"), ("meow", "1.3.24")):
            write(self.root / f"plugins/{name}/.plugin.json", "{}\n")
            write(self.root / f"plugins/{name}/package/manifest.json", manifest(version))

    def _restore(self) -> None:
        tag.ROOT, tag.tracked = self._saved

    def versions(self, target: tag.Target) -> dict[str, str]:
        return {component.name: component.version for component in target.components}

    def test_all_patch_raises_every_version_line(self) -> None:
        target = tag.plan("all", "patch")
        self.assertEqual(
            self.versions(target),
            {"plugin-tools": "0.2.11", "ddns": "0.1.13", "meow": "1.3.25"},
        )
        # tag 只有一条，版本取 plugin-tools 的；插件各自带自己的版本。
        self.assertEqual(target.tag, "v0.2.11")
        self.assertIn("2 个插件", target.message)
        # 一次提交带上每个插件的 manifest，否则 CI 打包出来的还是旧版本。
        staged = {path.relative_to(self.root).as_posix() for path in target.files}
        self.assertIn("plugins/ddns/package/manifest.json", staged)
        self.assertIn("plugins/meow/package/manifest.json", staged)

    def test_all_wants_a_bump_word(self) -> None:
        # 每个插件版本线不同，统一钉一个版本号说不通。
        with self.assertRaises(tag.Fail):
            tag.plan("all", "1.0.0")

    def test_all_skips_directories_without_a_plugin_record(self) -> None:
        write(self.root / "plugins/scratch/package/manifest.json", manifest("9.9.9"))
        self.assertNotIn("scratch", self.versions(tag.plan("all", "patch")))

    def test_a_plugin_without_a_manifest_is_an_error(self) -> None:
        write(self.root / "plugins/broken/.plugin.json", "{}\n")
        with self.assertRaises(tag.Fail):
            tag.plan("all", "patch")

    def test_one_plugin_still_only_touches_itself(self) -> None:
        target = tag.plan("ddns", "patch")
        self.assertEqual(list(self.versions(target)), ["ddns"])
        self.assertEqual(target.tag, "ddns-v0.1.13")
        self.assertEqual(target.message, "ddns v0.1.13")

    def test_all_updates_plugin_tools_in_plugin_locks(self) -> None:
        write(self.root / "plugins/template/.plugin.json", "{}\n")
        write(self.root / "plugins/template/package/manifest.json", manifest("0.1.1"))
        write(
            self.root / "plugins/template/Cargo.toml",
            '[package]\nname = "template"\nversion = "0.1.1"\n',
        )
        lock = self.root / "plugins/template/Cargo.lock"
        write(
            lock,
            '[[package]]\nname = "plugin-tools"\nversion = "0.2.10"\n'
            '\n[[package]]\nname = "template"\nversion = "0.1.1"\n',
        )

        target = tag.plan("all", "patch")
        template = next(item for item in target.components if item.name == "template")
        for path, kind, package in template.edits:
            version = tag.edit_version(target, template, package)
            tag.write_edit(path, kind, package, version)
        self.assertEqual(tag.lock_version(lock, "plugin-tools"), "0.2.11")
        self.assertEqual(tag.lock_version(lock, "template"), "0.1.2")


if __name__ == "__main__":
    unittest.main()
