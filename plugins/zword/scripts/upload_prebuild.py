#!/usr/bin/env python3
"""把上游预编译归档镜像到七牛 `prebuild/zword/<version>/`。

流程：读根 `prebuild.json` → 打印计划（每个对象与目标路径）→ 在本地 dist 目录
（默认 `.cache/prebuild/`，也就是 `prepare_payload.py` 的下载缓存）里逐个校验归档的
大小与 SHA-256（必须与 `prebuild.json` 记录一致，避免镜像与清单漂移）→ 生成
`SHA256SUMS` 与 `manifest.json` → 上传到 `prebuild/zword/<version>/`。

三种落地方式：
1. `--dry-run`：不装 SDK、不碰网络（除非另加 `--fetch`），只打印将要上传的对象
   与目标路径；本地归档有问题时仍会列完计划再失败退出；
2. `--out-dir <DIR>`：把这套镜像布局写到本地目录（离线自检 / 测试用）；
3. 默认：用七牛 Python SDK 上传，凭据取环境变量 `QINIU_ACCESS_KEY`、
   `QINIU_SECRET_KEY`、`QINIU_BUCKET`（仓库里不写死任何七牛域名）。

缺归档时可加 `--fetch` 让脚本从 `prebuild.json` 的 `releaseUrl`（上游 release，
不是镜像域名）下载到 dist 目录后再校验。

只用 Python 3.8+ 标准库；七牛 SDK 只在真正上传时才 import。
"""

import argparse
import hashlib
import json
import os
import sys
import urllib.parse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from prepare_payload import (  # noqa: E402
    DownloadError,
    PrepError,
    download_to,
    ensure_safe_stdio,
    eprint,
    file_digest,
    load_prebuild,
    manifest_header,
    mirror_path,
    release_label,
    repo_root,
)

ENV_ACCESS = "QINIU_ACCESS_KEY"
ENV_SECRET = "QINIU_SECRET_KEY"
ENV_BUCKET = "QINIU_BUCKET"
ENV_DOMAIN = "ZWORD_PREBUILD_DOMAIN"
SDK_HINT = "python -m pip install qiniu"


class UploadError(Exception):
    """可预期的镜像期失败：消息直接给维护者看。"""


def say(message):
    sys.stdout.write("[upload_prebuild] " + message + "\n")


def default_dist_dir():
    return os.path.join(repo_root(), ".cache", "prebuild")


def release_url_for(manifest, archive):
    release_url = manifest.get("releaseUrl") or ""
    if not release_url:
        return ""
    if not release_url.endswith("/"):
        release_url += "/"
    return release_url + urllib.parse.quote(archive)


def mirror_target(manifest, archive):
    return mirror_path(manifest) + archive


# ---- 失败文案（每条都要让维护者知道下一步做什么） ----------------------


def absent_archive_message(manifest, triple, archive, dist):
    lines = [
        "缺少归档 %s（平台 %s），在 %s 里没找到它。" % (archive, triple, dist),
        "镜像要上传的是上游 %s 的原始归档，目标对象 %s。"
        % (release_label(manifest), mirror_target(manifest, archive)),
    ]
    url = release_url_for(manifest, archive)
    if url:
        lines.append("可从上游 release 取：%s" % url)
    lines.append("把它放进 %s 后重试，或者加 --fetch 让本脚本自己下载到那里。" % dist)
    return "\n".join(lines)


def digest_mismatch_message(manifest, archive, expected_sha, actual_sha, dist):
    lines = [
        "归档 %s 的 sha256 与仓库根 prebuild.json 记录不一致：期望 %s，实际 %s。"
        % (archive, expected_sha, actual_sha),
        "镜像与清单不能漂移：%s 里那份可能不是 %s 的原始归档（目标对象 %s）。"
        % (dist, release_label(manifest), mirror_target(manifest, archive)),
    ]
    url = release_url_for(manifest, archive)
    if url:
        lines.append("请重新从上游 release 取一份：%s" % url)
    lines.append(
        "若上游确实换了产物，请先更新仓库根 prebuild.json 的 sha256/size 再镜像。"
    )
    return "\n".join(lines)


def size_mismatch_message(manifest, archive, expected_size, actual_size, dist):
    lines = [
        "归档 %s 的大小与仓库根 prebuild.json 记录不一致：期望 %s 字节，实际 %s 字节。"
        % (archive, expected_size, actual_size),
        "请确认 %s 里那份是 %s 的原始归档（目标对象 %s），或先更新 prebuild.json 里的 size。"
        % (dist, release_label(manifest), mirror_target(manifest, archive)),
    ]
    url = release_url_for(manifest, archive)
    if url:
        lines.append("上游 release 地址：%s" % url)
    return "\n".join(lines)


def missing_credentials_message(missing):
    lines = [
        "上传到七牛需要凭据，这些环境变量没设置：%s。" % "、".join(missing),
        "请在环境或 CI secrets 里配好 %s、%s、%s（仓库里不写死七牛域名与密钥）。"
        % (ENV_ACCESS, ENV_SECRET, ENV_BUCKET),
        "没有凭据也能先用 --dry-run 看要传什么，或用 --out-dir 写一份本地镜像布局自检。",
    ]
    return "\n".join(lines)


def missing_sdk_message(reason):
    return "\n".join(
        [
            "当前环境里 import qiniu 失败（%s），七牛 Python SDK 没装上。" % reason,
            "安装：%s（CI 里用 actions/setup-python 后跑同一条命令）。" % SDK_HINT,
            "没装 SDK 也能先用 --dry-run 打印上传计划，或用 --out-dir 写本地镜像布局。",
        ]
    )


def fetch_failure_message(manifest, archive, url, dist, reason):
    return "\n".join(
        [
            "从上游 release 取归档 %s 失败（%s）：%s" % (archive, reason, url),
            "请确认 prebuild.json 的 releaseUrl 与 version 是否已发布，"
            "或手工下载后放进 %s 再重试（不加 --fetch）。" % dist,
        ]
    )


def upload_failure_message(bucket, key, status_code, detail):
    where = "HTTP %s" % status_code if status_code is not None else "SDK 异常"
    lines = ["上传 %s 到七牛桶 %s 失败（%s）。" % (key, bucket, where)]
    if detail:
        lines.append("七牛返回：%s" % detail)
    lines.append(
        "请检查 %s / %s 是否有该桶的写权限、%s 是否存在且可写；"
        "也可以先 --dry-run 核对要传的对象。" % (ENV_ACCESS, ENV_SECRET, ENV_BUCKET)
    )
    return "\n".join(lines)


# ---- 本地归档 ----------------------------------------------------------


def fetch_archive(manifest, archive, triple, dist):
    url = release_url_for(manifest, archive)
    if not url:
        raise UploadError(
            "prebuild.json 里没有 releaseUrl，取不到归档 %s（平台 %s）。\n"
            "请手工把它放进 %s 后重试（不加 --fetch）。" % (archive, triple, dist)
        )
    say("下载 %s" % url)
    os.makedirs(dist, exist_ok=True)
    try:
        return download_to(url, os.path.join(dist, archive))
    except DownloadError as err:
        raise UploadError(
            fetch_failure_message(manifest, archive, url, dist, err.reason)
        )


class VerifiedArchive(object):
    """校验通过的本地归档：平台、文件名、路径、实测摘要与大小。"""

    def __init__(self, platform, archive, path, sha256, size):
        self.platform = platform
        self.archive = archive
        self.path = path
        self.sha256 = sha256
        self.size = size


def archive_matches(path, entry):
    if not os.path.isfile(path):
        return False
    actual_sha, actual_size = file_digest(path)
    expected_sha = (entry.get("sha256") or "").lower()
    expected_size = entry.get("size")
    if expected_sha and actual_sha != expected_sha:
        return False
    return expected_size is None or actual_size == expected_size


def verify_archives(manifest, dist, fetch):
    """逐个平台校验本地归档；把发现的问题一次列全（维护者一趟就能补齐）。"""
    problems = []
    verified = []
    for triple, entry in sorted(manifest["platforms"].items()):
        archive = entry["archive"]
        path = os.path.join(dist, archive)
        if fetch and not archive_matches(path, entry):
            if os.path.isfile(path):
                eprint("提示：%s 与 prebuild.json 记录不符，重新下载" % archive)
            path = fetch_archive(manifest, archive, triple, dist)
        if not os.path.isfile(path):
            problems.append(absent_archive_message(manifest, triple, archive, dist))
            continue
        actual_sha, actual_size = file_digest(path)
        expected_sha = (entry.get("sha256") or "").lower()
        if expected_sha and actual_sha != expected_sha:
            problems.append(
                digest_mismatch_message(manifest, archive, expected_sha, actual_sha, dist)
            )
            continue
        expected_size = entry.get("size")
        if expected_size is not None and actual_size != expected_size:
            problems.append(
                size_mismatch_message(manifest, archive, expected_size, actual_size, dist)
            )
            continue
        verified.append(VerifiedArchive(triple, archive, path, actual_sha, actual_size))
    if problems:
        raise UploadError("\n\n".join(problems))
    return verified


# ---- 镜像内容 ----------------------------------------------------------


def sha256_bytes(payload):
    return hashlib.sha256(payload).hexdigest()


def sha256sums_text(verified):
    lines = [
        "%s  %s" % (item.sha256, item.archive)
        for item in sorted(verified, key=lambda item: item.archive)
    ]
    return "".join(line + "\n" for line in lines)


def mirror_manifest(manifest, verified):
    """镜像上的清单：与根 prebuild.json 同一套字段（头部来自 prepare_payload），自足到能复现 payload。"""
    record = manifest_header(manifest)
    record.update(
        {
            "releaseUrl": manifest.get("releaseUrl", ""),
            "mirror": manifest.get("mirror") or "prebuild/zword/{version}/",
            "prefix": mirror_path(manifest),
            "docs": manifest.get("docs") or [],
            "platforms": {
                item.platform: {
                    "archive": item.archive,
                    "size": item.size,
                    "sha256": item.sha256,
                    "members": manifest["platforms"][item.platform].get("members") or [],
                }
                for item in verified
            },
        }
    )
    return record


class MirrorObject(object):
    """一个要上传的对象：摘要与大小由对象自己算，调用方不手填。"""

    def __init__(self, key, sha256, size, path=None, data=None):
        self.key = key
        self.sha256 = sha256
        self.size = size
        self.path = path
        self.data = data

    @classmethod
    def from_file(cls, key, path):
        sha256, size = file_digest(path)
        return cls(key, sha256, size, path=path)

    @classmethod
    def from_bytes(cls, key, data):
        return cls(key, sha256_bytes(data), len(data), data=data)

    def read(self):
        if self.data is not None:
            return self.data
        with open(self.path, "rb") as handle:
            return handle.read()


def build_objects(manifest, verified):
    """真正要上传的对象：归档 → SHA256SUMS → manifest.json（清单最后写）。"""
    prefix = mirror_path(manifest)
    objects = [
        MirrorObject.from_file(prefix + item.archive, item.path) for item in verified
    ]
    objects.append(
        MirrorObject.from_bytes(
            prefix + "SHA256SUMS", sha256sums_text(verified).encode("utf-8")
        )
    )
    manifest_bytes = (
        json.dumps(
            mirror_manifest(manifest, verified),
            indent=2,
            sort_keys=True,
            ensure_ascii=False,
        )
        + "\n"
    ).encode("utf-8")
    objects.append(MirrorObject.from_bytes(prefix + "manifest.json", manifest_bytes))
    return objects


def plan_lines(manifest):
    """干跑计划：只看 prebuild.json 就能列出每个对象与目标路径。"""
    prefix = mirror_path(manifest)
    lines = [
        (
            prefix + entry["archive"],
            "%s 字节，sha256 %s" % (entry["size"], entry["sha256"]),
        )
        for _triple, entry in sorted(manifest["platforms"].items())
    ]
    lines.append((prefix + "SHA256SUMS", "脚本生成，按归档排序的 sha256sum 格式"))
    lines.append((prefix + "manifest.json", "脚本生成，字段对齐根 prebuild.json"))
    return lines


def announce_plan(manifest):
    for key, detail in plan_lines(manifest):
        say("将上传 %s（%s）" % (key, detail))


def announce_objects(objects):
    for item in objects:
        say("上传 %s（%s 字节，sha256 %s）" % (item.key, item.size, item.sha256))


def write_out_dir(out_dir, objects):
    for item in objects:
        target = os.path.join(out_dir, item.key.replace("/", os.sep))
        parent = os.path.dirname(target)
        if parent:
            os.makedirs(parent, exist_ok=True)
        with open(target, "wb") as handle:
            handle.write(item.read())
        say("已写入 %s" % target)


# ---- 七牛上传 ----------------------------------------------------------


def require_credentials():
    access = (os.environ.get(ENV_ACCESS) or "").strip()
    secret = (os.environ.get(ENV_SECRET) or "").strip()
    bucket = (os.environ.get(ENV_BUCKET) or "").strip()
    missing = [
        name
        for name, value in (
            (ENV_ACCESS, access),
            (ENV_SECRET, secret),
            (ENV_BUCKET, bucket),
        )
        if not value
    ]
    if missing:
        raise UploadError(missing_credentials_message(missing))
    return access, secret, bucket


def import_sdk():
    """只有在真正上传时才 import 七牛 SDK（干跑环境不需要它）。"""
    try:
        import qiniu
    except ImportError as err:
        raise UploadError(missing_sdk_message(err))
    return qiniu


def upload_to_qiniu(sdk, credentials, objects):
    access, secret, bucket = credentials
    try:
        auth = sdk.Auth(access, secret)
    except Exception as err:  # SDK 自己的鉴权异常也要变成可操作提示
        raise UploadError(upload_failure_message(bucket, objects[0].key, None, str(err)))
    for item in objects:
        try:
            token = auth.upload_token(bucket, item.key, 3600)
            if item.path is not None:
                ret, info = sdk.put_file(token, item.key, item.path)
            else:
                ret, info = sdk.put_data(token, item.key, item.read())
        except Exception as err:
            raise UploadError(upload_failure_message(bucket, item.key, None, str(err)))
        status_code = getattr(info, "status_code", None)
        returned_key = ret.get("key") if isinstance(ret, dict) else None
        if status_code != 200 or returned_key != item.key:
            detail = getattr(info, "text_body", "") or ""
            if not detail and isinstance(ret, dict):
                detail = str(ret.get("error") or "")
            raise UploadError(
                upload_failure_message(bucket, item.key, status_code, detail.strip())
            )
        say("已上传 %s（%s 字节）" % (item.key, item.size))


# ---- 入口 -------------------------------------------------------------


def build_parser():
    parser = argparse.ArgumentParser(
        prog="upload_prebuild.py",
        description="把上游预编译归档镜像到七牛 prebuild/zword/<version>/",
    )
    parser.add_argument(
        "--prebuild",
        default=os.path.join(repo_root(), "prebuild.json"),
        help="预编译清单路径（默认仓库根 prebuild.json）",
    )
    parser.add_argument(
        "--dist",
        default=default_dist_dir(),
        help="本地归档目录（默认 .cache/prebuild/，也就是 prepare_payload.py 的缓存目录）",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--dry-run",
        action="store_true",
        help="只打印将要上传的对象与目标路径；不需要七牛 SDK 与凭据",
    )
    mode.add_argument(
        "--out-dir",
        default="",
        help="把这套镜像布局写到本地目录而不是上传（离线自检用）",
    )
    parser.add_argument(
        "--fetch",
        action="store_true",
        help="本地缺归档（或摘要不符）时从 prebuild.json 的 releaseUrl（上游 release）下载到 --dist",
    )
    return parser


def run(args):
    manifest = load_prebuild(args.prebuild)
    dist = os.path.abspath(args.dist) if args.dist else default_dist_dir()
    sdk = None
    credentials = None
    if not args.dry_run and not args.out_dir:
        # 凭据/SDK 先查：别下载了 160 MB 才发现传不上去
        credentials = require_credentials()
        sdk = import_sdk()
    say(
        "镜像 %s 到桶内前缀 %s（%s 个平台）"
        % (release_label(manifest), mirror_path(manifest), len(manifest["platforms"]))
    )
    # 计划先打印：本地归档还没备齐时，维护者也该看清要传什么、传到哪
    announce_plan(manifest)
    verified = verify_archives(manifest, dist, args.fetch)
    if args.dry_run:
        say(
            "干跑结束：以上 %s 个对象未上传（去掉 --dry-run 才会真正上传）"
            % (len(plan_lines(manifest)))
        )
        return
    objects = build_objects(manifest, verified)
    if args.out_dir:
        write_out_dir(os.path.abspath(args.out_dir), objects)
        say("已把镜像布局写到 %s" % os.path.abspath(args.out_dir))
        return
    announce_objects(objects)
    upload_to_qiniu(sdk, credentials, objects)
    bucket = credentials[2]
    say(
        "镜像完成：%s 个对象已上传到桶 %s 的 %s"
        % (len(objects), bucket, mirror_path(manifest))
    )
    domain = (os.environ.get(ENV_DOMAIN) or "").strip().rstrip("/")
    if domain:
        say("公网回读地址：%s/%smanifest.json" % (domain, mirror_path(manifest)))
    else:
        eprint(
            "提示：没设置 %s，跳过公网回读地址打印（构建期也要用同一个域名）。"
            % ENV_DOMAIN
        )


def main(argv=None):
    ensure_safe_stdio()
    args = build_parser().parse_args(argv)
    try:
        run(args)
    except (UploadError, PrepError) as err:
        eprint("错误：%s" % err)
        return 1
    except OSError as err:
        eprint("错误：镜像失败：%s" % err)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
