#!/usr/bin/env python3
"""scripts/upload_prebuild.py 的外部行为测试（Python 3.8+，只用标准库）。

每个用例都通过 CLI 子进程调用脚本（公开接口），只断言退出码、stdout/stderr 文案
与落盘/上传的目标对象；归档由本文件现造，网络用本地 HTTP 服务代替，不碰外网。
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_support import (  # noqa: E402  同目录的共用夹具
    HERE,
    REPO,
    ServedDirectory,
    clean_env,
    read_text,
    sha256_bytes,
    sha256_file,
)

SCRIPT = os.path.join(HERE, "upload_prebuild.py")
WORKFLOW = os.path.join(REPO, ".github", "workflows", "mirror-prebuild.yml")

APPLE = "aarch64-apple-darwin"
WINDOWS = "x86_64-pc-windows-msvc"

PREFIX = "prebuild/zword/0.2.6/"

# 假的 qiniu 模块源码：照真 SDK 的公开契约（`Auth(ak, sk).upload_token(bucket, key, expires)`；
# `put_file`/`put_data` 返回 `(ret, info)`，`info.status_code` 是 HTTP 状态码，成功时
# `ret["key"]` 回显 key）。没有版本锚点，只记录被上传的对象。CI 里 `pip install 'qiniu<8'`。
FAKE_QINIU_SOURCE = '''
import json
import os

LOG = os.environ.get("FAKE_QINIU_LOG", "")


class _Info(object):
    def __init__(self, status_code, text_body=""):
        self.status_code = status_code
        self.text_body = text_body


class Auth(object):
    def __init__(self, access_key, secret_key):
        self.access_key = access_key
        self.secret_key = secret_key

    def upload_token(self, bucket, key, expires=3600):
        return "%s|%s|%s" % (bucket, key, expires)


def _record(entry):
    with open(LOG, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry) + "\\n")


def _fake_upload(op, token, key, size, text):
    bucket = token.split("|")[0]
    _record(
        {
            "op": op,
            "bucket": bucket,
            "key": key,
            "size": size,
            "text": text.decode("utf-8", "replace") if text is not None else "",
        }
    )
    if os.environ.get("FAKE_QINIU_FAIL") == key:
        return ({"error": "quota exceeded"}, _Info(631, "quota exceeded for bucket"))
    if os.environ.get("FAKE_QINIU_CRASH") == key:
        raise RuntimeError("sdk exploded")
    return {"key": key, "hash": "fake-etag"}, _Info(200)


def put_file(token, key, path, *args, **kwargs):
    size = os.path.getsize(path)
    with open(path, "rb") as handle:
        text = handle.read() if size <= 65536 else None
    return _fake_upload("put_file", token, key, size, text)


def put_data(token, key, data, *args, **kwargs):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return _fake_upload("put_data", token, key, len(data), data)
'''


class UploadPrebuildCase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="zword-mirror-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.dist = os.path.join(self.tmp, "dist")
        os.makedirs(self.dist)
        self.prebuild_path = os.path.join(self.tmp, "prebuild.json")
        # 装一个假的 qiniu SDK：只要脚本 import 它就会炸，用来证明干跑不用 SDK
        self.poison = os.path.join(self.tmp, "poison")
        os.makedirs(os.path.join(self.poison, "qiniu"))
        with open(
            os.path.join(self.poison, "qiniu", "__init__.py"), "w", encoding="utf-8"
        ) as handle:
            handle.write("raise ImportError('这个环境里没有七牛 SDK')\n")
        self.manifest = {
            "schema": 1,
            "engine": "zword",
            "version": "0.2.6",
            "tag": "v0.2.6",
            "source": "https://github.com/sai2fast/zword",
            "releaseUrl": "https://example.invalid/releases/download/v0.2.6/",
            "mirror": "prebuild/zword/{version}/",
            "docs": [
                {"member": "LICENSE", "dest": "payload/third-party/zword/LICENSE"}
            ],
            "platforms": {},
        }

    # ---- helpers ----------------------------------------------------

    def archive_name(self, platform):
        ext = ".zip" if platform.endswith("windows-msvc") else ".tar.gz"
        return "zword-v0.2.6-%s%s" % (platform, ext)

    def add_platform(self, platform, payload=b"fake archive bytes\n", **overrides):
        name = self.archive_name(platform)
        path = os.path.join(self.dist, name)
        with open(path, "wb") as handle:
            handle.write(payload)
        entry = {
            "archive": name,
            "size": len(payload),
            "sha256": sha256_bytes(payload),
            "members": [
                {
                    "member": "zword-mcp.exe" if name.endswith(".zip") else "zword-mcp",
                    "dest": "payload/bin/zword-mcp",
                }
            ],
        }
        entry.update(overrides)
        self.manifest["platforms"][platform] = entry
        return entry

    def write_manifest(self):
        with open(self.prebuild_path, "w", encoding="utf-8") as handle:
            json.dump(self.manifest, handle, indent=2, sort_keys=True)

    def run_script(self, *args, **kwargs):
        env = kwargs.pop("env", None)
        if kwargs:
            raise TypeError("run_script 收到未知参数：%s" % sorted(kwargs))
        if env is None:
            env = clean_env()
        full = list(args) + [
            "--prebuild",
            self.prebuild_path,
            "--dist",
            self.dist,
        ]
        return subprocess.run(
            [sys.executable, SCRIPT] + full,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
        )

    def out(self, result):
        return result.stdout.decode("utf-8", "replace")

    def err(self, result):
        return result.stderr.decode("utf-8", "replace")

    def fake_sdk(self):
        """造一个假的 qiniu 模块（放在 PYTHONPATH 上），记录被上传的对象。"""
        root = os.path.join(self.tmp, "fakesdk")
        pkg = os.path.join(root, "qiniu")
        os.makedirs(pkg, exist_ok=True)
        log = os.path.join(self.tmp, "qiniu-calls.jsonl")
        with open(os.path.join(pkg, "__init__.py"), "w", encoding="utf-8") as handle:
            handle.write(FAKE_QINIU_SOURCE)
        return root, log

    def read_calls(self, log):
        with open(log, "r", encoding="utf-8") as handle:
            return [json.loads(line) for line in handle if line.strip()]

    def sdk_env(self, log, **extra):
        env = clean_env(
            PYTHONPATH=self.tmp + os.sep + "fakesdk",
            FAKE_QINIU_LOG=log,
            QINIU_ACCESS_KEY="ak",
            QINIU_SECRET_KEY="sk",
            QINIU_BUCKET="zword-prebuild",
        )
        env.update(extra)
        return env

    # ---- 干跑 -------------------------------------------------------

    def test_dry_run_lists_objects_without_touching_the_sdk(self):
        apple = self.add_platform(APPLE)
        windows = self.add_platform(WINDOWS)
        self.write_manifest()

        result = self.run_script("--dry-run", env=clean_env(PYTHONPATH=self.poison))

        stdout, stderr = self.out(result), self.err(result)
        self.assertEqual(result.returncode, 0, stderr)
        for entry in (apple, windows):
            self.assertIn(PREFIX + entry["archive"], stdout)
            self.assertIn(entry["sha256"], stdout, "干跑要打印归档摘要便于对照")
        self.assertIn(PREFIX + "SHA256SUMS", stdout)
        self.assertIn(PREFIX + "manifest.json", stdout)
        # 清单最后写：前面都成功了镜像才算可用
        self.assertLess(
            stdout.index(PREFIX + "SHA256SUMS"),
            stdout.index(PREFIX + "manifest.json"),
        )
        self.assertEqual(
            sorted(os.listdir(self.dist)),
            sorted([apple["archive"], windows["archive"]]),
            "干跑不该往 dist 或别处落文件",
        )
        self.assertEqual(
            sorted(os.listdir(self.tmp)),
            sorted(["dist", "prebuild.json", "poison"]),
            "干跑不该在 dist 之外造出镜像目录",
        )

    def test_dry_run_still_prints_the_plan_when_archives_are_missing(self):
        apple = self.add_platform(APPLE)
        self.write_manifest()
        os.remove(os.path.join(self.dist, apple["archive"]))

        result = self.run_script("--dry-run")

        stdout = self.out(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            PREFIX + apple["archive"],
            stdout,
            "归档没备齐时也该先看清要传什么、传到哪",
        )
        self.assertIn(PREFIX + "manifest.json", stdout)

    # ---- 坏输入 -----------------------------------------------------

    def test_missing_archive_fails_with_actionable_message(self):
        apple = self.add_platform(APPLE)
        windows = self.add_platform(WINDOWS)
        self.write_manifest()
        os.remove(os.path.join(self.dist, windows["archive"]))

        result = self.run_script("--dry-run")

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn(windows["archive"], stderr)
        self.assertIn(self.dist, stderr, "要指出在哪个目录里找过")
        self.assertIn("--fetch", stderr, "要给出可操作建议")
        self.assertIn(
            self.manifest["releaseUrl"] + windows["archive"],
            stderr,
            "要给出上游 release 的确切下载地址",
        )
        self.assertIn(
            PREFIX + windows["archive"], stderr, "要指出镜像里的目标对象"
        )
        self.assertNotIn(
            apple["archive"], stderr, "已经在本地的那份不该被报成缺失"
        )

    def test_digest_mismatch_fails_with_actionable_message(self):
        apple = self.add_platform(APPLE)
        self.write_manifest()
        # 镜像目录里放了一份"别的构建产物"：内容变了，摘要求和 prebuild.json 不符
        with open(os.path.join(self.dist, apple["archive"]), "wb") as handle:
            handle.write(b"tampered archive bytes\n")
        actual = sha256_bytes(b"tampered archive bytes\n")

        result = self.run_script("--dry-run")

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn("sha256", stderr.lower())
        self.assertIn(apple["archive"], stderr)
        self.assertIn(apple["sha256"], stderr, "要打印 prebuild.json 里的期望摘要")
        self.assertIn(actual, stderr, "要打印实际摘要")
        self.assertIn("prebuild.json", stderr, "要指出清单才是对齐依据")

    def test_size_mismatch_fails(self):
        apple = self.add_platform(APPLE, size=999999)
        self.write_manifest()

        result = self.run_script("--dry-run")

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(apple["archive"], stderr)
        self.assertIn("999999", stderr)
        self.assertIn("prebuild.json", stderr)

    def test_dry_run_and_out_dir_are_mutually_exclusive(self):
        self.add_platform(APPLE)
        self.write_manifest()
        out_dir = os.path.join(self.tmp, "mirror")

        result = self.run_script("--dry-run", "--out-dir", out_dir)

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn("--dry-run", stderr)
        self.assertIn("--out-dir", stderr)
        self.assertFalse(
            os.path.exists(out_dir), "参数打架时不该悄悄落盘一半"
        )

    # ---- 取归档 -----------------------------------------------------

    def test_fetch_downloads_missing_archives_from_release_url(self):
        apple = self.add_platform(APPLE)
        windows = self.add_platform(WINDOWS)
        release_dir = os.path.join(self.tmp, "release")
        os.makedirs(release_dir)
        for entry in (apple, windows):
            shutil.copyfile(
                os.path.join(self.dist, entry["archive"]),
                os.path.join(release_dir, entry["archive"]),
            )
            # dist 清空：本地一份归档都没有，只能从上游 release 取
            os.remove(os.path.join(self.dist, entry["archive"]))

        with ServedDirectory(release_dir) as server:
            self.manifest["releaseUrl"] = server.base
            self.write_manifest()
            result = self.run_script("--fetch", "--dry-run")
            hits = list(server.requests)

        self.assertEqual(result.returncode, 0, self.err(result))
        for entry in (apple, windows):
            self.assertTrue(
                any(path.endswith(entry["archive"]) for path in hits),
                "缺归档时应从 releaseUrl 下载 %s" % entry["archive"],
            )
            self.assertEqual(
                sha256_file(os.path.join(self.dist, entry["archive"])), entry["sha256"]
            )

    def test_fetch_replaces_a_cached_archive_whose_digest_is_wrong(self):
        apple = self.add_platform(APPLE)
        release_dir = os.path.join(self.tmp, "release")
        os.makedirs(release_dir)
        shutil.copyfile(
            os.path.join(self.dist, apple["archive"]),
            os.path.join(release_dir, apple["archive"]),
        )
        # dist 里躺着一份上次半途的坏文件
        with open(os.path.join(self.dist, apple["archive"]), "wb") as handle:
            handle.write(b"stale partial download\n")

        with ServedDirectory(release_dir) as server:
            self.manifest["releaseUrl"] = server.base
            self.write_manifest()
            result = self.run_script("--fetch", "--dry-run")

        self.assertEqual(result.returncode, 0, self.err(result))
        self.assertEqual(
            sha256_file(os.path.join(self.dist, apple["archive"])), apple["sha256"]
        )

    def test_fetch_failure_names_the_archive_and_the_url(self):
        apple = self.add_platform(APPLE)
        self.write_manifest()
        shutil.rmtree(self.dist)
        os.makedirs(self.dist)
        empty_release = os.path.join(self.tmp, "empty-release")
        os.makedirs(empty_release)

        with ServedDirectory(empty_release) as server:
            self.manifest["releaseUrl"] = server.base
            self.write_manifest()
            result = self.run_script("--fetch", "--dry-run")

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn(apple["archive"], stderr)
        self.assertIn("HTTP 404", stderr)
        self.assertIn("--fetch", stderr)

    # ---- 本地镜像布局 -----------------------------------------------

    def test_out_dir_writes_the_mirror_layout(self):
        apple = self.add_platform(APPLE)
        windows = self.add_platform(WINDOWS)
        self.write_manifest()
        out_dir = os.path.join(self.tmp, "mirror")

        result = self.run_script("--out-dir", out_dir)

        self.assertEqual(result.returncode, 0, self.err(result))
        root = os.path.join(out_dir, "prebuild", "zword", "0.2.6")
        self.assertTrue(os.path.isdir(root), "镜像布局必须是 prebuild/zword/<version>/")
        written = sorted(os.listdir(root))
        self.assertEqual(
            written,
            sorted([apple["archive"], windows["archive"], "SHA256SUMS", "manifest.json"]),
        )
        for entry in (apple, windows):
            path = os.path.join(root, entry["archive"])
            self.assertEqual(sha256_file(path), entry["sha256"])
            self.assertEqual(os.path.getsize(path), entry["size"])

        sums = read_text(os.path.join(root, "SHA256SUMS"))
        expected_lines = sorted(
            "%s  %s" % (entry["sha256"], entry["archive"])
            for entry in (apple, windows)
        )
        self.assertEqual(sums.splitlines(), expected_lines)

        mirror = json.loads(read_text(os.path.join(root, "manifest.json")))
        self.assertEqual(mirror["version"], self.manifest["version"])
        self.assertEqual(mirror["tag"], self.manifest["tag"])
        self.assertEqual(mirror["engine"], self.manifest["engine"])
        self.assertEqual(mirror["prefix"], PREFIX)
        self.assertEqual(mirror["mirror"], self.manifest["mirror"])
        self.assertEqual(mirror["docs"], self.manifest["docs"])
        self.assertEqual(sorted(mirror["platforms"]), sorted(self.manifest["platforms"]))
        for platform, entry in self.manifest["platforms"].items():
            recorded = mirror["platforms"][platform]
            self.assertEqual(recorded["archive"], entry["archive"])
            self.assertEqual(recorded["sha256"], entry["sha256"])
            self.assertEqual(recorded["size"], entry["size"])
            self.assertEqual(recorded["members"], entry["members"])

    # ---- 真正上传：七牛 SDK 只是个边界，用替身记录要传的对象 --------

    def test_upload_requires_qiniu_credentials_named_in_the_error(self):
        self.add_platform(APPLE)
        self.write_manifest()

        result = self.run_script()

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        for name in ("QINIU_ACCESS_KEY", "QINIU_SECRET_KEY", "QINIU_BUCKET"):
            self.assertIn(name, stderr)
        self.assertIn("--dry-run", stderr, "要告诉维护者没凭据也能先看计划")

    def test_upload_without_the_sdk_says_how_to_install_it(self):
        self.add_platform(APPLE)
        self.write_manifest()

        result = self.run_script(
            env=clean_env(
                PYTHONPATH=self.poison,
                QINIU_ACCESS_KEY="ak",
                QINIU_SECRET_KEY="sk",
                QINIU_BUCKET="zword-prebuild",
            )
        )

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn("pip install qiniu", stderr)
        self.assertIn("--dry-run", stderr)

    def test_upload_puts_archives_then_sums_then_manifest_into_the_mirror_prefix(self):
        apple = self.add_platform(APPLE)
        windows = self.add_platform(WINDOWS)
        self.write_manifest()
        _sdk_root, log = self.fake_sdk()

        result = self.run_script(env=self.sdk_env(log))

        self.assertEqual(result.returncode, 0, self.err(result))
        calls = self.read_calls(log)
        self.assertEqual(
            [call["key"] for call in calls],
            [
                PREFIX + apple["archive"],
                PREFIX + windows["archive"],
                PREFIX + "SHA256SUMS",
                PREFIX + "manifest.json",
            ],
            "镜像布局是 prebuild/zword/<version>/，且 manifest.json 最后写",
        )
        for call in calls:
            self.assertEqual(call["bucket"], "zword-prebuild")
        by_key = {call["key"]: call for call in calls}
        self.assertEqual(by_key[PREFIX + apple["archive"]]["op"], "put_file")
        self.assertEqual(by_key[PREFIX + apple["archive"]]["size"], apple["size"])
        self.assertEqual(by_key[PREFIX + "SHA256SUMS"]["op"], "put_data")
        self.assertIn(
            "%s  %s" % (apple["sha256"], apple["archive"]),
            by_key[PREFIX + "SHA256SUMS"]["text"],
        )
        mirror = json.loads(by_key[PREFIX + "manifest.json"]["text"])
        self.assertEqual(mirror["prefix"], PREFIX)
        self.assertEqual(mirror["platforms"][APPLE]["sha256"], apple["sha256"])
        self.assertEqual(mirror["platforms"][APPLE]["members"], apple["members"])

    def test_upload_failure_names_the_object_and_how_to_fix_it(self):
        self.add_platform(APPLE)
        self.write_manifest()
        _sdk_root, log = self.fake_sdk()

        result = self.run_script(
            env=self.sdk_env(log, FAKE_QINIU_FAIL=PREFIX + "manifest.json")
        )

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn(PREFIX + "manifest.json", stderr)
        self.assertIn("631", stderr, "要带上七牛返回的状态码")
        self.assertIn("QINIU_BUCKET", stderr, "要指出该检查哪些凭据/桶")

    def test_sdk_exception_becomes_an_actionable_error_not_a_traceback(self):
        self.add_platform(APPLE)
        self.write_manifest()
        _sdk_root, log = self.fake_sdk()

        result = self.run_script(
            env=self.sdk_env(log, FAKE_QINIU_CRASH=PREFIX + "manifest.json")
        )

        stderr = self.err(result)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        self.assertIn(PREFIX + "manifest.json", stderr)
        self.assertIn("sdk exploded", stderr)
        self.assertIn("QINIU_BUCKET", stderr)

    def test_upload_warns_when_the_domain_is_not_set(self):
        self.add_platform(APPLE)
        self.write_manifest()
        _sdk_root, log = self.fake_sdk()

        result = self.run_script(env=self.sdk_env(log))

        self.assertEqual(result.returncode, 0, self.err(result))
        self.assertIn("ZWORD_PREBUILD_DOMAIN", self.err(result))


class RepositoryMirrorCase(unittest.TestCase):
    """仓库里的镜像 workflow 与真实 prebuild.json 必须对得上。"""

    SCAN_SKIP_DIRS = (".git", ".cache", "target", "node_modules", ".vite", "out", "dist")
    # 拼出来而不是写成字面量，否则本文件自己会被自己的扫描命中
    QINIU_DOMAINS = tuple(
        "%s.%s" % (host, suffix)
        for host, suffix in (
            ("clouddn", "com"),
            ("qiniucdn", "com"),
            ("qiniup", "com"),
            ("qiniudn", "com"),
            ("qbox", "me"),
            ("qnssl", "com"),
        )
    )

    def setUp(self):
        self.manifest = json.loads(read_text(os.path.join(REPO, "prebuild.json")))
        self.prefix = "prebuild/zword/%s/" % self.manifest["version"]

    def test_ci_runs_the_mirror_script_with_existing_qiniu_secrets(self):
        self.assertTrue(os.path.isfile(WORKFLOW), "缺少镜像 workflow")
        text = read_text(WORKFLOW)
        self.assertIn("run: python scripts/upload_prebuild.py", text)
        for secret in (
            "secrets.QINIU_ACCESS_KEY",
            "secrets.QINIU_SECRET_KEY",
            "secrets.QINIU_BUCKET",
            "secrets.QINIU_DOMAIN",
        ):
            self.assertIn(secret, text, "镜像 workflow 要复用现有 %s" % secret)

    def test_no_qiniu_domain_is_hardcoded_anywhere_in_the_repo(self):
        scanned = 0
        for root, dirs, files in os.walk(REPO):
            dirs[:] = [name for name in dirs if name not in self.SCAN_SKIP_DIRS]
            for name in files:
                if not name.endswith((".py", ".md", ".yml", ".yaml", ".sh", ".json")):
                    continue
                path = os.path.join(root, name)
                text = read_text(path).lower()
                scanned += 1
                for domain in self.QINIU_DOMAINS:
                    self.assertNotIn(
                        domain,
                        text,
                        "七牛域名不该写死在 %s 里"
                        % os.path.relpath(path, REPO).replace(os.sep, "/"),
                    )
        self.assertGreater(scanned, 5, "仓库扫描要真的扫到文件")

    def test_dry_run_against_the_repo_manifest_names_every_archive(self):
        tmp = tempfile.mkdtemp(prefix="zword-mirror-repo-")
        self.addCleanup(shutil.rmtree, tmp, True)
        empty_dist = os.path.join(tmp, "dist")
        os.makedirs(empty_dist)

        result = subprocess.run(
            [sys.executable, SCRIPT, "--dry-run", "--dist", empty_dist],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=clean_env(),
        )

        stdout = result.stdout.decode("utf-8", "replace")
        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Traceback", stderr)
        # 计划先打印：即使归档没备齐也要看到每个对象与目标路径
        for platform, entry in sorted(self.manifest["platforms"].items()):
            self.assertIn(
                self.prefix + entry["archive"],
                stdout,
                "干跑要列出 %s 的目标对象" % platform,
            )
            self.assertIn(
                entry["archive"], stderr, "缺归档时要点名 %s 的归档" % platform
            )
        self.assertIn(self.prefix + "SHA256SUMS", stdout)
        self.assertIn(self.prefix + "manifest.json", stdout)
        self.assertIn(self.prefix, stderr, "错误信息要指出镜像目标前缀")

    def test_repo_manifest_mirror_template_renders_the_expected_prefix(self):
        self.assertEqual(
            self.manifest["mirror"].format(version=self.manifest["version"]),
            self.prefix,
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)