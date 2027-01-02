"""Offline checks for the generic upload tool (`scripts/qiniu_prebuild.py`).

The tool is a verbatim copy of the qiniu-prebuild skill script, so these cases
only prove the copy is intact and that its credential-free modes (`--dry-run`,
`--out-dir`) actually run: no network, no qiniu SDK, no credentials.
"""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TOOL = REPO / "scripts" / "qiniu_prebuild.py"
MIRROR = REPO / "scripts" / "prebuild_mirror.py"

SKILL_COPY_MARKERS = (
    "--dry-run",
    "--out-dir",
    "QINIU_ACCESS_KEY",
    "QINIU_SECRET_KEY",
    "QINIU_BUCKET",
    "QINIU_DOMAIN",
)


class QiniuPrebuildToolTest(unittest.TestCase):
    def _manifest(self, tmp: str):
        assets = Path(tmp) / "assets"
        assets.mkdir()
        names = []
        for name, payload in (
            ("pdfcraft-web-0.23.2.zip", b"PK\x03\x04 fixture web"),
            ("pdfcraft-cli-0.23.2-linux-x86_64.tar.gz", b"\x1f\x8b fixture cli"),
        ):
            (assets / name).write_bytes(payload)
            names.append(name)
        manifest = Path(tmp) / "upload-manifest.json"
        manifest.write_text(
            json.dumps(
                {
                    "schema": 1,
                    "prefix": "prebuild/pdfcraft",
                    "version": "v0.23.2",
                    "files": [{"name": name} for name in names],
                }
            ),
            encoding="utf-8",
        )
        return assets, manifest

    def _run(self, args):
        env = {
            key: value
            for key, value in os.environ.items()
            if not key.startswith("QINIU_")
        }
        env["PYTHONIOENCODING"] = "utf-8"
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        return subprocess.run(
            [sys.executable, str(TOOL)] + list(args),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )

    def test_the_tool_is_the_skill_copy_and_exposes_both_credential_free_modes(self):
        self.assertTrue(TOOL.is_file(), "缺 scripts/qiniu_prebuild.py")
        text = TOOL.read_text(encoding="utf-8")
        for marker in SKILL_COPY_MARKERS:
            self.assertIn(marker, text, "通用工具缺 %s" % marker)

    def test_dry_run_prints_the_plan_without_credentials_or_the_sdk(self):
        with tempfile.TemporaryDirectory() as tmp:
            assets, manifest = self._manifest(tmp)
            result = self._run(["--manifest", str(manifest), "--dir", str(assets), "--dry-run"])

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("prebuild/pdfcraft/v0.23.2/pdfcraft-web-0.23.2.zip", result.stdout)
            self.assertIn("prebuild/pdfcraft/v0.23.2/SHA256SUMS", result.stdout)
            self.assertIn("prebuild/pdfcraft/v0.23.2/manifest.json", result.stdout)
            self.assertIn("dry run", result.stdout)
            self.assertIn("nothing sent", result.stdout)

    def test_out_dir_writes_the_mirror_layout_and_its_two_generated_objects(self):
        with tempfile.TemporaryDirectory() as tmp:
            assets, manifest = self._manifest(tmp)
            out = Path(tmp) / "mirror"
            result = self._run(
                ["--manifest", str(manifest), "--dir", str(assets), "--out-dir", str(out)]
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            base = out / "prebuild" / "pdfcraft" / "v0.23.2"
            record = json.loads((base / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(record["prefix"], "prebuild/pdfcraft/v0.23.2/")
            self.assertEqual(record["version"], "v0.23.2")
            sums = (base / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(record["files"]), 2)
            self.assertEqual(len(sums), 2)
            for line in sums:
                digest, name = line.split("  ", 1)
                self.assertEqual(
                    digest,
                    hashlib.sha256((assets / name).read_bytes()).hexdigest(),
                )

    def test_an_upload_without_credentials_names_the_missing_variables(self):
        with tempfile.TemporaryDirectory() as tmp:
            assets, manifest = self._manifest(tmp)
            result = self._run(["--manifest", str(manifest), "--dir", str(assets)])

            self.assertNotEqual(result.returncode, 0)
            for name in ("QINIU_ACCESS_KEY", "QINIU_SECRET_KEY", "QINIU_BUCKET"):
                self.assertIn(name, result.stderr)


class MirrorTalksToTheGenericToolTest(unittest.TestCase):
    """`prebuild_mirror.py` derives the manifest the generic tool accepts."""

    def test_the_derived_manifest_round_trips_through_the_generic_tool(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "upload-manifest.json"
            env = {
                key: value
                for key, value in os.environ.items()
                if not key.startswith("QINIU_")
            }
            env["PYTHONIOENCODING"] = "utf-8"
            env["PYTHONDONTWRITEBYTECODE"] = "1"
            derived = subprocess.run(
                [sys.executable, str(MIRROR), "manifest", "--out", str(out)],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            self.assertEqual(derived.returncode, 0, derived.stderr)

            record = json.loads(out.read_text(encoding="utf-8"))
            # 只核对通用工具接受的形状（prefix/version/files 与逐项 name/sha256）
            empty_dir = Path(tmp) / "no-assets"
            empty_dir.mkdir()
            plan = subprocess.run(
                [sys.executable, str(TOOL), "--manifest", str(out), "--dir", str(empty_dir), "--dry-run"],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            # dry-run 会如实报缺文件（清单本身被接受，不是 schema 报错）
            self.assertNotIn("is not valid JSON", plan.stderr)
            self.assertNotIn("manifest must be a JSON object", plan.stderr)
            for entry in record["files"]:
                self.assertIn(entry["name"], plan.stderr + plan.stdout)


if __name__ == "__main__":
    unittest.main()
