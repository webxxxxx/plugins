"""Repo hygiene + CI workflow guards for the prebuild mirror (offline).

Two rules the spec pins down:

* the repository text never contains a Qiniu domain or a credential *value*
  (only variable names such as QINIU_ACCESS_KEY); the domain is treated as a
  credential and only ever arrives through `--domain` / `QINIU_DOMAIN`;
* the workflow exposes a credential-free dry-run job and an upload job that
  skips with an explicit message naming the missing secrets instead of failing.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
WORKFLOW = REPO / ".github" / "workflows" / "pdfcraft-prebuild.yml"

TEXT_SUFFIXES = {".py", ".md", ".json", ".yml", ".yaml", ".sh", ".toml", ".rs", ".txt"}
SKIP_DIRS = {".git", ".cache", "target", "dist", "out", "node_modules", ".worktrees", "package"}
SELF = Path(__file__).resolve()

DOMAIN_RE = re.compile(r"https?://[a-z0-9.-]*(qiniu|qbox|clouddn|qnssl)\.", re.I)
SECRET_RE = re.compile(
    r"(QINIU_ACCESS_KEY|QINIU_SECRET_KEY|access_key|secret_key)\s*[:=]\s*[\"'][A-Za-z0-9_-]{12,}[\"']"
)


def repo_text_files():
    for path in REPO.rglob("*"):
        if not path.is_file() or path.suffix not in TEXT_SUFFIXES:
            continue
        if path.resolve() == SELF:
            continue  # 这个文件自己写着要查的模式
        if any(part in SKIP_DIRS for part in path.relative_to(REPO).parts):
            continue
        yield path


class RepoHygieneTest(unittest.TestCase):
    def test_no_qiniu_domain_or_credential_value_is_hardcoded(self):
        offenders = []
        for path in repo_text_files():
            text = path.read_text(encoding="utf-8", errors="replace")
            for match in DOMAIN_RE.finditer(text):
                offenders.append("%s: %s" % (path.relative_to(REPO), match.group(0)))
            for match in SECRET_RE.finditer(text):
                offenders.append("%s: %s" % (path.relative_to(REPO), match.group(0)))
        self.assertEqual(offenders, [], "仓库里不能硬编码七牛域名或凭据值：%s" % offenders)

    def test_the_mirror_scripts_never_hardcode_a_base_and_read_it_from_the_environment(self):
        for name in ("prebuild_mirror.py", "qiniu_prebuild.py"):
            text = (REPO / "scripts" / name).read_text(encoding="utf-8")
            self.assertNotRegex(text, DOMAIN_RE, "%s 里出现了七牛域名" % name)
        mirror = (REPO / "scripts" / "prebuild_mirror.py").read_text(encoding="utf-8")
        self.assertIn("PDFCRAFT_PREBUILD_BASE", mirror)
        self.assertIn("QINIU_DOMAIN", mirror)
        self.assertIn("--domain", mirror)
        # 匿名读：取件与回读不注入凭据，只有上传才用 QINIU_ACCESS_KEY 等
        self.assertIn("public-read", mirror)

    def test_prebuild_json_carries_no_credential_or_mirror_domain(self):
        text = (REPO / "prebuild.json").read_text(encoding="utf-8")
        self.assertNotRegex(text, DOMAIN_RE)
        self.assertNotIn("QINIU_", text)


class WorkflowGuardTest(unittest.TestCase):
    def setUp(self):
        self.assertTrue(WORKFLOW.is_file(), "缺 GitHub workflow：%s" % WORKFLOW)
        self.text = WORKFLOW.read_text(encoding="utf-8")

    def _job_names(self):
        jobs_block = self.text.split("jobs:", 1)[1]
        names = []
        for line in jobs_block.splitlines():
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            indent = len(line) - len(line.lstrip())
            if indent == 2 and line.rstrip().endswith(":"):
                names.append(line.strip().split(":", 1)[0])
        return names

    def test_it_is_dispatchable_and_has_a_dry_run_and_an_upload_job(self):
        self.assertIn("workflow_dispatch:", self.text, "workflow 要能手动触发")
        job_names = self._job_names()
        self.assertGreaterEqual(len(job_names), 2, "要有 dry-run 与上传两个任务：%s" % job_names)
        self.assertTrue(any("dry" in name for name in job_names), job_names)
        self.assertTrue(
            any(name in ("mirror", "upload", "publish", "push") for name in job_names), job_names
        )

    def test_the_dry_run_job_needs_no_credentials(self):
        dry_run_block = self.text.split("  mirror:", 1)[0]
        self.assertNotIn("QINIU_ACCESS_KEY: ${{", dry_run_block)
        self.assertIn("scripts/prebuild_mirror.py plan", dry_run_block)
        self.assertIn("--dry-run", dry_run_block)
        self.assertIn("tests/prebuild", dry_run_block, "dry-run 任务顺带跑离线单测")

    def test_credentials_come_from_secrets_only(self):
        self.assertIn("${{ secrets.QINIU_ACCESS_KEY }}", self.text)
        self.assertIn("${{ secrets.QINIU_SECRET_KEY }}", self.text)
        self.assertIn("${{ secrets.QINIU_BUCKET }}", self.text)
        self.assertIn("${{ secrets.QINIU_DOMAIN }}", self.text)
        self.assertNotRegex(self.text, DOMAIN_RE, "workflow 里只出现变量名，不出现域名")

    def test_the_upload_job_skips_and_names_what_is_missing(self):
        self.assertIn(
            "steps.creds.outputs.ready == 'true'",
            self.text,
            "装 SDK 与上传要被 secrets 守卫门住，缺凭据时跳过而不是失败",
        )
        self.assertIn("GITHUB_OUTPUT", self.text)
        self.assertIn("id: creds", self.text)
        for name in ("QINIU_ACCESS_KEY", "QINIU_SECRET_KEY", "QINIU_BUCKET", "QINIU_DOMAIN"):
            self.assertIn(name, self.text, "守卫要检查 %s" % name)
        self.assertIn("跳过上传", self.text)
        self.assertIn("missing", self.text, "守卫要把缺的变量名列出来")
        self.assertNotIn("echo $QINIU_ACCESS_KEY", self.text)
        self.assertNotIn('echo "$QINIU_ACCESS_KEY"', self.text)

    def test_nothing_uploads_a_version_directory_that_already_exists(self):
        self.assertIn("scripts/prebuild_mirror.py upload", self.text)
        mirror = (REPO / "scripts" / "prebuild_mirror.py").read_text(encoding="utf-8")
        self.assertIn("版本目录 %s/%s/ 已存在", mirror)
        self.assertIn("不可变", mirror)


if __name__ == "__main__":
    unittest.main()
