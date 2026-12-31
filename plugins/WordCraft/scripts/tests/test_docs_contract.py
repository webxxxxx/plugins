"""Docs contract: README, changelog, GLOSSARY, ADR, NOTICE and the UI declaration.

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
NOTICE = REPO / "package" / "NOTICE-wordcraft.md"
MANIFEST = REPO / "package" / "manifest.json"
ADR = REPO / "docs" / "adr" / "0001-wordcraft-prebuild-and-ui.md"
ACCEPTANCE = REPO / "docs" / "acceptance-0.1.0.md"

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

    def test_the_table_lists_exactly_the_24_declared_capabilities(self):
        declared = {item["name"]: item["effect"] for item in manifest()["capabilities"]}
        rows = self.readme_rows()

        self.assertEqual(len(declared), 24, "manifest 应当是 24 项")
        self.assertEqual(
            rows,
            declared,
            "README 能力表与 manifest 不一致（多了/少了或 effect 不同）",
        )

    def test_the_readme_states_the_capability_count(self):
        self.assertIn("## 能力（24 项）", readme())
        self.assertIn("24 项 = 3 个模板能力", readme())

    def test_the_readme_explains_the_colliding_upstream_batch(self):
        text = readme()
        self.assertIn("19 个", text, "要写清上游工具面是 19 个")
        self.assertIn('call {"tool": "batch"', text, "要指出上游 batch 仍可用 call 调")

    def test_the_table_covers_every_group_of_capabilities(self):
        text = readme()
        for group in ("模板能力", "通用透传", "薄封装"):
            self.assertIn(group, text, f"README 要提到 {group}")


class ReadmeSectionsTest(unittest.TestCase):
    def test_self_hosted_ui_entry_is_documented(self):
        text = readme()
        self.assertIn("payload/web/index.html", text, "要写 ui.entry 解析到哪个文件")
        self.assertIn("index.html", text)

    def test_readme_documents_the_ui_declaration(self):
        text = readme()
        self.assertIn("ui.type = web", text, "README 要写清 ui.type = web")
        self.assertIn("ui.entry = index.html", text)

    def test_the_vite_skip_does_not_delete_payload_web(self):
        text = readme()
        self.assertIn("不删", text, "要写清无页分支不删 package/payload/web")
        self.assertIn("self-hosted UI", text)

    def test_file_boundary_is_documented(self):
        text = readme()
        self.assertIn("data/read", text, "要写默认读根 <插件>/data/read")
        self.assertIn("data/write", text, "要写默认写根 <插件>/data/write")
        self.assertIn("写根", text)

    def test_config_keys_are_all_documented(self):
        text = readme()
        for key in ("cli_path", "read_roots", "write_root", "timeout_ms", "extra_args", "env"):
            self.assertIn(key, text, f"配置键 {key} 要写进 README")

    def test_build_and_mirror_flow_is_documented(self):
        text = readme()
        for needle in (
            "WORDCRAFT_SKIP_PREBUILD",
            "WORDCRAFT_PREBUILD_BASE",
            "prepare_payload.py",
            "prebuild_mirror.py",
            "prebuild/wordcraft/v0.22.0",
            "scripts/qiniu_prebuild.py",
        ):
            self.assertIn(needle, text, f"README 要写清构建/镜像流程：{needle}")

    def test_the_automation_root_flags_are_documented(self):
        text = readme()
        self.assertIn("--headless", text)
        self.assertIn("--automation-read-root", text)
        self.assertIn("--automation-write-root", text)

    def test_licence_is_documented(self):
        text = readme()
        self.assertIn("package/NOTICE-wordcraft.md", text, "要指向随包声明")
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

    def test_readme_documents_the_ui_row_of_the_manifest(self):
        self.assertIn("payload/web/index.html", readme())


class NoticeAndManifestTest(unittest.TestCase):
    def test_the_notice_ships_with_the_package(self):
        self.assertTrue(NOTICE.is_file(), "随包声明 package/NOTICE-wordcraft.md 要在")
        text = NOTICE.read_text(encoding="utf-8")
        self.assertIn("storytold/wordcraft", text, "要写上游仓库")
        self.assertIn("v0.22.0", text, "要写钉住的上游版本")
        self.assertIn("payload/web/", text)
        self.assertIn("payload/bin/wordcraft-cli", text)

    def test_the_manifest_does_not_declare_icons_the_build_never_produces(self):
        # 构建脚本不抽图标：manifest 声明了 icons 而包里没那个文件会让打包/安装落位失败。
        self.assertNotIn("icons", manifest(), "不要在 manifest 里声明 payload 里不存在的图标")


class GlossaryAndAdrTest(unittest.TestCase):
    def test_glossary_exists_and_defines_the_project_vocabulary(self):
        self.assertTrue(GLOSSARY.is_file(), "GLOSSARY.md 要在")
        text = GLOSSARY.read_text(encoding="utf-8")
        for term in ("prebuild 资产", "prebuild 镜像", "自带 UI", "薄封装", "读根", "recent", "blob"):
            self.assertIn(term, text, f"术语表要解释 {term}")

    def test_the_adr_records_both_decisions(self):
        self.assertTrue(ADR.is_file(), "ADR 要在")
        text = ADR.read_text(encoding="utf-8")
        self.assertIn("payload/web", text, "要记 payload/web 摊平的决定")
        self.assertIn("ui.entry = index.html", text, "要记 ui.entry 的形状")
        self.assertIn("WORDCRAFT_SKIP_PREBUILD", text, "要记跳过 prebuild 的形状")
        self.assertIn("WORDCRAFT_PREBUILD_BASE", text, "要记七牛镜像基址的环境变量")
        self.assertIn("版本目录不可变", text, "要记镜像版本目录不可变")


class AcceptanceRecordTest(unittest.TestCase):
    def test_the_record_exists_and_says_what_was_not_verified(self):
        self.assertTrue(ACCEPTANCE.is_file(), "docs/acceptance-0.1.0.md 要在")
        text = ACCEPTANCE.read_text(encoding="utf-8")
        self.assertIn("没能验证", text, "要诚实写清本环境没验证的东西")
        self.assertIn("24 项", text, "要写能力面数量")
        self.assertIn("v0.22.0", text, "要写上游钉住的版本")

    def test_the_record_names_the_commands_that_produce_the_evidence(self):
        text = ACCEPTANCE.read_text(encoding="utf-8")
        for command in (
            "cargo test",
            "python3 -m unittest discover -s scripts/tests",
            "WORDCRAFT_SKIP_PREBUILD=1 sh build.sh",
            "scripts/prebuild_mirror.py upload",
        ):
            self.assertIn(command, text, f"验收记录要给出可重跑的命令：{command}")


class ChangelogTest(unittest.TestCase):
    def test_changelog_parses_and_belongs_to_this_plugin(self):
        data = json.loads(CHANGELOG.read_text(encoding="utf-8"))
        self.assertEqual(data["schema"], 1)
        self.assertEqual(data["id"], "wordcraft")
        self.assertIsInstance(data["releases"], list)


if __name__ == "__main__":
    unittest.main()
