"""Offline unit tests for the PdfCraft prebuild mirror tooling.

Run with:  python -m unittest discover tests/prebuild

Nothing here needs the network, the qiniu SDK or any credential: every case
works against a throw-away repo root with tiny fixture assets and a `file://`
"public base", and a fake `qiniu` package mirrors the bucket into a local
directory so the read-back verification is a real round trip.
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
SCRIPTS = REPO / "scripts"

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

    WEB_NAME = "pdfcraft-web-0.23.2.zip"
    WIN_NAME = "pdfcraft-0.23.2-windows-x64-portable.zip"
    LINUX_NAME = "pdfcraft-cli-0.23.2-linux-x86_64.tar.gz"

    def __init__(self, tmpdir: str, sums_override=None, pin_sums=True):
        self.root = Path(tmpdir) / "repo"
        self.root.mkdir(parents=True)
        self.release = Path(tmpdir) / "release"
        self.release.mkdir(parents=True)
        self.version = "v0.23.2"
        self.prefix = "prebuild/pdfcraft"

        web = self.release / self.WEB_NAME
        web.write_bytes(b"PK\x03\x04 fake web zip")
        cli_windows = self.release / self.WIN_NAME
        cli_windows.write_bytes(b"PK\x03\x04 fake windows portable zip")
        cli_linux = self.release / self.LINUX_NAME
        cli_linux.write_bytes(b"\x1f\x8b fake linux cli tar")
        self.assets = [web, cli_windows, cli_linux]

        sums_lines = []
        for path in sorted(self.assets, key=lambda item: item.name):
            digest = sha256_of(path)
            if sums_override and path.name in sums_override:
                digest = sums_override[path.name]
            sums_lines.append("%s  %s\n" % (digest, path.name))
        sums = self.release / "SHA256SUMS.txt"
        sums.write_bytes("".join(sums_lines).encode("utf-8"))
        self.sums = sums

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
            "sums_sha256": sha256_of(sums) if pin_sums else "0" * 64,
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
                "PDFCRAFT_PREBUILD_BASE",
                "PDFCRAFT_RELEASE_BASE",
                "QINIU_ACCESS_KEY",
                "QINIU_SECRET_KEY",
                "QINIU_BUCKET",
                "QINIU_DOMAIN",
                "FAKE_QINIU_LOG",
                "FAKE_QINIU_BUCKET_DIR",
            )
        }
        env["PYTHONIOENCODING"] = "utf-8"
        # 子进程默认会写 scripts/__pycache__；仓库里不留这种产物
        env["PYTHONDONTWRITEBYTECODE"] = "1"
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
            self.assertEqual(manifest["prefix"], "prebuild/pdfcraft")
            self.assertEqual(manifest["version"], "v0.23.2")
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
            self.assertEqual(manifest["tag"], "v0.23.2")
            self.assertEqual(manifest["releaseUrl"], fx.release.as_uri() + "/")

    def test_manifest_writes_to_a_file_when_asked(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            out = Path(tmp) / "upload-manifest.json"
            result = fx.run(["manifest", "--out", str(out)])
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(out.is_file())
            self.assertEqual(json.loads(out.read_text(encoding="utf-8"))["version"], "v0.23.2")

    def test_a_prebuild_json_without_a_pinned_sums_digest_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            record = json.loads(fx.prebuild_path.read_text(encoding="utf-8"))
            record.pop("sums_sha256")
            fx.prebuild_path.write_text(json.dumps(record), encoding="utf-8")
            result = fx.run(["manifest"])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("sums_sha256", result.stderr)


class PlanAndLocalTest(unittest.TestCase):
    def test_plan_dry_runs_without_credentials_and_lists_every_key(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            result = fx.run(["plan"])
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            for name in fx.asset_names + ["SHA256SUMS", "manifest.json"]:
                self.assertIn("prebuild/pdfcraft/v0.23.2/%s" % name, result.stdout)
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

    def test_plan_prefers_the_public_mirror_and_never_needs_credentials(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            mirror = Path(tmp) / "mirror-base"
            target = mirror / "prebuild" / "pdfcraft" / "v0.23.2"
            target.mkdir(parents=True)
            for name in fx.asset_names + ["SHA256SUMS.txt"]:
                (target / name).write_bytes((fx.release / name).read_bytes())

            result = fx.run(["plan"], {"PDFCRAFT_PREBUILD_BASE": mirror.as_uri()})

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("fetched from qiniu mirror", result.stdout)
            self.assertNotIn("fallback to GitHub release", result.stdout)

    def test_local_out_dir_writes_the_mirror_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            out = Path(tmp) / "mirror"
            result = fx.run(["local", "--out-dir", str(out)])
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            base = out / "prebuild" / "pdfcraft" / "v0.23.2"
            for name in fx.asset_names:
                self.assertTrue((base / name).is_file(), name)
            sums = (base / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
            record = json.loads((base / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(record["prefix"], "prebuild/pdfcraft/v0.23.2/")
            self.assertEqual(record["version"], "v0.23.2")
            self.assertEqual(len(record["files"]), 4)
            self.assertEqual(len(sums), 4)
            for line in sums:
                digest, name = line.split("  ", 1)
                entry = next(item for item in record["files"] if item["name"] == name)
                self.assertEqual(digest, entry["sha256"])
                self.assertEqual((base / name).stat().st_size, entry["size"])


class PinTest(unittest.TestCase):
    def test_pin_writes_the_digests_it_verified_against_the_upstream_sums(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            record = json.loads(fx.prebuild_path.read_text(encoding="utf-8"))
            for entry in [record["web"]] + record["cli"]:
                entry["sha256"] = "0" * 64
                entry.pop("size", None)
            fx.prebuild_path.write_text(json.dumps(record, indent=2), encoding="utf-8")

            result = fx.run(["manifest", "--pin"])

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            pinned = json.loads(fx.prebuild_path.read_text(encoding="utf-8"))
            for entry in [pinned["web"]] + pinned["cli"]:
                actual = fx.release / entry["name"]
                self.assertEqual(entry["sha256"], sha256_of(actual), entry["name"])
                self.assertEqual(entry["size"], actual.stat().st_size, entry["name"])
            self.assertEqual(pinned["sums_sha256"], sha256_of(fx.sums))
            manifest = json.loads(result.stdout)
            by_name = {entry["name"]: entry for entry in manifest["files"]}
            self.assertEqual(by_name[fx.prebuild["web"]["name"]]["sha256"], sha256_of(fx.release / fx.WEB_NAME))

    def test_pin_writes_nothing_when_an_asset_digest_disagrees_with_the_sums(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp, sums_override={Fixture.WEB_NAME: "1" * 64})
            before = fx.prebuild_path.read_text(encoding="utf-8")

            result = fx.run(["manifest", "--pin"])

            self.assertNotEqual(result.returncode, 0, "上游摘要不符时 --pin 必须失败")
            self.assertIn(fx.WEB_NAME, result.stderr)
            self.assertEqual(
                fx.prebuild_path.read_text(encoding="utf-8"),
                before,
                "--pin 核对不过就一个字节都不该写",
            )

    def test_pin_writes_nothing_when_the_sums_file_itself_is_not_the_pinned_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp, pin_sums=False)
            before = fx.prebuild_path.read_text(encoding="utf-8")

            result = fx.run(["manifest", "--pin"])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("SHA256SUMS.txt", result.stderr)
            self.assertEqual(fx.prebuild_path.read_text(encoding="utf-8"), before)

    def test_pin_refuses_an_asset_the_upstream_sums_does_not_list(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            fx.sums.write_bytes(b"")  # 上游 SHA256SUMS 空表：谁都没被列出
            record = json.loads(fx.prebuild_path.read_text(encoding="utf-8"))
            record["sums_sha256"] = sha256_of(fx.sums)
            fx.prebuild_path.write_text(json.dumps(record, indent=2), encoding="utf-8")
            before = fx.prebuild_path.read_text(encoding="utf-8")

            result = fx.run(["manifest", "--pin"])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("SHA256SUMS.txt", result.stderr)
            self.assertEqual(fx.prebuild_path.read_text(encoding="utf-8"), before)


class ImmutableVersionDirTest(unittest.TestCase):
    def _bucket(self, tmp):
        bucket = Path(tmp) / "bucket"
        bucket.mkdir(exist_ok=True)
        return bucket

    def test_upload_refuses_when_the_version_directory_already_exists(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = self._bucket(tmp)
            existing = bucket / "prebuild" / "pdfcraft" / "v0.23.2" / "manifest.json"
            existing.parent.mkdir(parents=True, exist_ok=True)
            existing.write_text('{"version": "v0.23.2"}', encoding="utf-8")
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
            self.assertIn("prebuild/pdfcraft/v0.23.2", result.stderr)
            self.assertIn("不可变", result.stderr)
            self.assertFalse(log.exists(), "拒绝覆盖时一个对象都不该上传")
            self.assertEqual(
                json.loads(existing.read_text(encoding="utf-8")),
                {"version": "v0.23.2"},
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
    CREDS = {"QINIU_ACCESS_KEY": "ak", "QINIU_SECRET_KEY": "sk", "QINIU_BUCKET": "bucket"}

    def _upload(self, fx, bucket, tmp):
        log = Path(tmp) / "fake-qiniu.log"
        extra = dict(self.CREDS)
        extra["FAKE_QINIU_LOG"] = str(log)
        extra["FAKE_QINIU_BUCKET_DIR"] = str(bucket)
        result = fx.run(["upload", "--domain", bucket.as_uri()], extra)
        return result, log

    def test_upload_then_reads_back_every_object(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()

            result, log = self._upload(fx, bucket, tmp)

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            uploaded = [json.loads(line)["key"] for line in log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(
                uploaded,
                [
                    # 资产按文件名（ASCII）排序，然后才是生成的两个元数据对象
                    "prebuild/pdfcraft/v0.23.2/SHA256SUMS.txt",
                    "prebuild/pdfcraft/v0.23.2/pdfcraft-0.23.2-windows-x64-portable.zip",
                    "prebuild/pdfcraft/v0.23.2/pdfcraft-cli-0.23.2-linux-x86_64.tar.gz",
                    "prebuild/pdfcraft/v0.23.2/pdfcraft-web-0.23.2.zip",
                    "prebuild/pdfcraft/v0.23.2/SHA256SUMS",
                    "prebuild/pdfcraft/v0.23.2/manifest.json",
                ],
                "先资产（按名排序）、再 SHA256SUMS、最后 manifest.json",
            )
            self.assertIn("回读校验通过", result.stdout)

            # 第二次同样的上传必须被不可变规则挡住
            again, _ = self._upload(fx, bucket, tmp)
            self.assertNotEqual(again.returncode, 0)
            self.assertIn("不可变", again.stderr)

    def test_verify_reports_a_tampered_asset(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            self._upload(fx, bucket, tmp)
            target = bucket / "prebuild" / "pdfcraft" / "v0.23.2" / fx.prebuild["web"]["name"]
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
            self._upload(fx, bucket, tmp)
            manifest_path = bucket / "prebuild" / "pdfcraft" / "v0.23.2" / "manifest.json"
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
            self._upload(fx, bucket, tmp)
            sums_path = bucket / "prebuild" / "pdfcraft" / "v0.23.2" / "SHA256SUMS"
            sums_path.write_text("0" * 64 + "  pdfcraft-web-0.23.2.zip\n", encoding="utf-8")

            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("SHA256SUMS", result.stderr)

    def test_verify_reports_a_missing_object(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            self._upload(fx, bucket, tmp)
            (bucket / "prebuild" / "pdfcraft" / "v0.23.2" / fx.prebuild["cli"][1]["name"]).unlink()

            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn(fx.prebuild["cli"][1]["name"], result.stderr)

    def test_verify_needs_no_credentials_at_all(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            bucket = Path(tmp) / "bucket"
            bucket.mkdir()
            self._upload(fx, bucket, tmp)

            # verify 走匿名 GET：环境里没有任何 QINIU_*（Fixture.env 已经清掉）
            result = fx.run(["verify", "--domain", bucket.as_uri()])

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("回读校验通过", result.stdout)

    def test_verify_works_against_a_local_out_dir_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            fx = Fixture(tmp)
            out = Path(tmp) / "mirror"
            self.assertEqual(fx.run(["local", "--out-dir", str(out)]).returncode, 0)

            result = fx.run(["verify", "--domain", out.as_uri()])

            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)


class ImmutabilityProbeTest(unittest.TestCase):
    """`object_exists` gates the upload, so it may only answer "absent" on a real 404.

    A network failure must never be read as "the version directory is still free":
    that is exactly how a transient DNS/TLS problem could overwrite a published
    version directory.
    """

    def setUp(self):
        sys.path.insert(0, str(SCRIPTS))
        sys.dont_write_bytecode = True
        import prebuild_mirror  # noqa: E402  (导入要排在 sys.path 之后)

        self.pm = prebuild_mirror

    def tearDown(self):
        sys.path.remove(str(SCRIPTS))

    def test_a_404_means_the_object_is_absent(self):
        def fetch(url):
            raise self.pm.urllib.error.HTTPError(url, 404, "Not Found", {}, None)

        self.assertFalse(self.pm.object_exists("https://base/", "manifest.json", fetch))

    def test_a_present_object_means_absent_is_false(self):
        self.assertTrue(self.pm.object_exists("https://base/", "manifest.json", lambda url: b"{}"))

    def test_a_transport_failure_aborts_instead_of_reading_as_absent(self):
        def fetch(url):
            raise self.pm.urllib.error.URLError("getaddrinfo failed")

        with self.assertRaises(self.pm.MirrorError) as caught:
            self.pm.object_exists("https://base/", "manifest.json", fetch)

        message = str(caught.exception)
        self.assertIn("不可变", message)
        self.assertIn("一个对象都没传", message)

    def test_a_403_aborts_instead_of_reading_as_absent(self):
        def fetch(url):
            raise self.pm.urllib.error.HTTPError(url, 403, "Forbidden", {}, None)

        with self.assertRaises(self.pm.MirrorError) as caught:
            self.pm.object_exists("https://base/", "manifest.json", fetch)

        self.assertIn("403", str(caught.exception))
        self.assertIn("public-read", str(caught.exception))

    def test_a_missing_file_url_path_still_means_absent(self):
        # `file://` 基址在测试里当镜像用：路径不存在时 urllib 包成
        # URLError(FileNotFoundError)，那确实是「对象还不在」。
        missing_dir = Path(tempfile.mkdtemp()) / "no-such-dir"

        self.assertFalse(self.pm.object_exists(missing_dir.as_uri() + "/", "manifest.json"))


if __name__ == "__main__":
    unittest.main()
