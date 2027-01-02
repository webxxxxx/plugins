"""Contract + end-to-end checks for `build.sh` and the payload it produces.

The static half always runs: it locks down what `build.sh` may and may not do
(payload order, no `rm -rf package/payload/web`, the headless / `WEBXUI_NO_WEB_UI`
switch, `build.json` untouched).

The end-to-end half runs only with `PDFCRAFT_BUILD_SH_E2E=1`: it copies the repo
into a temp directory, stages the fixture prebuild assets in `.cache/prebuild/`
and really runs `sh build.sh pdfcraft 0.1.0 x86_64-pc-windows-msvc`. It is opt-in
because it needs the Rust toolchain plus the target installed (CI dry-run jobs
have neither).
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from prebuild_fixture import (  # noqa: E402
    REPO,
    VERSION,
    WEB_NAME,
    WIN,
    WIN_NAME,
    Fixture,
)

BUILD_SH = REPO / "build.sh"
BUILD_JSON = REPO / "build.json"
E2E_ENV = "PDFCRAFT_BUILD_SH_E2E"


class BuildJsonContractTest(unittest.TestCase):
    def test_build_json_is_the_template_one(self):
        record = json.loads(BUILD_JSON.read_text(encoding="utf-8"))
        self.assertEqual(
            record,
            {
                "build": {
                    "command": ["sh", "build.sh", "{name}", "{version}", "{platform}"],
                    "artifact": "out/{name}",
                }
            },
            "build.json 不能改：打包器按这个形状调 build.sh",
        )


class BuildShContractTest(unittest.TestCase):
    def setUp(self):
        self.text = BUILD_SH.read_text(encoding="utf-8")
        # 注释里会写「绝不能 rm -rf」这种话；这里只看真正会执行的命令行
        self.code = "\n".join(
            line for line in self.text.splitlines() if not line.lstrip().startswith("#")
        )

    def test_prepare_payload_runs_first_and_before_cargo(self):
        prepare_at = self.text.index("scripts/prepare_payload.py")
        cargo_at = self.text.index("cargo build --release --target")
        self.assertLess(prepare_at, cargo_at, "prepare_payload.py 必须在 cargo 之前跑")
        self.assertIn('--platform "$PLATFORM"', self.text)

    def test_it_passes_the_platform_and_the_repo_root_to_prepare_payload(self):
        self.assertIn('--root "$HERE"', self.text)

    def test_no_rm_rf_anywhere_so_the_flattened_web_tree_survives(self):
        self.assertNotIn("rm -rf", self.code, "自带 UI 项目绝不能 rm -rf package/payload/web")
        self.assertNotIn("rm -r", self.code)
        self.assertNotIn("rmdir", self.code)

    def test_the_headless_and_webxui_no_web_ui_switch_is_kept(self):
        self.assertIn('"${WEBXUI_NO_WEB_UI:-}" = "1"', self.text)
        self.assertIn('.workbench/project.json', self.text)
        self.assertIn('"headless"', self.text)
        self.assertIn("webxui/pages/*.svelte", self.text)

    def test_skipping_the_frontend_keeps_payload_web_and_says_so(self):
        self.assertIn("skipping the Vite frontend build", self.text)
        self.assertIn("keeping package/payload/web", self.text)

    def test_a_missing_python_is_a_hard_failure_not_a_silent_skip(self):
        self.assertIn("python3 python py", self.text, "要按 python3/python/py 顺序找解释器")
        self.assertIn("找不到可用的 Python 3.8+", self.text)
        self.assertIn("不静默跳过", self.text)
        python_block = self.text.split("# --- 2/3", 1)[0]
        self.assertIn("exit 1", python_block, "缺 python 时必须 exit 1")

    def test_the_interpreter_probe_really_runs_the_candidate(self):
        """Windows 的 Git bash 里 `python3` 可能是个跑不起来的 shim（实测 exit 49）。"""
        self.assertIn("sys.version_info >= (3, 8)", self.text)
        self.assertIn('command -v "$candidate" >/dev/null 2>&1 &&', self.text)

    def test_it_still_builds_the_rust_backend_and_copies_out_the_artifact(self):
        self.assertIn("cargo build --release --target", self.text)
        self.assertIn('cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe"', self.text)
        self.assertIn('cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME"', self.text)

    def test_the_svelte_frontend_is_only_built_when_pages_exist(self):
        self.assertIn('sh "$HERE/webxui/build-frontend.sh" "$HERE"', self.text)

    def test_gitignore_keeps_the_upstream_products_out_of_the_repo(self):
        gitignore = (REPO / ".gitignore").read_text(encoding="utf-8").splitlines()
        for entry in ("package/payload/web/", "package/payload/bin/", ".cache/"):
            self.assertIn(entry, [line.strip() for line in gitignore], "缺 .gitignore 项 %s" % entry)


def copy_repo(destination: Path) -> None:
    """Copy the buildable parts of this repo into `destination` (no target/.git/.cache)."""

    def ignore(directory, names):
        skipped = {".git", "target", "out", "dist", "node_modules", ".scratch", ".cache", "__pycache__"}
        return [name for name in names if name in skipped or name.endswith(".pyc")]

    shutil.copytree(REPO, destination, ignore=ignore, dirs_exist_ok=True)
    payload = destination / "package" / "payload"
    if payload.exists():
        shutil.rmtree(payload)


@unittest.skipUnless(os.environ.get(E2E_ENV) == "1", "set %s=1 to run the real build.sh" % E2E_ENV)
class BuildShEndToEndTest(unittest.TestCase):
    def _run_build(self, extra_env=None):
        # mkdtemp + addCleanup keeps the tree alive for the assertions below.
        tmp = tempfile.mkdtemp(prefix="pdfcraft-build-e2e-")
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        fx = Fixture(tmp)
        copy = fx.tmpdir / "build"
        copy_repo(copy)
        # 把 fixture 的 prebuild.json 放到副本里，资产进副本的 .cache（不再访问网络）
        (copy / "prebuild.json").write_text(
            fx.prebuild_path.read_text(encoding="utf-8"), encoding="utf-8"
        )
        fx.stage_cache([WEB_NAME, WIN_NAME], root=copy)

        env = fx.env(extra_env or {})
        result = subprocess.run(
            ["sh", "build.sh", "pdfcraft", "0.1.0", WIN],
            cwd=str(copy),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        return result, copy

    def test_a_windows_build_keeps_the_flattened_web_site_and_places_both_binaries(self):
        result, copy = self._run_build()

        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertTrue((copy / "package" / "payload" / "web" / "index.html").is_file())
        self.assertTrue((copy / "package" / "payload" / "web" / "assets" / "app.js").is_file())
        self.assertTrue((copy / "package" / "payload" / "bin" / "pdfcraft-cli.exe").is_file())
        self.assertFalse((copy / "package" / "payload" / "bin" / "pdfcraft.exe").exists())
        self.assertTrue((copy / "out" / "pdfcraft.exe").is_file(), "cargo 产物要拷到 out/{name}")

        html = (copy / "package" / "payload" / "web" / "index.html").read_text(encoding="utf-8")
        self.assertIn('src="./assets/app.js"', html)

        # 构建顺序：prepare_payload → 跳过 Vite → cargo build
        step1 = result.stderr.index("[1/3] prepare_payload.py")
        step2 = result.stderr.index("[2/3]")
        step3 = result.stderr.index("[3/3] cargo build")
        self.assertLess(step1, step2)
        self.assertLess(step2, step3)
        self.assertIn("keeping package/payload/web", result.stderr)

    def test_skip_prebuild_still_builds_and_leaves_the_placeholder_entry(self):
        result, copy = self._run_build({"PDFCRAFT_SKIP_PREBUILD": "1"})

        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        index = copy / "package" / "payload" / "web" / "index.html"
        self.assertTrue(index.is_file())
        self.assertIn("WebASM 站未包含", index.read_text(encoding="utf-8"))
        self.assertTrue((copy / "out" / "pdfcraft.exe").is_file())


if __name__ == "__main__":
    unittest.main()
