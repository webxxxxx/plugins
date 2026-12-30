#!/usr/bin/env python3
"""scripts/prepare_payload.py 的外部行为测试（Python 3.8+，只用标准库）。

每个用例都通过 CLI 子进程调用脚本（公开接口），只断言 package/ 里落下的文件、
退出码与 stderr 文案；归档由本文件现造并通过本地 HTTP 服务提供，不碰网络。
"""

import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile

from test_support import (  # noqa: E402  同目录的共用夹具
    HERE,
    REPO,
    ServedDirectory,
    clean_env,
    sha256_bytes,
    sha256_file,
)

SCRIPT = os.path.join(HERE, "prepare_payload.py")

APPLE = "aarch64-apple-darwin"
WINDOWS = "x86_64-pc-windows-msvc"
LINUX_X64 = "x86_64-unknown-linux-gnu"
LINUX_ARM = "aarch64-unknown-linux-gnu"
SUPPORTED = [APPLE, WINDOWS, LINUX_X64, LINUX_ARM]

DOCS = [
    ("LICENSE", "payload/third-party/zword/LICENSE", b"Apache License 2.0\n"),
    (
        "THIRD-PARTY-NOTICES.txt",
        "payload/third-party/zword/THIRD-PARTY-NOTICES.txt",
        b"third party notices\n",
    ),
    (
        "SKILL.md",
        "payload/third-party/zword/skills/zword/SKILL.md",
        b"# zword skill\n",
    ),
    (
        "cli.md",
        "payload/third-party/zword/skills/zword/references/cli.md",
        b"# cli\n",
    ),
    (
        "containers.md",
        "payload/third-party/zword/skills/zword/references/containers.md",
        b"# containers\n",
    ),
    (
        "results.md",
        "payload/third-party/zword/skills/zword/references/results.md",
        b"# results\n",
    ),
    (
        "tools.md",
        "payload/third-party/zword/skills/zword/references/tools.md",
        b"# tools\n",
    ),
]


def make_tar_gz(path, entries):
    with tarfile.open(path, "w:gz") as archive:
        for name, payload in entries:
            info = tarfile.TarInfo(name=name)
            info.size = len(payload)
            info.mode = 0o755
            archive.addfile(info, io.BytesIO(payload))


def make_zip(path, entries):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, payload in entries:
            archive.writestr(name, payload)


def clean_env(**extra):
    env = {k: v for k, v in os.environ.items() if not k.startswith("ZWORD_")}
    env.update(extra)
    return env


class PreparePayloadCase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="zword-payload-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.dist = os.path.join(self.tmp, "dist")
        self.package = os.path.join(self.tmp, "package")
        self.cache = os.path.join(self.tmp, "cache")
        self.prebuild_path = os.path.join(self.tmp, "prebuild.json")
        self.manifest = {
            "schema": 1,
            "engine": "zword",
            "version": "0.2.6",
            "tag": "v0.2.6",
            "source": "https://github.com/sai2fast/zword",
            "releaseUrl": "https://example.invalid/releases/download/v0.2.6/",
            "mirror": "prebuild/zword/{version}/",
            "docs": [
                {"member": member, "dest": dest} for member, dest, _ in DOCS
            ],
            "platforms": {},
        }
        os.makedirs(self.dist)

    # ---- helpers ----------------------------------------------------

    def archive_name(self, platform, ext):
        return "zword-v0.2.6-%s%s" % (platform, ext)

    def add_platform(self, platform, entries, ext=".tar.gz", **overrides):
        name = self.archive_name(platform, ext)
        path = os.path.join(self.dist, name)
        if ext == ".zip":
            make_zip(path, entries)
        else:
            make_tar_gz(path, entries)
        entry = {
            "archive": name,
            "size": os.path.getsize(path),
            "sha256": sha256_file(path),
            "members": [
                {
                    "member": "zword-mcp.exe" if ext == ".zip" else "zword-mcp",
                    "dest": (
                        "payload/bin/zword-mcp.exe"
                        if ext == ".zip"
                        else "payload/bin/zword-mcp"
                    ),
                }
            ],
        }
        entry.update(overrides)
        self.manifest["platforms"][platform] = entry
        return entry

    def release_entries(self, platform):
        prefix = "zword-v0.2.6-%s/" % platform
        entries = [
            (prefix + "zword-mcp", b"#!/bin/sh\necho fake engine\n"),
            (prefix + "zword", b"cli binary that must not be packaged\n"),
            (prefix + "README.md", b"upstream readme that must not be packaged\n"),
        ]
        for member, _, payload in DOCS:
            if member == "SKILL.md":
                entries.append((prefix + "skills/zword/SKILL.md", payload))
            elif member in ("cli.md", "containers.md", "results.md", "tools.md"):
                entries.append((prefix + "skills/zword/references/" + member, payload))
            else:
                entries.append((prefix + member, payload))
        return entries

    def write_manifest(self):
        with open(self.prebuild_path, "w", encoding="utf-8") as handle:
            json.dump(self.manifest, handle, indent=2, sort_keys=True)

    def run_script(self, *args, **kwargs):
        env = kwargs.pop("env", None)
        default_paths = kwargs.pop("default_paths", True)
        if kwargs:
            raise TypeError("run_script 收到未知参数：%s" % sorted(kwargs))
        if env is None:
            env = clean_env()
        if default_paths:
            args = args + (
                "--prebuild",
                self.prebuild_path,
                "--package",
                self.package,
                "--cache-dir",
                self.cache,
            )
        return subprocess.run(
            [sys.executable, SCRIPT] + list(args),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
        )

    def read_record(self):
        with open(
            os.path.join(self.package, "payload", "prebuild.json"),
            "r",
            encoding="utf-8",
        ) as handle:
            return json.load(handle)

    # ---- cases ------------------------------------------------------

    def test_extracts_engine_and_compliance_docs_for_platform(self):
        entry = self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            result = self.run_script("--platform", APPLE, "--base-url", server.base)

        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))

        engine = os.path.join(self.package, "payload", "bin", "zword-mcp")
        self.assertTrue(os.path.isfile(engine), "引擎未落在 payload/bin/")
        with open(engine, "rb") as handle:
            self.assertEqual(handle.read(), b"#!/bin/sh\necho fake engine\n")
        if os.name != "nt":
            self.assertTrue(os.access(engine, os.X_OK), "引擎缺少可执行位")

        for _, dest, payload in DOCS:
            path = os.path.join(self.package, dest)
            self.assertTrue(os.path.isfile(path), "缺少随包文件 %s" % dest)
            with open(path, "rb") as handle:
                self.assertEqual(handle.read(), payload)

        # 只带引擎与合规文件：CLI/README 等不进包
        packaged = []
        for root, _dirs, files in os.walk(self.package):
            for name in files:
                packaged.append(
                    os.path.relpath(os.path.join(root, name), self.package).replace(
                        os.sep, "/"
                    )
                )
        expected = sorted(
            ["payload/bin/zword-mcp", "payload/prebuild.json"]
            + [dest for _, dest, _ in DOCS]
        )
        self.assertEqual(sorted(packaged), expected)

        record = self.read_record()
        self.assertEqual(record["version"], "0.2.6")
        self.assertEqual(record["platform"], APPLE)
        self.assertEqual(record["archive"]["name"], entry["archive"])
        self.assertEqual(record["archive"]["sha256"], entry["sha256"])
        self.assertEqual(record["archive"]["size"], entry["size"])
        self.assertEqual(record["bin"]["path"], "payload/bin/zword-mcp")
        self.assertEqual(
            record["bin"]["sha256"],
            sha256_bytes(b"#!/bin/sh\necho fake engine\n"),
        )

    def test_member_match_ignores_case_and_nesting(self):
        entries = [
            ("zword-v0.2.6/VENDOR/ZWORD-MCP.EXE", b"mz fake engine"),
        ]
        for member, _, payload in DOCS:
            entries.append(("zword-v0.2.6/UPSTREAM/" + member.upper(), payload))
        self.add_platform(WINDOWS, entries, ext=".zip")
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            result = self.run_script("--platform", WINDOWS, "--base-url", server.base)

        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        engine = os.path.join(self.package, "payload", "bin", "zword-mcp.exe")
        self.assertTrue(os.path.isfile(engine))
        with open(engine, "rb") as handle:
            self.assertEqual(handle.read(), b"mz fake engine")
        self.assertTrue(
            os.path.isfile(
                os.path.join(self.package, "payload", "third-party", "zword", "LICENSE")
            )
        )

    def test_sha256_mismatch_fails_the_build(self):
        self.add_platform(
            APPLE, self.release_entries(APPLE), sha256="0" * 64
        )
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            result = self.run_script("--platform", APPLE, "--base-url", server.base)

        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("sha256", stderr.lower())
        self.assertIn(
            "zword v0.2.6",
            stderr,
            "sha256 失败提示要带上引擎 tag，便于照着找到镜像",
        )
        self.assertFalse(
            os.path.exists(os.path.join(self.package, "payload", "bin", "zword-mcp")),
            "校验失败时不应把引擎写进 package",
        )
        self.assertFalse(
            os.path.exists(os.path.join(self.package, "payload", "prebuild.json")),
            "校验失败时不应写随包记录",
        )

    def test_unknown_platform_lists_supported_triples(self):
        for platform in SUPPORTED:
            self.add_platform(platform, self.release_entries(platform))
        self.write_manifest()

        result = self.run_script("--platform", "x86_64-apple-darwin")

        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("x86_64-apple-darwin", stderr)
        for platform in SUPPORTED:
            self.assertIn(platform, stderr)

    def test_missing_domain_tells_builder_to_mirror_first(self):
        self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        result = self.run_script("--platform", APPLE, env=clean_env())

        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("先镜像", stderr)
        self.assertIn("ZWORD_PREBUILD_DOMAIN", stderr)

    def test_domain_env_points_at_the_mirror_layout(self):
        entry = self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()
        mirror = os.path.join(self.dist, "prebuild", "zword", "0.2.6")
        os.makedirs(mirror)
        shutil.copyfile(
            os.path.join(self.dist, entry["archive"]),
            os.path.join(mirror, entry["archive"]),
        )

        with ServedDirectory(self.dist) as server:
            result = self.run_script(
                "--platform",
                APPLE,
                env=clean_env(ZWORD_PREBUILD_DOMAIN=server.base.rstrip("/")),
            )
            hits = server.hits(entry["archive"])

        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(hits, ["/prebuild/zword/0.2.6/" + entry["archive"]])

    def test_base_url_argument_overrides_domain_env(self):
        entry = self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            result = self.run_script(
                "--platform",
                APPLE,
                "--base-url",
                server.base,
                env=clean_env(ZWORD_PREBUILD_DOMAIN="http://127.0.0.1:1/"),
            )
            hits = server.hits(entry["archive"])

        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(len(hits), 1)

    def test_missing_archive_on_mirror_tells_builder_to_mirror_first(self):
        entry = self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()
        os.remove(os.path.join(self.dist, entry["archive"]))

        with ServedDirectory(self.dist) as server:
            result = self.run_script("--platform", APPLE, "--base-url", server.base)

        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("先镜像", stderr)
        self.assertIn(entry["archive"], stderr)

    def test_unusable_base_url_fails_with_actionable_message(self):
        self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        result = self.run_script(
            "--platform", APPLE, "--base-url", "prebuild/zword/0.2.6"
        )

        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn("先镜像", stderr)

    def test_failed_run_leaves_no_stale_payload_from_previous_build(self):
        self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            first = self.run_script("--platform", APPLE, "--base-url", server.base)
        self.assertEqual(first.returncode, 0, first.stderr.decode("utf-8", "replace"))

        # 换平台但镜像里缺这个平台的归档：失败后不该留下上一个平台的 payload
        windows_entry = dict(self.manifest["platforms"][APPLE])
        windows_entry["archive"] = "zword-v0.2.6-x86_64-pc-windows-msvc.zip"
        self.manifest["platforms"][WINDOWS] = windows_entry
        self.write_manifest()
        result = self.run_script("--platform", WINDOWS, "--base-url", server.base)

        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(
            os.path.exists(
                os.path.join(self.package, "payload", "bin", "zword-mcp")
            ),
            "构建失败后 package 里不该留着上一次构建的引擎",
        )
        self.assertFalse(
            os.path.exists(os.path.join(self.package, "payload", "prebuild.json"))
        )

    def test_cache_hit_skips_download(self):
        entry = self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            first = self.run_script("--platform", APPLE, "--base-url", server.base)
            shutil.rmtree(self.package)
            second = self.run_script("--platform", APPLE, "--base-url", server.base)
            hits = server.hits(entry["archive"])

        self.assertEqual(first.returncode, 0, first.stderr.decode("utf-8", "replace"))
        self.assertEqual(second.returncode, 0, second.stderr.decode("utf-8", "replace"))
        self.assertEqual(len(hits), 1, "缓存命中不该重复下载")
        self.assertTrue(
            os.path.isfile(os.path.join(self.package, "payload", "bin", "zword-mcp"))
        )

    def test_warm_cache_needs_no_download_source(self):
        self.add_platform(APPLE, self.release_entries(APPLE))
        self.write_manifest()

        with ServedDirectory(self.dist) as server:
            first = self.run_script("--platform", APPLE, "--base-url", server.base)
        self.assertEqual(first.returncode, 0, first.stderr.decode("utf-8", "replace"))

        shutil.rmtree(self.package)
        second = self.run_script("--platform", APPLE, env=clean_env())

        self.assertEqual(second.returncode, 0, second.stderr.decode("utf-8", "replace"))
        self.assertTrue(
            os.path.isfile(os.path.join(self.package, "payload", "bin", "zword-mcp"))
        )


class RepositoryPrebuildManifestCase(unittest.TestCase):
    """仓库里真实的 prebuild.json 与 .plugin.json 必须对得上。"""

    def setUp(self):
        with open(os.path.join(REPO, "prebuild.json"), encoding="utf-8") as handle:
            self.manifest = json.load(handle)
        with open(os.path.join(REPO, ".plugin.json"), encoding="utf-8") as handle:
            self.plugin = json.load(handle)

    def test_declared_platforms_are_exactly_the_prebuilt_four(self):
        self.assertEqual(sorted(self.plugin["platforms"]), sorted(SUPPORTED))
        self.assertEqual(sorted(self.manifest["platforms"]), sorted(SUPPORTED))

    def test_every_platform_records_archive_size_digest_and_members(self):
        for platform, entry in self.manifest["platforms"].items():
            self.assertIn("v0.2.6", entry["archive"], platform)
            self.assertTrue(entry["archive"].endswith((".zip", ".tar.gz")), platform)
            self.assertIsInstance(entry["size"], int, platform)
            self.assertGreater(entry["size"], 0, platform)
            self.assertRegex(entry["sha256"], r"^[0-9a-f]{64}$", platform)
            dests = [member["dest"] for member in entry["members"]]
            self.assertEqual(len(dests), len(set(dests)), platform)
            self.assertTrue(
                any(dest.startswith("payload/bin/zword-mcp") for dest in dests),
                platform,
            )

    def test_compliance_docs_are_listed_once(self):
        dests = [doc["dest"] for doc in self.manifest["docs"]]
        self.assertEqual(len(dests), len(set(dests)))
        self.assertIn("payload/third-party/zword/LICENSE", dests)
        self.assertIn("payload/third-party/zword/THIRD-PARTY-NOTICES.txt", dests)
        skill_docs = [dest for dest in dests if "/skills/zword/" in dest]
        self.assertEqual(len(skill_docs), 5, skill_docs)


if __name__ == "__main__":
    unittest.main(verbosity=2)
