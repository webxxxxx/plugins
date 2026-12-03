#!/usr/bin/env python3
"""推送目录文件的循环：别的 release 同时改同一批文件时，rebase 会冲突。

`push_catalog.sh` 的约定是「每次从最新的 main 重新生成，再直接 push」：生成物在
rebase 里必然冲突（两边都改了同一段 JSON），重新生成才是正确的合并结果。这里用
一个假仓库把两种情况都钉住：抢先推上来的提交不会挡住我们，推不上去时 fail / warn
两种收尾都按预期走。

Run from `tools/ci`: `python3 -m unittest -q test_catalog_push`.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / ".github" / "scripts" / "push_catalog.sh"

# 假的生成器：目录内容只取决于 input.json。真实那个读 manifest 和 release。
GENERATOR = """\
import json, pathlib
version = pathlib.Path("input.json").read_text().strip()
pathlib.Path("docs").mkdir(exist_ok=True)
pathlib.Path("docs/plugins.json").write_text(json.dumps({"version": version}) + "\\n")
pathlib.Path("docs/plugins.md").write_text("# catalog v" + version + "\\n")
pathlib.Path("plugins/demo").mkdir(parents=True, exist_ok=True)
pathlib.Path("plugins/demo/changelog.json").write_text(json.dumps({"version": version}) + "\\n")
"""


def run(args, cwd, env=None):
    return subprocess.run(args, cwd=str(cwd), text=True, capture_output=True, env=env)


def git(*args, cwd):
    return run(["git", *args], cwd=cwd)


class CatalogPushTest(unittest.TestCase):
    def setUp(self):
        if os.name == "nt":
            # CI 只在 Linux 上跑这条；Windows 的 git-bash 收不了这里传过去的路径。
            self.skipTest("POSIX shell test; runs on the Linux CI job")
        if not (shutil.which("bash") and shutil.which("git")):
            self.skipTest("needs bash and git")
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.origin = self.root / "origin.git"
        self.a = self.root / "a"
        self.b = self.root / "b"
        done = git("init", "-q", "--bare", "-b", "main", str(self.origin), cwd=self.root)
        self.assertEqual(done.returncode, 0, done.stderr)
        for clone in (self.a, self.b):
            done = git("clone", "-q", str(self.origin), str(clone), cwd=self.root)
            self.assertEqual(done.returncode, 0, done.stderr)
        self.seed()

    def tearDown(self):
        self._tmp.cleanup()

    def seed(self):
        """a 里放一份还没生成过的旧目录并推上去；b 跟上，模拟另一个在跑的 release。"""
        (self.a / "docs").mkdir()
        (self.a / "plugins" / "demo").mkdir(parents=True)
        (self.a / "changelog").mkdir()
        (self.a / ".github" / "scripts").mkdir(parents=True)
        (self.a / "input.json").write_text("1\n")
        # 提交上去的是「还没生成过」的旧内容：生成一次才会有 diff。
        (self.a / "docs" / "plugins.json").write_text('{"version": "0"}\n')
        (self.a / "docs" / "plugins.md").write_text("# catalog v0\n")
        (self.a / "plugins" / "demo" / "changelog.json").write_text('{"version": "0"}\n')
        (self.a / "changelog" / "svcd.json").write_text('{"version": "0"}\n')
        (self.a / ".github" / "scripts" / "update_plugin_list.py").write_text(GENERATOR)
        self.assertEqual(git("add", "-A", cwd=self.a).returncode, 0)
        self.assertEqual(
            git(
                "-c", "user.name=test", "-c", "user.email=test@example.com",
                "commit", "-qm", "base", cwd=self.a,
            ).returncode,
            0,
        )
        self.assertEqual(git("push", "-q", "origin", "main", cwd=self.a).returncode, 0)
        self.assertEqual(git("pull", "-q", "--ff-only", "origin", "main", cwd=self.b).returncode, 0)

    def hook(self, body: str) -> None:
        path = self.a / ".git" / "hooks" / "pre-push"
        path.write_text("#!/bin/sh\n" + body + "exit 0\n")
        path.chmod(0o755)

    def push_catalog(self, mode: str):
        env = dict(os.environ, PUSH_CATALOG_SLEEP="0")
        return run(
            [
                "bash", SCRIPT.as_posix(), "docs: update plugin list", mode,
                "docs", "plugins/*/changelog.json", "changelog/svcd.json", "--",
                Path(sys.executable).as_posix(),
                ".github/scripts/update_plugin_list.py", "docs/plugins.md",
            ],
            cwd=self.a,
            env=env,
        )

    def test_a_concurrent_push_is_regenerated_not_rebased(self):
        # 第一次 push 之前，b 抢先推一个 version 2 的提交：a 的 push 被拒，
        # 脚本应当重新 fetch + 生成，而不是 rebase 出冲突。
        flag = (self.root / "b-pushed").as_posix()
        self.hook(
            f'if [ ! -f "{flag}" ]; then\n'
            f'  : > "{flag}"\n'
            f'  ( cd "{self.b.as_posix()}" && printf \'2\\n\' > input.json &&\n'
            '    git -c user.name=test -c user.email=test@example.com commit -qam v2 &&\n'
            '    git push -q origin main )\n'
            "fi\n"
        )
        result = self.push_catalog("fail")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("attempt 1", result.stdout)
        self.assertNotIn("CONFLICT", result.stdout + result.stderr)

        # 目录是「合并后的输入」重新生成的：version 2，而不是任何一侧的旧内容。
        shown = git("show", "main:docs/plugins.json", cwd=self.origin)
        self.assertEqual(json.loads(shown.stdout), {"version": "2"})
        log = git("log", "--oneline", "main", cwd=self.origin).stdout
        self.assertIn("v2", log)
        self.assertIn("docs: update plugin list", log)

    def test_warn_mode_keeps_the_step_green_when_the_push_never_lands(self):
        self.hook("exit 1\n")
        result = self.push_catalog("warn")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("could not push", result.stderr)

    def test_fail_mode_fails_the_step_when_the_push_never_lands(self):
        self.hook("exit 1\n")
        result = self.push_catalog("fail")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("::error::", result.stderr)


if __name__ == "__main__":
    unittest.main()
