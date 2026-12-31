"""Docs contract: README, changelog, GLOSSARY, ADR, NOTICE and the icon wiring.

Run with:  python -m unittest discover -s scripts/tests -p "test_*.py"

The seam here is the shipped documentation itself against `package/manifest.json`:
the README capability table must list exactly the capabilities the manifest
declares, with the same effects, and the ADR / glossary have to record the two
decisions this project keeps getting asked about (why the WebASM site sits at
the payload/web root, and why the self-hosted UI mode skips the Vite build
without deleting payload/web).
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent

README = REPO / "README.md"
GLOSSARY = REPO / "GLOSSARY.md"
CHANGELOG = REPO / "changelog.json"
NOTICE = REPO / "package" / "NOTICE-gridcraft.md"
MANIFEST = REPO / "package" / "manifest.json"

FORBIDDEN_IN_DOCS = [
    "需补 Svelte 页面",
    "需要补 Svelte",
    "补 G2",
    "G2 快照",
    "原型待补",
    "webxui/pages 待建",
]


def manifest() -> dict:
    return json.loads(MANIFEST.read_text(encoding="utf-8"))


def readme() -> str:
    return README.read_text(encoding="utf-8")


class CapabilityTableTest(unittest.TestCase):
    """README 的能力表必须与 manifest 逐项一致（名称 + effect）。"""

    ROW = re.compile(r"^\|\s*`?([a-z_]+)`?\s*\|\s*`?(read|write)`?\s*\|", re.M)

    def readme_rows(self):
        return dict(self.ROW.findall(readme()))

    def test_the_table_lists_exactly_the_29_declared_capabilities(self):
        declared = {item["name"]: item["effect"] for item in manifest()["capabilities"]}
        rows = self.readme_rows()

        self.assertEqual(len(declared), 29, "manifest 应当是 29 项")
        self.assertEqual(
            rows,
            declared,
            "README 能力表与 manifest 不一致：多了 %s / 少了 %s"
            % (sorted(set(rows) - set(declared)), sorted(set(declared) - set(rows))),
        )

    def test_the_table_reaches_every_section(self):
        rows = self.readme_rows()
        for name in ("ping", "state", "bootstrap"):
            self.assertIn(name, rows, "模板能力 %s 要在表里" % name)
        for name in ("tools", "call", "batch"):
            self.assertIn(name, rows, "桥能力 %s 要在表里" % name)
        wrappers = [name for name in rows if name not in ("ping", "state", "bootstrap", "tools", "call", "batch")]
        self.assertEqual(len(wrappers), 23, "23 个同名薄封装要在表里：%s" % wrappers)

    def test_the_table_mentions_the_29_count(self):
        text = readme()
        self.assertTrue(
            "29" in text and ("能力" in text),
            "README 要点出能力总数 29",
        )
        self.assertIn("23", text, "README 要点出 23 个同名薄封装")
        self.assertIn("batch", text, "README 要写 batch")
        self.assertIn("非原子", text, "batch 的非原子语义要写清")


class ReadmeSectionsTest(unittest.TestCase):
    def test_config_keys_are_all_documented(self):
        text = readme()
        for key in ("cli_path", "read_roots", "write_root", "timeout_ms", "extra_args", "env"):
            self.assertIn("`%s`" % key, text, "README 要写配置键 %s" % key)
        self.assertIn("300000", text, "timeout_ms 的上限要写出来")
        self.assertIn("60000", text, "timeout_ms 的默认值要写出来")

    def test_file_boundary_is_documented(self):
        text = readme()
        self.assertIn("data/read", text, "要写默认读根 <插件>/data/read")
        self.assertIn("data/write", text, "要写默认写根 <插件>/data/write")
        self.assertTrue(
            "越界" in text or "边界" in text,
            "要写清文件边界（越界路径被拒）",
        )
        self.assertIn("绝对路径", text, "要写清显式根必须是已存在的绝对目录")

    def test_self_hosted_ui_entry_is_documented(self):
        text = readme()
        self.assertIn("payload/web/index.html", text, "要写 ui.entry")
        self.assertIn("base href", text, "要写宿主注入的 <base href> 为什么要求摊平")
        self.assertIn("WebASM", text, "要写 WebASM 站")
        self.assertIn("GRIDCRAFT_SKIP_PREBUILD", text, "要写跳过 prebuild 的开发构建")

    def test_build_and_mirror_flow_is_documented(self):
        text = readme()
        for needle in (
            "build.sh",
            "prepare_payload.py",
            "prebuild_mirror.py",
            "qiniu_prebuild.py",
            "prebuild.json",
            "GRIDCRAFT_PREBUILD_BASE",
            "QINIU_DOMAIN",
            "不可变",
        ):
            self.assertIn(needle, text, "README 要写 %s" % needle)

    def test_licence_and_size_are_documented(self):
        text = readme()
        self.assertIn("MIT", text, "要写 MIT")
        self.assertIn("Apache", text, "要写 Apache-2.0")
        self.assertTrue("体积" in text or "MB" in text, "要写体积说明")
        self.assertIn("NOTICE-gridcraft.md", text, "要指向随包的 NOTICE")

    def test_docs_do_not_claim_missing_svelte_or_g2_work(self):
        text = readme()
        for needle in FORBIDDEN_IN_DOCS:
            self.assertNotIn(needle, text, "README 不该出现不符合项：%s" % needle)
        self.assertTrue(
            "不新建业务页面" in text or "不建" in text or "不运行 Svelte" in text,
            "README 要明说本项目不走 Svelte 业务页面",
        )


class ChangelogTest(unittest.TestCase):
    def test_changelog_has_a_0_1_0_entry_with_the_four_headline_items(self):
        data = json.loads(CHANGELOG.read_text(encoding="utf-8"))
        self.assertEqual(data["schema"], 1)
        self.assertEqual(data["id"], "gridcraft")
        releases = data["releases"]
        self.assertTrue(releases, "changelog.json 要有 0.1.0 条目")
        entry = next((item for item in releases if item["version"] == "0.1.0"), None)
        self.assertIsNotNone(entry, "缺 0.1.0 条目：%s" % releases)
        self.assertTrue(entry.get("released"), "0.1.0 要有发布日期")
        notes = entry["notes"].lower()
        for needle in ("spk", "mcp", "webasm", "prebuild"):
            self.assertIn(needle, notes, "0.1.0 条目要提到 %s：%s" % (needle, entry["notes"]))


class SelfHostedUiDeclarationTest(unittest.TestCase):
    """宿主 ui 契约：`ui.type` 得是宿主认的可打开页面类型，`ui.entry` 相对 payload/web/。

    0.1.0 写的是 `{"type": "static", "entry": "payload/web/index.html"}`：能过打包器校验，
    但宿主不把 `static` 当可打开页面、又把 entry 再拼一次 `payload/web/`，装好的插件就
    没有 UI 入口。这两条断言连同 README 的文字一起钉住修好后的形状。
    """

    def test_manifest_uses_the_host_openable_ui_kind_and_relative_entry(self):
        ui = manifest()["ui"]
        self.assertEqual(ui["type"], "web", "ui.type 必须是宿主可打开的页面类型（web / gui）")
        self.assertEqual(
            ui["entry"],
            "index.html",
            "ui.entry 是相对 payload/web/ 的入口文件名，不要带 payload/web/ 前缀",
        )

    def test_readme_documents_the_ui_declaration(self):
        text = readme()
        self.assertIn("ui.type = web", text, "README 要写清 ui.type = web")
        self.assertIn(
            "ui.entry = index.html",
            text,
            "README 要写清 ui.entry 是相对 payload/web/ 的入口名",
        )


class GlossaryAndAdrTest(unittest.TestCase):
    def test_glossary_exists_and_defines_the_project_vocabulary(self):
        self.assertTrue(GLOSSARY.is_file(), "仓库根缺 GLOSSARY.md")
        text = GLOSSARY.read_text(encoding="utf-8")
        for term in (
            "recent",
            "read_roots",
            "write_root",
            "blob",
            "prebuild",
            "bridge",
            "state",
            "spk",
        ):
            self.assertIn(term, text.lower(), "GLOSSARY 要收 %s" % term)

    def test_the_adr_records_both_decisions(self):
        adr_dir = REPO / "docs" / "adr"
        self.assertTrue(adr_dir.is_dir(), "缺 docs/adr 目录")
        adrs = sorted(adr_dir.glob("*.md"))
        self.assertTrue(adrs, "docs/adr 下要有一条 ADR")
        text = "\n".join(path.read_text(encoding="utf-8") for path in adrs)
        self.assertIn("payload/web", text, "ADR 要讲 payload/web 根")
        self.assertIn("base href", text, "ADR 要讲宿主注入的 base href")
        self.assertIn("Vite", text, "ADR 要讲为什么跳过 Vite 构建")
        self.assertIn("不删", text.replace("不再以 `rm -rf` 删", "不删"), "ADR 要讲跳过 Vite 时不删 payload/web")
        self.assertIn("WebASM", text, "ADR 要讲 WebASM")


class NoticeAndIconTest(unittest.TestCase):
    def test_the_notice_ships_with_the_package(self):
        self.assertTrue(NOTICE.is_file(), "缺 package/NOTICE-gridcraft.md")
        text = NOTICE.read_text(encoding="utf-8")
        self.assertIn("MIT", text)
        self.assertIn("Apache", text)
        self.assertIn("商标", text, "NOTICE 要有商标说明")
        self.assertIn("v0.20.0", text, "NOTICE 要写清上游版本")

    def test_the_manifest_declares_the_icon_that_the_build_extracts(self):
        icons = manifest().get("icons")
        self.assertIsNotNone(icons, "manifest 应当声明 icons（上游图标取得到）")
        self.assertIn("png", icons, "icons 用 png（从上游 .ico 里抽出来的最大那张）")
        self.assertEqual(icons["png"], "payload/icons/gridcraft.png")
        tool = (REPO / "scripts" / "prepare_payload.py").read_text(encoding="utf-8")
        self.assertIn("payload/icons", tool, "prepare_payload.py 要负责把图标落到 payload/icons")
        ignore = (REPO / ".gitignore").read_text(encoding="utf-8")
        self.assertIn("package/payload/icons/", ignore, "上游图标是构建产物，不该进版本库")


class AcceptanceRecordTest(unittest.TestCase):
    """发布前验收记录：spec 九条验收逐条有证据，且不依赖 Svelte/原型/G2。"""

    RECORD = REPO / "docs" / "acceptance-0.1.0.md"

    def record(self) -> str:
        self.assertTrue(self.RECORD.is_file(), "缺发布验收记录 docs/acceptance-0.1.0.md")
        return self.RECORD.read_text(encoding="utf-8")

    def test_every_spec_acceptance_item_has_its_own_section(self):
        text = self.record()
        for number in range(1, 10):
            self.assertIn("验收 %d" % number, text, "验收记录缺 spec 验收第 %d 条" % number)

    def test_the_record_names_the_commands_that_produce_the_evidence(self):
        text = self.record()
        for needle in (
            "cargo test",
            "cargo build",
            "python -m unittest",
            "qiniu_prebuild.py --dry-run",
            "--out-dir",
            "template.build",
            "template.verify",
            "publish_workspace",
            "GRIDCRAFT_SKIP_PREBUILD=1",
        ):
            self.assertIn(needle, text, "验收记录要写出证据命令：%s" % needle)

    def test_the_record_carries_the_measured_numbers(self):
        text = self.record()
        self.assertIn("115", text, "要记下 cargo test 的通过数（115）")
        self.assertIn("62", text, "要记下 python 单测的通过数（62）")
        self.assertIn("29", text, "要记下能力清单 29 项")
        self.assertIn("ok:true", text, "要记下 template.verify 的结果")

    def test_the_record_does_not_ask_for_svelte_pages_or_g2(self):
        text = self.record()
        for needle in FORBIDDEN_IN_DOCS + [
            "PageCodec",
            "原型快照",
            "G2 确认",
            "默认首页",
        ]:
            self.assertNotIn(needle, text, "验收记录不该要求 %s" % needle)
        self.assertIn("自带 UI", text, "验收记录要说明本项目是自带 UI（WebASM），不需要 Svelte 页面")


if __name__ == "__main__":
    unittest.main()
