#!/usr/bin/env python3
"""Black-box tests for qiniu_prebuild.py (stdlib only; fake Qiniu SDK).

Every case invokes the CLI as a subprocess.  A fake `qiniu` package is placed on
PYTHONPATH so real uploads never touch the network; dry-run/out-dir cases use a
poison package that raises on import to prove the SDK is not needed.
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
# 随脚本一起复制的测试：脚本本身在上一级 scripts/
SCRIPT = HERE.parent / "qiniu_prebuild.py"

FAKE_QINIU = r'''
import json
import os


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


def _record(op, token, key, data, mime):
    bucket = token.split("|")[0]
    log = os.environ.get("FAKE_QINIU_LOG", "")
    if log:
        with open(log, "a", encoding="utf-8") as handle:
            handle.write(
                json.dumps(
                    {
                        "op": op,
                        "bucket": bucket,
                        "key": key,
                        "size": len(data),
                        "mime": mime or "",
                    }
                )
                + "\n"
            )
    if os.environ.get("FAKE_QINIU_FAIL") == key:
        return {"error": "quota exceeded"}, _Info(631, "quota exceeded for bucket")
    return {"key": key, "hash": "fake-etag"}, _Info(200)


def put_file(token, key, path, mime_type=None):
    with open(path, "rb") as handle:
        data = handle.read()
    return _record("put_file", token, key, data, mime_type)


def put_data(token, key, data, mime_type=None):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return _record("put_data", token, key, data, mime_type)
'''

POISON_QINIU = "raise ImportError('qiniu SDK is not installed')\n"
CREDS = {
    "QINIU_ACCESS_KEY": "test-access",
    "QINIU_SECRET_KEY": "test-secret",
    "QINIU_BUCKET": "test-bucket",
}


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class QiniuPrebuildTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="qiniu-prebuild-test-"))
        self.addCleanup(shutil.rmtree, str(self.tmp), True)
        self.assets = self.tmp / "assets"
        self.assets.mkdir()
        self.log = self.tmp / "fake-qiniu.log"

    def write_asset(self, name, data):
        path = self.assets / name
        path.write_bytes(data)
        return path

    def make_sdk(self, poison=False):
        root = self.tmp / ("poison" if poison else "fake-sdk")
        package = root / "qiniu"
        package.mkdir(parents=True, exist_ok=True)
        (package / "__init__.py").write_text(
            POISON_QINIU if poison else FAKE_QINIU, encoding="utf-8"
        )
        return root

    def env(self, sdk_root=None, extra=None):
        env = {
            key: value
            for key, value in os.environ.items()
            if key
            not in (
                "QINIU_ACCESS_KEY",
                "QINIU_SECRET_KEY",
                "QINIU_BUCKET",
                "QINIU_DOMAIN",
                "FAKE_QINIU_LOG",
                "FAKE_QINIU_FAIL",
            )
        }
        python_path = []
        if sdk_root is not None:
            python_path.append(str(sdk_root))
        if env.get("PYTHONPATH"):
            python_path.append(env["PYTHONPATH"])
        env["PYTHONPATH"] = os.pathsep.join(python_path)
        env["PYTHONIOENCODING"] = "utf-8"
        if extra:
            env.update(extra)
        return env

    def run_tool(self, args, sdk_root=None, extra_env=None):
        return subprocess.run(
            [sys.executable, str(SCRIPT)] + list(args),
            env=self.env(sdk_root, extra_env),
            cwd=str(self.tmp),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )

    def write_manifest(self, files, **overrides):
        data = {
            "schema": 1,
            "prefix": "prebuild/demo",
            "version": "1.2.3",
            "files": files,
        }
        data.update(overrides)
        path = self.tmp / "prebuild.json"
        path.write_text(json.dumps(data, indent=2), encoding="utf-8")
        return path

    def standard_manifest(self):
        linux = b"linux archive"
        windows = b"windows archive"
        self.write_asset("a-linux.tar.gz", linux)
        self.write_asset("b-windows.zip", windows)
        return self.write_manifest(
            [
                {
                    "name": "b-windows.zip",
                    "sha256": sha256(windows),
                    "size": len(windows),
                    "platform": "x86_64-pc-windows-msvc",
                },
                "a-linux.tar.gz",
            ],
            tag="v1.2.3",
            source="https://example.test/src",
            releaseUrl="https://example.test/rel/",
            docs=[{"name": "LICENSE"}],
        )

    def test_dry_run_needs_no_sdk_or_credentials_and_prints_plan(self):
        manifest = self.standard_manifest()
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets), "--dry-run"],
            self.make_sdk(poison=True),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        for key in (
            "prebuild/demo/1.2.3/a-linux.tar.gz",
            "prebuild/demo/1.2.3/b-windows.zip",
            "prebuild/demo/1.2.3/SHA256SUMS",
            "prebuild/demo/1.2.3/manifest.json",
        ):
            self.assertIn(key, result.stdout)
        self.assertIn("dry run", result.stdout)
        self.assertIn("nothing sent", result.stdout)
        self.assertFalse((self.assets / "manifest.json").exists())
        self.assertFalse(self.log.exists())

    def test_missing_files_and_bad_hashes_fail_before_upload(self):
        present = b"present"
        self.write_asset("present.zip", present)
        manifest = self.write_manifest(
            [
                {
                    "name": "present.zip",
                    "sha256": "0" * 64,
                    "size": len(present) + 5,
                },
                "missing.tar.gz",
            ]
        )
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets), "--dry-run"],
            self.make_sdk(poison=True),
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("present.zip", result.stderr)
        self.assertIn("sha256 mismatch", result.stderr)
        self.assertIn("size mismatch", result.stderr)
        self.assertIn("missing.tar.gz", result.stderr)
        self.assertFalse(self.log.exists())

    def test_out_dir_writes_layout_checksums_and_metadata(self):
        manifest = self.standard_manifest()
        out = self.tmp / "mirror"
        result = self.run_tool(
            [
                "--manifest",
                str(manifest),
                "--dir",
                str(self.assets),
                "--out-dir",
                str(out),
            ],
            self.make_sdk(poison=True),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        base = out / "prebuild" / "demo" / "1.2.3"
        linux = b"linux archive"
        windows = b"windows archive"
        self.assertEqual((base / "a-linux.tar.gz").read_bytes(), linux)
        self.assertEqual((base / "b-windows.zip").read_bytes(), windows)
        sums = (base / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
        self.assertEqual(
            sums,
            [
                "%s  a-linux.tar.gz" % sha256(linux),
                "%s  b-windows.zip" % sha256(windows),
            ],
        )
        record = json.loads((base / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(record["schema"], 1)
        self.assertEqual(record["prefix"], "prebuild/demo/1.2.3/")
        self.assertEqual(record["version"], "1.2.3")
        self.assertEqual(record["tag"], "v1.2.3")
        self.assertEqual(record["source"], "https://example.test/src")
        self.assertEqual(record["releaseUrl"], "https://example.test/rel/")
        self.assertEqual(record["docs"], [{"name": "LICENSE"}])
        self.assertEqual(
            [entry["name"] for entry in record["files"]],
            ["a-linux.tar.gz", "b-windows.zip"],
        )
        self.assertEqual(record["files"][0]["sha256"], sha256(linux))
        self.assertEqual(record["files"][0]["size"], len(linux))
        self.assertEqual(
            record["files"][1]["platform"], "x86_64-pc-windows-msvc"
        )

    def test_upload_sends_files_then_metadata_with_mime_types(self):
        manifest = self.standard_manifest()
        result = self.run_tool(
            [
                "--manifest",
                str(manifest),
                "--dir",
                str(self.assets),
                "--domain",
                "https://cdn.example.test/",
            ],
            self.make_sdk(),
            dict(CREDS, FAKE_QINIU_LOG=str(self.log)),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        entries = [
            json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines()
        ]
        keys = [entry["key"] for entry in entries]
        self.assertEqual(
            keys,
            [
                "prebuild/demo/1.2.3/a-linux.tar.gz",
                "prebuild/demo/1.2.3/b-windows.zip",
                "prebuild/demo/1.2.3/SHA256SUMS",
                "prebuild/demo/1.2.3/manifest.json",
            ],
        )
        by_key = {entry["key"]: entry for entry in entries}
        self.assertEqual(
            by_key["prebuild/demo/1.2.3/a-linux.tar.gz"]["mime"], "application/gzip"
        )
        self.assertEqual(
            by_key["prebuild/demo/1.2.3/b-windows.zip"]["mime"], "application/zip"
        )
        self.assertEqual(
            by_key["prebuild/demo/1.2.3/SHA256SUMS"]["mime"],
            "text/plain; charset=utf-8",
        )
        self.assertEqual(
            by_key["prebuild/demo/1.2.3/manifest.json"]["mime"],
            "application/json; charset=utf-8",
        )
        self.assertEqual(
            by_key["prebuild/demo/1.2.3/a-linux.tar.gz"]["op"], "put_file"
        )
        self.assertEqual(by_key["prebuild/demo/1.2.3/SHA256SUMS"]["op"], "put_data")
        self.assertTrue(all(entry["bucket"] == "test-bucket" for entry in entries))
        self.assertIn(
            "https://cdn.example.test/prebuild/demo/1.2.3/manifest.json",
            result.stdout,
        )

    def test_upload_failure_reports_key_and_stops_before_later_objects(self):
        manifest = self.standard_manifest()
        fail_key = "prebuild/demo/1.2.3/SHA256SUMS"
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets)],
            self.make_sdk(),
            dict(
                CREDS,
                FAKE_QINIU_LOG=str(self.log),
                FAKE_QINIU_FAIL=fail_key,
            ),
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(fail_key, result.stderr)
        self.assertIn("631", result.stderr)
        entries = [
            json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines()
        ]
        self.assertEqual(
            [entry["key"] for entry in entries],
            [
                "prebuild/demo/1.2.3/a-linux.tar.gz",
                "prebuild/demo/1.2.3/b-windows.zip",
                fail_key,
            ],
        )

    def test_cli_files_and_all_modes(self):
        self.write_asset("a.zip", b"a")
        self.write_asset("b.tar.gz", b"b")
        self.write_asset(".hidden", b"hidden")
        (self.assets / "subdir").mkdir()
        (self.assets / "subdir" / "nested.zip").write_bytes(b"nested")
        (self.assets / "manifest.json").write_text("{}", encoding="utf-8")
        (self.assets / "SHA256SUMS").write_text("", encoding="utf-8")
        sdk = self.make_sdk(poison=True)
        result = self.run_tool(
            [
                "--dir",
                str(self.assets),
                "--prefix",
                "prebuild/demo",
                "--version",
                "2.0.0",
                "--files",
                "a.zip",
                "--dry-run",
            ],
            sdk,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("prebuild/demo/2.0.0/a.zip", result.stdout)
        self.assertNotIn("prebuild/demo/2.0.0/b.tar.gz", result.stdout)
        result = self.run_tool(
            [
                "--dir",
                str(self.assets),
                "--prefix",
                "prebuild/demo",
                "--version",
                "2.0.0",
                "--all",
                "--dry-run",
            ],
            sdk,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("prebuild/demo/2.0.0/a.zip", result.stdout)
        self.assertIn("prebuild/demo/2.0.0/b.tar.gz", result.stdout)
        self.assertNotIn("prebuild/demo/2.0.0/.hidden", result.stdout)
        self.assertNotIn("prebuild/demo/2.0.0/nested.zip", result.stdout)

    def test_invalid_names_and_version_mismatch_are_rejected(self):
        self.write_asset("a.zip", b"a")
        sdk = self.make_sdk(poison=True)
        for bad_name, message in (
            ("../evil.zip", "plain name"),
            ("SHA256SUMS", "reserved"),
        ):
            manifest = self.write_manifest([bad_name])
            result = self.run_tool(
                ["--manifest", str(manifest), "--dir", str(self.assets), "--dry-run"],
                sdk,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(message, result.stderr)
        manifest = self.write_manifest(["a.zip", "a.zip"])
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets), "--dry-run"],
            sdk,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("duplicate file", result.stderr)
        manifest = self.standard_manifest()
        result = self.run_tool(
            [
                "--manifest",
                str(manifest),
                "--dir",
                str(self.assets),
                "--version",
                "9.9.9",
                "--dry-run",
            ],
            sdk,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not match manifest version", result.stderr)
        result = self.run_tool(
            [
                "--dir",
                str(self.assets),
                "--prefix",
                "/absolute/prebuild",
                "--version",
                "1.0.0",
                "--files",
                "a.zip",
                "--dry-run",
            ],
            sdk,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("absolute path", result.stderr)

    def test_missing_credentials_and_sdk_errors(self):
        manifest = self.standard_manifest()
        sdk = self.make_sdk(poison=True)
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets)], sdk
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("QINIU_ACCESS_KEY", result.stderr)
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets)],
            sdk,
            CREDS,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("qiniu", result.stderr.lower())
        self.assertIn("pip install", result.stderr)
        result = self.run_tool(
            ["--manifest", str(manifest), "--dir", str(self.assets), "--dry-run"],
            sdk,
        )
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
