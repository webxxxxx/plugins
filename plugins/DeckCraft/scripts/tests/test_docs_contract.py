"""Docs contract: README, changelog, GLOSSARY, ADR, NOTICE, acceptance record and the UI declaration.

Run with:  python -m unittest discover -s scripts/tests -p "test_*.py"

The seam here is the shipped documentation itself against `package/manifest.json`:
the README capability table must list exactly the capabilities the manifest
declares, with the same effects; the glossary and the ADR have to record the
decisions this project keeps getting asked about (why the WebASM site sits at
the payload/web root, why the self-hosted UI mode skips the Vite build without
deleting payload/web, why the session is headless-only with the boundary left to
the upstream automation roots, and why the wrapper list is decided by headless
measurement).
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
NOTICE = REPO / "package" / "NOTICE-deckcraft.md"
MANIFEST = REPO / "package" / "manifest.json"
ADR = REPO / "docs" / "adr" / "0001-deckcraft-prebuild-and-ui.md"
ACCEPTANCE = REPO / "docs" / "acceptance-0.1.0.md"
ICON = REPO / "package" / "payload" / "icons" / "deckcraft.ico"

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

    def test_the_table_lists_exactly_the_declared_capabilities(self):
        declared = {item["name"]: item["effect"] for item in manifest()["capabilities"]}
        rows = self.readme_rows()

        self.assertEqual(len(declared), 30, "manifest 应当是 30 项（3 模板 + 3 桥 + 24 薄封装）")
        self.assertEqual(
            rows,
            declared,
            "README 能力表与 manifest 不一致（多了/少了或 effect 不同）",
        )

    def test_the_readme_states_the_capability_count(self):
        text = readme()
        self.assertIn("能力总数 **30**", text)
        self.assertIn("3 模板 + 3 桥 + 24 薄封装", text)
        self.assertIn("上限 32", text)

    def test_the_readme_explains_the_colliding_upstream_batch(self):
        text = readme()
        self.assertIn("27", text, "要写清上游工具面是 27 个")
        self.assertIn('"tool":"batch"', text, "要指出上游 batch 仍可用 call 调")

    def test_the_table_covers_every_group_of_capabilities(self):
        text = readme()
        for group in ("模板能力", "桥能力", "薄封装"):
            self.assertIn(group, text, f"README 要提到 {group}")

    def test_the_window_only_tools_are_marked_unavailable_headless(self):
        text = readme()
        self.assertIn("需要桌面窗口，无头不可用", text)
        for tool in ("screenshot", "call_app"):
            self.assertIn(tool, text, f"要写明 {tool} 无头不可用")
        for alternative in ("render_slide", "export"):
            self.assertIn(alternative, text, f"要给出替代路径 {alternative}")


class ReadmeSectionsTest(unittest.TestCase):
    def test_self_hosted_ui_entry_is_documented(self):
        text = readme()
        self.assertIn("payload/web/index.html", text, "要写 ui.entry 解析到哪个文件")
        self.assertIn("index.html", text)

    def test_readme_documents_the_ui_declaration(self):
        text = readme()
        self.assertIn('"type": "web"', text, "README 要写清 ui.type 是 web")
        self.assertIn('"entry": "index.html"', text, "README 要写清 ui.entry 是 index.html")

    def test_the_vite_skip_does_not_delete_payload_web(self):
        text = readme()
        self.assertIn("不删", text, "要写清无页分支不删 package/payload/web")
        self.assertIn("自带 UI", text)

    def test_file_boundary_is_documented(self):
        text = readme()
        self.assertIn("data/read", text, "要写默认读根 <插件>/data/read")
        self.assertIn("data/write", text, "要写默认写根 <插件>/data/write")
        self.assertIn("写根", text)
        self.assertIn("upstream-plus-resolve", text, "要记操作员确认的边界分工")

    def test_config_keys_are_all_documented(self):
        text = readme()
        for key in ("cli_path", "read_roots", "write_root", "timeout_ms", "extra_args", "env"):
            self.assertIn(key, text, f"配置键 {key} 要写进 README")

    def test_build_and_mirror_flow_is_documented(self):
        text = readme()
        for needle in (
            "DECKCRAFT_SKIP_PREBUILD",
            "DECKCRAFT_PREBUILD_BASE",
            "prepare_payload.py",
            "prebuild_mirror.py",
            "prebuild/deckcraft/v0.21.0",
            "scripts/qiniu_prebuild.py",
            "QINIU_ACCESS_KEY",
        ):
            self.assertIn(needle, text, f"README 要写清构建/镜像流程：{needle}")

    def test_the_automation_root_flags_are_documented(self):
        text = readme()
        self.assertIn("--headless", text)
        self.assertIn("--automation-read-root", text)
        self.assertIn("--automation-write-root", text)

    def test_licence_is_documented(self):
        text = readme()
        self.assertIn("package/NOTICE-deckcraft.md", text, "要指向随包声明")
        self.assertIn("许可", text)

    def test_docs_do_not_claim_missing_svelte_or_g2_work(self):
        for doc in (README, GLOSSARY, ADR, ACCEPTANCE, NOTICE):
            text = doc.read_text(encoding="utf-8")
            for phrase in FORBIDDEN_IN_DOCS:
                self.assertNotIn(phrase, text, f"{doc.name} 不该出现「{phrase}」")


class SelfHostedUiDeclarationTest(unittest.TestCase):
    def test_manifest_declares_the_host_openable_ui(self):
        ui = manifest()["ui"]
        self.assertEqual(ui["type"], "web")
        self.assertEqual(ui["entry"], "index.html")

    def test_readme_documents_the_entry_the_host_resolves(self):
        self.assertIn("payload/web/index.html", readme())

    def test_the_declared_icon_ships_with_the_package(self):
        icons = manifest()["icons"]
        self.assertEqual(icons["ico"], "payload/icons/deckcraft.ico")
        self.assertTrue(ICON.is_file(), "manifest 声明了 icons，包里就得有那个文件")
        self.assertTrue(ICON.read_bytes().startswith(b"\x00\x00\x01\x00"), "要是一个真的 ICO")


class NoticeAndManifestTest(unittest.TestCase):
    def test_the_notice_ships_with_the_package(self):
        self.assertTrue(NOTICE.is_file(), "随包声明 package/NOTICE-deckcraft.md 要在")
        text = NOTICE.read_text(encoding="utf-8")
        self.assertIn("storytold/deckcraft", text, "要写上游仓库")
        self.assertIn("v0.21.0", text, "要写钉住的上游版本")
        self.assertIn("payload/web/", text)
        self.assertIn("payload/bin/deckcraft-cli", text)
        self.assertIn("MIT License", text)
        self.assertIn("Apache License", text)
        self.assertIn("trademark", text)

    def test_the_manifest_declares_no_config_form(self):
        data = manifest()
        for key in ("config", "configSchema", "configCheck", "modes"):
            self.assertNotIn(key, data, f"操作员确认 no-schema：不该声明 {key}")


class GlossaryAndAdrTest(unittest.TestCase):
    def test_glossary_exists_and_defines_the_project_vocabulary(self):
        self.assertTrue(GLOSSARY.is_file(), "GLOSSARY.md 要在")
        text = GLOSSARY.read_text(encoding="utf-8")
        for term in (
            "prebuild",
            "镜像版本目录",
            "薄封装",
            "读根",
            "写根",
            "recent",
            "blob 交回",
            "stateWarning",
            "drift 测试",
        ):
            self.assertIn(term, text, f"术语表要解释 {term}")

    def test_the_adr_records_the_four_decisions(self):
        self.assertTrue(ADR.is_file(), "ADR 要在")
        text = ADR.read_text(encoding="utf-8")
        # 1) WebASM 站占 payload/web 根、ui.entry 的形状
        self.assertIn("payload/web", text, "要记 payload/web 摊平的决定")
        self.assertIn("ui.entry", text, "要记 ui.entry 的形状")
        self.assertIn("base href", text, "要记宿主注入的 base href")
        # 2) 跳过 Vite 但不删 payload/web
        self.assertIn("Vite", text, "要记跳过 Vite 的决定")
        self.assertIn("不删", text, "要记不删 payload/web")
        # 3) 只做无头 + 边界交上游
        self.assertIn("headless-only", text)
        self.assertIn("upstream-plus-resolve", text)
        self.assertIn("--automation-read-root", text)
        # 4) 薄封装由实测裁定
        self.assertIn("impl-volunteers", text)
        self.assertIn("headless_probe.py", text, "要给出重跑实测的工具")


class AcceptanceRecordTest(unittest.TestCase):
    def test_the_record_exists_and_says_what_was_not_verified(self):
        self.assertTrue(ACCEPTANCE.is_file(), "docs/acceptance-0.1.0.md 要在")
        text = ACCEPTANCE.read_text(encoding="utf-8")
        self.assertIn("未能在本机验证的风险", text, "要诚实写清本环境没验证的东西")
        self.assertIn("24 个薄封装", text, "要写能力面裁定结果")
        self.assertIn("v0.21.0", text, "要写上游钉住的版本")
        self.assertIn("2025-06-18", text, "要写实测到的 MCP 协议版本")

    def test_the_record_names_the_commands_that_produce_the_evidence(self):
        text = ACCEPTANCE.read_text(encoding="utf-8")
        for command in (
            "cargo test",
            'python -m unittest discover -s scripts/tests -p "test_*.py"',
            "sh build.sh deckcraft 0.1.0",
            "DECKCRAFT_SKIP_PREBUILD=1",
            "scripts/prebuild_mirror.py upload",
            "scripts/headless_probe.py",
        ):
            self.assertIn(command, text, f"验收记录要给出可重跑的命令：{command}")

    def test_the_record_lists_the_spk_contents(self):
        text = ACCEPTANCE.read_text(encoding="utf-8")
        for entry in (
            "payload/web/index.html",
            "payload/bin/deckcraft-cli.exe",
            "payload/bin/deckcraft.exe",
            "NOTICE-deckcraft.md",
        ):
            self.assertIn(entry, text, f"要列出 .spk 的内容清单：{entry}")


class ChangelogTest(unittest.TestCase):
    def test_changelog_parses_and_belongs_to_this_plugin(self):
        data = json.loads(CHANGELOG.read_text(encoding="utf-8"))
        self.assertEqual(data["schema"], 1)
        self.assertEqual(data["id"], "deckcraft")
        self.assertIsInstance(data["releases"], list)

    def test_the_0_1_0_release_is_recorded(self):
        data = json.loads(CHANGELOG.read_text(encoding="utf-8"))
        releases = {entry["version"]: entry for entry in data["releases"]}
        self.assertIn("0.1.0", releases, "要有 0.1.0 条目")
        entry = releases["0.1.0"]
        self.assertEqual(entry["version"], manifest()["version"])
        self.assertTrue(entry["changes"], "要列出改了什么")
        joined = "\n".join(entry["changes"])
        for needle in ("capabilities", "ui", "prebuild", "x86_64-pc-windows-msvc"):
            self.assertIn(needle, joined, f"changelog 要提到 {needle}")


if __name__ == "__main__":
    unittest.main()
