"""Tests for scripts/prebuild_mirror.py — the DeckCraft mirror upload flow.

Run with:  python -m unittest discover -s scripts/tests -p "test_*.py"

The seam is the CLI (`scripts/prebuild_mirror.py <mode>`) plus the two library
functions the CLI is built from (mirror_manifest / verify_remote). Every case
works against a throw-away repo root with tiny fixture assets and a `file://`
"public base", so nothing here touches the network or the real 60 MB archives.
A fake `qiniu` package mirrors the bucket into a local directory, which makes
the readback verification a real round trip.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
REPO = SCRIPTS.parent

FAKE_QINIU = r'''
import json
import os
from pathlib import Path


class _Info:
    def __init__(self, status_code, text_body=""):
        self.status_code = status_code
        self.text_body = text_body


class Auth:
    def __init__(self, access_key, secret_key):
        self.access_key = access_key
        self.secret_key = secret_key

    def upload_token(self, bucket, key, expires=3600):
        return "%s|%s|%s" % (bucket, key, expires)


def _record(op, key, data, mime):
    log = os.environ.get("FAKE_QINIU_LOG", "")
    if log:
        with open(log, "a", encoding="utf-8") as handle:
            handle.write(json.dumps({"op": op, "key": key, "size": len(data), "mime": mime or ""}) + "\n")
    root = os.environ.get("FAKE_QINIU_BUCKET_DIR", "")
    if root:
        target = Path(root) / key
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    return {"key": key, "hash": "fake-etag"}, _Info(200)


def put_file(token, key, path, mime_type=None):
    with open(path, "rb") as handle:
        data = handle.read()
    return _record("put_file", key, data, mime_type)


def put_data(token, key, data, mime_type=None):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return _record("put_data", key, data, mime_type)
'''


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Fixture:
    """A throw-away repo root with prebuild.json + tiny assets in a fake release."""

    def __init__(self, tmpdir: str):
        self.root = Path(tmpdir) / "repo"
        self.root.mkdir(parents=True)
        self.release = Path(tmpdir) / "release"
        (self.release).mkdir(parents=True)
        self.version = "v0.20.0"
        self.prefix = "prebuild/deckcraft"

        web = self.release / "deckcraft-web-0.20.0.zip"
        web.write_bytes(b"PK\x03\x04 fake web zip")
        cli_windows = self.release / "deckcraft-0.20.0-windows-x64-portable.zip"
        cli_windows.write_bytes(b"PK\x03\x04 fake windows cli")
        cli_linux = self.release / "deckcraft-0.20.0-linux-x86_64.tar.gz"
        cli_linux.write_bytes(b"\x1f\x8b fake linux cli")

        sums_lines = "".join(
            "%s  %s\n" % (sha256_of(path), path.name)
            for path in sorted([web, cli_windows, cli_linux], key=lambda item: item.name)
        )
        sums = self.release / "SHA256SUMS.txt"
        sums.write_bytes(sums_lines.encode("utf-8"))

        self.prebuild = {
            "cli": [
                {
                    "name": cli_windows.name,
                    "platforms": ["x86_64-pc-windows-msvc"],
                    "sha256": sha256_of(cli_windows),
                    "size": cli_windows.stat().st_size,
                },
                {
                    "name": cli_linux.name,
                    "platforms": ["x86_64-unknown-linux-gnu"],
                    "sha256": sha256_of(cli_linux),
                    "size": cli_linux.stat().st_size,
                },
            ],
            "release_base": self.release.as_uri(),
            "sums_asset": "SHA256SUMS.txt",
            "sums_sha256": sha256_of(sums),
            "version": self.version,
            "web": {
                "name": web.name,
                "sha256": sha256_of(web),
                "size": web.stat().st_size,
            },
        }
        self.prebuild_path = self.root / "prebuild.json"
        self.prebuild_path.write_text(json.dumps(self.prebuild, indent=2), encoding="utf-8")
        self.asset_names = [web.name, cli_windows.name, cli_linux.name]

        # 假 qiniu 包：上传就是把字节拷进 FAKE_QINIU_BUCKET_DIR，回读就走 file:// 读它
        self.sdk_root = Path(tmpdir) / "fake-sdk"
        package = self.sdk_root / "qiniu"
        package.mkdir(parents=True, exist_ok=True)
        (package / "__init__.py").write_text(FAKE_QINIU, encoding="utf-8")

    def env(self, extra=None):
        env = {
            key: value
            for key, value in os.environ.items()
            if key
            not in (
                "DECKCRAFT_PREBUILD_BASE",
                "QINIU_ACCESS_KEY",
                "QINIU_SECRET_KEY",
                "QINIU_BUCKET",
                "QINIU_DOMAIN",
                "FAKE_QINIU_LOG",
                "FAKE_QINIU_BUCKET_DIR",
            )
        }
        env["PYTHONIOENCODING"] = "utf-8"
        # 假的 qiniu 包放在 PYTHONPATH 前面：真正上传永远不碰网络
        path_parts = [str(self.sdk_root)]
        if env.get("PYTHONPATH"):
            path_parts.append(env["PYTHONPATH"])
        env["PYTHONPATH"] = os.pathsep.join(path_parts)
        if extra:
            env.update(extra)
        return env

    def run(self, args, extra_env=None):
        return subprocess.run(
            [sys.executable, str(SCRIPTS / "prebuild_mirror.py"), "--root", str(self.root)] + list(args),
            env=self.env(extra_env),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )

    def cache_dir(self):
        return self.root / ".cache" / "prebuild" / self.version


class MirrorManifestTest(unittest.TestCase):
    def test_the_upload_manifest_is_derived_from_prebuild_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.run(["manifest"])
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads(result.stdout)

            self.assertEqual(manifest["schema"], 1)
            self.assertEqual(manifest["prefix"], "prebuild/deckcraft")
            self.assertEqual(manifest["version"], "v0.20.0")
            names = sorted(entry["name"] for entry in manifest["files"])
            self.assertEqual(
                names,
                sorted(
                    [
                        fx.prebuild["web"]["name"],
                        fx.prebuild["cli"][0]["name"],
                        fx.prebuild["cli"][1]["name"],
                        "SHA256SUMS.txt",
                    ]
                ),
            )
            by_name = {entry["name"]: entry for entry in manifest["files"]}
            web = by_name[fx.prebuild["web"]["name"]]
            self.assertEqual(web["sha256"], fx.prebuild["web"]["sha256"])
            self.assertEqual(web["size"], fx.prebuild["web"]["size"])
            windows = by_name[fx.prebuild["cli"][0]["name"]]
            self.assertEqual(windows["platforms"], ["x86_64-pc-windows-msvc"])
            sums = by_name["SHA256SUMS.txt"]
            self.assertEqual(sums["sha256"], fx.prebuild["sums_sha256"])
            self.assertEqual(manifest["tag"], "v0.20.0")
            self.assertEqual(manifest["releaseUrl"], fx.release.as_uri() + "/")

    def test_manifest_writes_to_a_file_when_asked(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            out = Path(tmp) / "upload-manifest.json"
            result = fx.run(["manifest", "--out", str(out)])
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(out.is_file())
            self.assertEqual(json.loads(out.read_text(encoding="utf-8"))["version"], "v0.20.0")


class PlanAndLocalTest(unittest.TestCase):
    def test_plan_dry_runs_without_credentials_and_lists_every_key(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.run(["plan"])
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            for name in fx.asset_names + ["SHA256SUMS", "manifest.json"]:
                self.assertIn("prebuild/deckcraft/v0.20.0/%s" % name, result.stdout)
            self.assertIn("dry run", result.stdout)

    def test_plan_refuses_when_an_asset_digest_does_not_match_prebuild_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            tampered = fx.cache_dir() / fx.prebuild["web"]["name"]
            tampered.parent.mkdir(parents=True, exist_ok=True)
            tampered.write_bytes(b"PK\x03\x04 tampered bytes")
            result = fx.run(["plan"])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(fx.prebuild["web"]["name"], result.stderr)

    def test_local_out_dir_writes_the_mirror_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            out = Path(tmp) / "mirror"
            result = fx.run(["local", "--out-dir", str(out)])
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            base = out / "prebuild" / "deckcraft" / "v0.20.0"
            for name in fx.asset_names:
                self.assertTrue((base / name).is_file(), name)
            sums = (base / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
            record = json.loads((base / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(record["prefix"], "prebuild/deckcraft/v0.20.0/")
            self.assertEqual(record["version"], "v0.20.0")
            self.assertEqual(len(record["files"]), 4)
            self.assertEqual(len(sums), 4)
            for line in sums:
                digest, name = line.split("  ", 1)
                entry = next(item for item in record["files"] if item["name"] == name)
                self.assertEqual(digest, entry["sha256"])
                self.assertEqual((base / name).stat().st_size, entry["size"])


class ImmutableVersionDirTest(unittest.TestCase):
    def _bucket(self, tmp, fx):
        bucket = Path(tmp) / "bucket"
        bucket.mkdir(exist_ok=True)
        return bucket

    def test_upload_refuses_when_the_version_directory_already_exists(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = self._bucket(tmp, fx)
            existing = bucket / "prebuild" / "deckcraft" / "v0.20.0" / "manifest.json"
            existing.parent.mkdir(parents=True, exist_ok=True)
            existing.write_text('{"version": "v0.20.0"}', encoding="utf-8")
            log = Path(tmp) / "fake-qiniu.log"

            result = fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_LOG": str(log),
                },
            )

            self.assertNotEqual(result.returncode, 0, "版本目录已存在必须报错退出")
            self.assertIn("prebuild/deckcraft/v0.20.0", result.stderr)
            self.assertIn("不可变", result.stderr)
            self.assertFalse(log.exists(), "拒绝覆盖时一个对象都不该上传")
            self.assertEqual(
                json.loads(existing.read_text(encoding="utf-8")),
                {"version": "v0.20.0"},
                "已有对象不能被改动",
            )

    def test_upload_without_a_domain_explains_what_is_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.run(
                ["upload"],
                {"QINIU_ACCESS_KEY": "ak", "QINIU_SECRET_KEY": "sk", "QINIU_BUCKET": "bucket"},
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("QINIU_DOMAIN", result.stderr)
            self.assertIn("不可变", result.stderr)


class UploadAndVerifyTest(unittest.TestCase):
    def test_upload_then_reads_back_every_object(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            log = Path(tmp) / "fake-qiniu.log"

            result = fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_LOG": str(log),
                    "FAKE_QINIU_BUCKET_DIR": str(bucket),
                },
            )

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            uploaded = [json.loads(line)["key"] for line in log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(
                uploaded,
                [
                    # 资产按文件名（ASCII）排序，然后才是生成的两个元数据对象
                    "prebuild/deckcraft/v0.20.0/SHA256SUMS.txt",
                    "prebuild/deckcraft/v0.20.0/deckcraft-0.20.0-linux-x86_64.tar.gz",
                    "prebuild/deckcraft/v0.20.0/deckcraft-0.20.0-windows-x64-portable.zip",
                    "prebuild/deckcraft/v0.20.0/deckcraft-web-0.20.0.zip",
                    "prebuild/deckcraft/v0.20.0/SHA256SUMS",
                    "prebuild/deckcraft/v0.20.0/manifest.json",
                ],
                "先资产（按名排序）、再 SHA256SUMS、最后 manifest.json",
            )
            self.assertIn("回读校验通过", result.stdout)
            self.assertIn("6", result.stdout)

            # 第二次同样的上传必须被不可变规则挡住
            again = fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_BUCKET_DIR": str(bucket),
                },
            )
            self.assertNotEqual(again.returncode, 0)
            self.assertIn("不可变", again.stderr)

    def test_verify_reports_a_tampered_asset(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_BUCKET_DIR": str(bucket),
                },
            )
            target = bucket / "prebuild" / "deckcraft" / "v0.20.0" / fx.prebuild["web"]["name"]
            target.write_bytes(b"PK\x03\x04 tampered after upload")

            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn(fx.prebuild["web"]["name"], result.stderr)
            self.assertIn("sha256", result.stderr)

    def test_verify_catches_a_manifest_that_disagrees_with_prebuild_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_BUCKET_DIR": str(bucket),
                },
            )
            manifest_path = bucket / "prebuild" / "deckcraft" / "v0.20.0" / "manifest.json"
            record = json.loads(manifest_path.read_text(encoding="utf-8"))
            record["files"][0]["sha256"] = "0" * 64
            manifest_path.write_text(json.dumps(record), encoding="utf-8")

            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("manifest.json", result.stderr)

    def test_verify_catches_sums_that_disagree_with_the_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_BUCKET_DIR": str(bucket),
                },
            )
            sums_path = bucket / "prebuild" / "deckcraft" / "v0.20.0" / "SHA256SUMS"
            sums_path.write_text("0" * 64 + "  deckcraft-web-0.20.0.zip\n", encoding="utf-8")

            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("SHA256SUMS", result.stderr)

    def test_verify_reports_a_missing_object(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            fx.run(
                ["upload", "--domain", bucket.as_uri()],
                {
                    "QINIU_ACCESS_KEY": "ak",
                    "QINIU_SECRET_KEY": "sk",
                    "QINIU_BUCKET": "bucket",
                    "FAKE_QINIU_BUCKET_DIR": str(bucket),
                },
            )
            (bucket / "prebuild" / "deckcraft" / "v0.20.0" / fx.prebuild["cli"][1]["name"]).unlink()

            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn(fx.prebuild["cli"][1]["name"], result.stderr)

    def test_verify_works_against_a_local_out_dir_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            out = Path(tmp) / "mirror"
            self.assertEqual(fx.run(["local", "--out-dir", str(out)]).returncode, 0)

            result = fx.run(["verify", "--domain", (out).as_uri()])

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)


class RepoHygieneTest(unittest.TestCase):
    """仓库里不能出现七牛域名或密钥（域名/凭据只能从 env/secrets 来）。"""

    TEXT_SUFFIXES = {".py", ".md", ".json", ".yml", ".yaml", ".sh", ".toml", ".rs", ".txt"}

    def repo_text_files(self):
        skip_dirs = {".git", ".cache", "target", "dist", "out", "node_modules", ".scratch", "package"}
        for path in REPO.rglob("*"):
            if not path.is_file() or path.suffix not in self.TEXT_SUFFIXES:
                continue
            if any(part in skip_dirs for part in path.relative_to(REPO).parts):
                continue
            if path.name == "test_prebuild_mirror.py":
                continue  # 这个文件自己写着要查的模式
            yield path

    def test_no_qiniu_domain_or_credential_is_hardcoded(self):
        import re

        domain_re = re.compile(r"https?://[a-z0-9.-]*(qiniu|qbox|clouddn|qnssl)\.", re.I)
        secret_re = re.compile(
            r"(QINIU_ACCESS_KEY|QINIU_SECRET_KEY|access_key|secret_key)\s*[:=]\s*[\"'][A-Za-z0-9_-]{12,}[\"']"
        )
        offenders = []
        for path in self.repo_text_files():
            text = path.read_text(encoding="utf-8", errors="replace")
            for match in domain_re.finditer(text):
                offenders.append("%s: %s" % (path.relative_to(REPO), match.group(0)))
            for match in secret_re.finditer(text):
                offenders.append("%s: %s" % (path.relative_to(REPO), match.group(0)))
        self.assertEqual(offenders, [], "仓库里不能硬编码七牛域名或密钥：%s" % offenders)

    def test_the_workflow_has_a_dry_run_job_and_an_upload_job(self):
        workflow = REPO / ".github" / "workflows" / "deckcraft-prebuild.yml"
        self.assertTrue(workflow.is_file(), "缺 GitHub workflow：%s" % workflow)
        text = workflow.read_text(encoding="utf-8")

        jobs_block = text.split("jobs:", 1)[1]
        job_names = []
        for line in jobs_block.splitlines():
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            indent = len(line) - len(line.lstrip())
            if indent == 2 and line.rstrip().endswith(":"):
                job_names.append(line.strip().split(":", 1)[0])
        self.assertGreaterEqual(len(job_names), 2, "workflow 要有 dry-run 与上传两个任务：%s" % job_names)
        self.assertTrue(any("dry" in name for name in job_names), job_names)
        self.assertTrue(
            any(name in ("mirror", "upload", "publish", "push") for name in job_names), job_names
        )

        # 凭据只从 secrets / env 来，不能写字面值
        self.assertIn("${{ secrets.QINIU_ACCESS_KEY }}", text)
        self.assertIn("${{ secrets.QINIU_SECRET_KEY }}", text)
        self.assertIn("${{ secrets.QINIU_BUCKET }}", text)
        self.assertIn("--dry-run", text, "dry-run 任务要真的跑 --dry-run")
        self.assertIn("scripts/prebuild_mirror.py", text)

    def test_the_upload_job_skips_when_the_secrets_are_missing(self):
        workflow = REPO / ".github" / "workflows" / "deckcraft-prebuild.yml"
        text = workflow.read_text(encoding="utf-8")
        # 缺 secrets 时要有守卫：装 SDK 与上传都被 ready 输出门住，dry-run 任务不受影响。
        self.assertIn(
            "steps.creds.outputs.ready == 'true'",
            text,
            "上传与装 SDK 的步骤要被 secrets 守卫门住，缺凭据时跳过而不是失败",
        )
        self.assertIn("GITHUB_OUTPUT", text, "守卫步骤要把 ready 写成 step output")
        self.assertIn("id: creds", text, "守卫步骤要有 id，上面的门才能引用")
        # 守卫要检查四个必需项（域名缺了 version_base 会直接报错，也算没凭据）。
        for name in ("QINIU_ACCESS_KEY", "QINIU_SECRET_KEY", "QINIU_BUCKET", "QINIU_DOMAIN"):
            self.assertIn(name, text, "守卫要检查 %s" % name)
        # 守卫不能把凭据值打出来。
        self.assertNotIn("echo $QINIU_ACCESS_KEY", text)
        self.assertNotIn("echo \"$QINIU_ACCESS_KEY\"", text)

    def test_the_skill_tool_is_copied_verbatim_and_exposes_dry_run_and_out_dir(self):
        tool = SCRIPTS / "qiniu_prebuild.py"
        self.assertTrue(tool.is_file(), "缺 scripts/qiniu_prebuild.py")
        text = tool.read_text(encoding="utf-8")
        self.assertIn("--dry-run", text)
        self.assertIn("--out-dir", text)
        self.assertIn("QINIU_ACCESS_KEY", text)


if __name__ == "__main__":
    unittest.main()
