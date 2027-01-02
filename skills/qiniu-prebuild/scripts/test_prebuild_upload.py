#!/usr/bin/env python3
"""Offline tests for the local/GitHub CI prebuild uploader."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
ENTRY = HERE / "prebuild_upload.py"


def load_module():
    spec = importlib.util.spec_from_file_location("prebuild_upload", ENTRY)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class GenericFixture:
    def __init__(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name) / "project"
        self.project.mkdir()
        self.cache = self.project / ".cache" / "prebuild"
        self.version = self.cache / "v1.0.0"
        self.version.mkdir(parents=True)
        (self.version / "data.bin").write_bytes(b"fixture-bytes\n")
        (self.project / "prebuild.json").write_text(
            json.dumps(
                {
                    "prefix": "prebuild/fixture",
                    "version": "v1.0.0",
                    "files": ["data.bin"],
                }
            ),
            encoding="utf-8",
        )

    def cleanup(self):
        self.temp.cleanup()


class EntrypointTests(unittest.TestCase):
    def setUp(self):
        self.fixture = GenericFixture()

    def tearDown(self):
        self.fixture.cleanup()

    def run_entry(self, *args):
        env = dict(os.environ)
        for key in list(env):
            if key.startswith("QINIU_"):
                env.pop(key)
        command = [
            sys.executable,
            str(ENTRY),
            *args,
            "--project",
            str(self.fixture.project),
        ]
        return subprocess.run(command, env=env, text=True, capture_output=True)

    def test_local_dry_run_uses_the_version_directory(self):
        result = self.run_entry("--mode", "local", "--dry-run")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("prebuild/fixture/v1.0.0/data.bin", result.stdout)
        self.assertIn("nothing sent", result.stdout)

    def test_githubci_dry_run_needs_no_credentials(self):
        result = self.run_entry("--mode", "githubci", "--dry-run")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("nothing sent", result.stdout)

    def test_githubci_never_falls_back_to_local_secret(self):
        result = self.run_entry("--mode", "githubci")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("GitHub CI 缺少 Qiniu 环境变量", result.stderr)

    def test_upload_command_rejects_dry_run(self):
        result = self.run_entry(
            "--mode", "local", "--dry-run", "--upload-command", "echo must-not-run"
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("不能和 --upload-command 同用", result.stderr)

    def test_manifest_command_temp_file_is_cleaned_up(self):
        (self.fixture.project / "make_manifest.py").write_text(
            "\n".join(
                [
                    "import json, os, pathlib",
                    "manifest = {'prefix': 'prebuild/fixture', 'version': 'v1.0.0', 'files': ['data.bin']}",
                    "pathlib.Path(os.environ['PREBUILD_UPLOAD_MANIFEST']).write_text(",
                    "    json.dumps(manifest), encoding='utf-8')",
                ]
            ),
            encoding="utf-8",
        )
        command = f'"{sys.executable}" make_manifest.py'
        result = self.run_entry(
            "--mode", "local", "--dry-run", "--manifest-command", command
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        leftovers = list(self.fixture.cache.glob("prebuild-upload-*.json"))
        self.assertEqual(leftovers, [])


class CredentialTests(unittest.TestCase):
    def setUp(self):
        self.module = load_module()

    def test_local_env_credentials_win_without_host_lookup(self):
        env = {
            "QINIU_ACCESS_KEY": "local-ak",
            "QINIU_SECRET_KEY": "local-sk",
            "QINIU_BUCKET": "local-bucket",
            "QINIU_DOMAIN": "cdn.example.test",
        }
        with mock.patch.object(
            self.module, "fetch_host_secret", side_effect=AssertionError("host called")
        ):
            self.module.load_credentials(
                env,
                "local",
                secret_url="http://127.0.0.1:8787",
                secret_group="qiniu",
            )
        self.assertEqual(env["QINIU_DOMAIN"], "http://cdn.example.test")

    def test_host_secret_http_uses_the_direct_svcd_shape_without_echoing_secret(self):
        items = {
            "ak": "host-ak",
            "sk": "host-secret-value",
            "bucket": "host-bucket",
            "domain": "cdn.example.test",
        }
        response = {
            "ak": items["ak"],
            "sk": items["sk"],
            "bucket": items["bucket"],
            "domain": items["domain"],
            "items": items,
        }
        fake = mock.Mock()
        fake.read.return_value = json.dumps(response).encode("utf-8")
        output = io.StringIO()
        with mock.patch.object(
            self.module.urllib.request, "urlopen", return_value=fake
        ) as open_url, contextlib.redirect_stdout(output):
            values = self.module.fetch_host_secret(
                "http://127.0.0.1:8787", "qiniu"
            )
        self.assertEqual(values["QINIU_ACCESS_KEY"], "host-ak")
        self.assertEqual(values["QINIU_SECRET_KEY"], "host-secret-value")
        self.assertEqual(values["QINIU_DOMAIN"], "http://cdn.example.test")
        self.assertNotIn("host-secret-value", output.getvalue())
        self.assertEqual(open_url.call_count, 1)

    def test_host_secret_legacy_content_envelope_is_still_supported(self):
        response = {
            "result": {
                "content": [
                    {
                        "text": json.dumps(
                            {
                                "items": {
                                    "ak": "host-ak",
                                    "sk": "host-secret-value",
                                    "bucket": "host-bucket",
                                    "domain": "cdn.example.test",
                                }
                            }
                        )
                    }
                ]
            }
        }
        fake = mock.Mock()
        fake.read.return_value = json.dumps(response).encode("utf-8")
        with mock.patch.object(
            self.module.urllib.request, "urlopen", return_value=fake
        ):
            values = self.module.fetch_host_secret(
                "http://127.0.0.1:8787", "qiniu"
            )
        self.assertEqual(values["QINIU_ACCESS_KEY"], "host-ak")
        self.assertEqual(values["QINIU_DOMAIN"], "http://cdn.example.test")


if __name__ == "__main__":
    unittest.main(verbosity=2)
