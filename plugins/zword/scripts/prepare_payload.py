#!/usr/bin/env python3
"""把上游预编译的 zword-mcp 按目标平台拉进 package/。

流程：读根 `prebuild.json` → 选平台 → 解析下载基址 → 下载（缓存在 .cache/prebuild/）
→ 校验 SHA-256/大小 → 按 basename 取成员 → 放进 `package/payload/bin/` 并把上游
LICENSE、THIRD-PARTY-NOTICES.txt 与 skills/zword 的说明 md 放进
`package/payload/third-party/zword/` → 写随包记录 `package/payload/prebuild.json`。

只用 Python 3.8+ 标准库（build.sh 在构建期调用）。

下载基址优先级：
1. `--base-url <URL>`（例如临时指回上游 GitHub release）
2. 环境变量 `ZWORD_PREBUILD_BASE`（完整基址）
3. 环境变量 `ZWORD_PREBUILD_DOMAIN`（七牛镜像域名）+ prebuild.json 的 `mirror` 路径
仓库里不写死任何镜像域名；都没有时报错并提示先镜像。
"""

import argparse
import hashlib
import json
import os
import platform
import shutil
import sys
import tarfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile

ENV_BASE = "ZWORD_PREBUILD_BASE"
ENV_DOMAIN = "ZWORD_PREBUILD_DOMAIN"
CHUNK = 1 << 20
DOWNLOAD_TIMEOUT = 300


class PrepError(Exception):
    """可预期的构建期失败：消息直接给构建者看。"""


class DownloadError(Exception):
    """下载失败：reason 是可直接给维护者看的原因。"""

    def __init__(self, reason, status=None):
        Exception.__init__(self, reason)
        self.reason = reason
        self.status = status


def eprint(message):
    sys.stderr.write(message.rstrip("\n") + "\n")


def say(message):
    sys.stdout.write("[prepare_payload] " + message + "\n")


def ensure_safe_stdio():
    """控制台代码页编不出的字符降级成 '?'，别让中文提示变成 UnicodeEncodeError traceback。"""
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is None:
            continue
        try:
            reconfigure(errors="replace")
        except (OSError, ValueError):
            pass


def download_to(url, target, timeout=DOWNLOAD_TIMEOUT):
    """把 url 下到 target（先写 .part 再原子替换）；失败抛 DownloadError。"""
    partial = target + ".part"
    try:
        with urllib.request.urlopen(url, timeout=timeout) as response, open(
            partial, "wb"
        ) as out:
            shutil.copyfileobj(response, out, CHUNK)
    except urllib.error.HTTPError as err:
        remove_quietly(partial)
        raise DownloadError("HTTP %s" % err.code, status=err.code)
    except (urllib.error.URLError, OSError, ValueError) as err:
        remove_quietly(partial)
        raise DownloadError(str(getattr(err, "reason", err)))
    os.replace(partial, target)
    return target


def manifest_header(manifest):
    """根 prebuild.json 与镜像 manifest.json 共用的头部字段（对齐只此一份）。"""
    return {
        "schema": 1,
        "engine": manifest.get("engine", "zword"),
        "version": manifest.get("version", ""),
        "tag": manifest.get("tag", ""),
        "source": manifest.get("source", ""),
    }


def repo_root():
    return os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def host_platform():
    machine = platform.machine().lower()
    if sys.platform.startswith("win") and machine in ("amd64", "x86_64"):
        return "x86_64-pc-windows-msvc"
    if sys.platform.startswith("linux"):
        if machine in ("x86_64", "amd64"):
            return "x86_64-unknown-linux-gnu"
        if machine in ("aarch64", "arm64"):
            return "aarch64-unknown-linux-gnu"
    if sys.platform == "darwin" and machine in ("arm64", "aarch64"):
        return "aarch64-apple-darwin"
    return ""


def load_prebuild(path):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            manifest = json.load(handle)
    except OSError as err:
        raise PrepError("读不到预编译清单 %s：%s" % (path, err))
    except ValueError as err:
        raise PrepError("预编译清单 %s 不是合法 JSON：%s" % (path, err))
    platforms = manifest.get("platforms")
    if not isinstance(platforms, dict) or not platforms:
        raise PrepError("预编译清单 %s 缺少 platforms" % path)
    for triple, entry in sorted(platforms.items()):
        for key in ("archive", "size", "sha256"):
            if key not in entry:
                raise PrepError("预编译清单里 %s 缺少 %s" % (triple, key))
        members = entry.get("members")
        if not isinstance(members, list) or not members:
            raise PrepError("预编译清单里 %s 缺少 members" % triple)
    return manifest


def select_platform(manifest, target):
    platforms = manifest["platforms"]
    if target in platforms:
        return target, platforms[target]
    supported = "、".join(sorted(platforms))
    wanted = target or "（未能识别本机平台，请用 --platform 指定）"
    raise PrepError(
        "上游 zword %s 没有平台 %s 的预编译归档；prebuild.json 里只有 %s"
        % (manifest.get("version", "?"), wanted, supported)
    )


def mirror_path(manifest):
    template = manifest.get("mirror") or "prebuild/zword/{version}/"
    return template.format(version=manifest.get("version", "")).strip("/") + "/"


def release_label(manifest):
    version = manifest.get("version", "?")
    return "zword %s" % (manifest.get("tag") or "v" + str(version))


def mirror_hint_lines(manifest, tail=""):
    """失败时的可操作提示：先镜像到哪、本地怎么临时指回上游。"""
    lines = [
        "请先镜像 %s 的归档到 %s%s。"
        % (release_label(manifest), mirror_path(manifest), tail),
    ]
    release_url = manifest.get("releaseUrl") or ""
    if release_url:
        lines.append("本地首次打包可临时指回上游 release：--base-url %s" % release_url)
    return lines


def resolve_base_url(manifest, base_url):
    if base_url:
        return base_url if base_url.endswith("/") else base_url + "/"
    env_base = (os.environ.get(ENV_BASE) or "").strip()
    if env_base:
        return env_base if env_base.endswith("/") else env_base + "/"
    domain = (os.environ.get(ENV_DOMAIN) or "").strip()
    if domain:
        return "%s/%s" % (domain.rstrip("/"), mirror_path(manifest))
    raise PrepError(missing_base_url_message(manifest))


def missing_base_url_message(manifest):
    lines = [
        "没有预编译下载基址：环境变量 %s 未设置（七牛镜像域名，仓库里不写死）。"
        % ENV_DOMAIN
    ]
    lines.extend(mirror_hint_lines(manifest, "，然后设置 %s=<七牛域名> 再构建" % ENV_DOMAIN))
    lines.append("也可用 %s 给完整基址。" % ENV_BASE)
    return "\n".join(lines)


def missing_archive_message(manifest, archive, url, reason):
    lines = ["从 %s 取不到归档 %s（%s）。" % (url, archive, reason)]
    lines.extend(mirror_hint_lines(manifest, "，再重试构建"))
    return "\n".join(lines)


def file_digest(path):
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(CHUNK)
            if not chunk:
                break
            digest.update(chunk)
            size += len(chunk)
    return digest.hexdigest(), size


def check_archive(path, entry, label, manifest):
    """校验大小与 SHA-256；不符就抛 PrepError（并在消息里给出可执行建议）。"""
    name = entry.get("archive", os.path.basename(path))
    actual_sha, actual_size = file_digest(path)
    expected_sha = (entry.get("sha256") or "").lower()
    expected_size = entry.get("size")
    if expected_sha and actual_sha != expected_sha:
        raise PrepError(
            "%s的 sha256 校验失败：%s 期望 %s，实际 %s。\n%s"
            % (
                label,
                name,
                expected_sha,
                actual_sha,
                "\n".join(
                    ["镜像里可能是别的构建产物。"]
                    + mirror_hint_lines(manifest, " 后再重试")
                ),
            )
        )
    if expected_size is not None and actual_size != expected_size:
        raise PrepError(
            "%s的大小校验失败：%s 期望 %s 字节，实际 %s 字节。\n%s"
            % (
                label,
                name,
                expected_size,
                actual_size,
                "\n".join(mirror_hint_lines(manifest, " 后再重试")),
            )
        )
    return actual_sha, actual_size


def download_archive(manifest, entry, resolve_base, cache_dir):
    name = entry["archive"]
    os.makedirs(cache_dir, exist_ok=True)
    cached = os.path.join(cache_dir, name)
    if os.path.isfile(cached):
        try:
            digest = check_archive(cached, entry, "缓存", manifest)
            say("命中缓存 %s（不重下）" % cached)
            return cached, digest
        except PrepError as err:
            eprint("%s；重新下载" % str(err).splitlines()[0])
    url = resolve_base() + urllib.parse.quote(name)
    say("下载 %s" % url)
    try:
        download_to(url, cached)
    except DownloadError as err:
        raise PrepError(missing_archive_message(manifest, name, url, err.reason))
    try:
        digest = check_archive(cached, entry, "下载的归档", manifest)
    except PrepError:
        remove_quietly(cached)
        raise
    return cached, digest


def remove_quietly(path):
    try:
        os.remove(path)
    except OSError:
        pass


def basename_of(member):
    return member.replace("\\", "/").rstrip("/").split("/")[-1].lower()


def select_members(docs, members, names):
    """按 basename（忽略大小写与嵌套目录）把清单条目对到归档成员上。"""
    wanted = list(docs or []) + list(members or [])
    if not wanted:
        raise PrepError("prebuild.json 里没有要取出的成员")
    index = {}
    for name in names:
        index.setdefault(basename_of(name), []).append(name)
    resolved = []
    for item in wanted:
        selector = item.get("member") or ""
        dest = item.get("dest") or ""
        if not selector or not dest:
            raise PrepError("prebuild.json 的成员条目缺少 member/dest：%r" % (item,))
        candidates = index.get(basename_of(selector), [])
        if not candidates:
            raise PrepError(
                "归档里找不到成员 %s（按 basename 匹配，忽略大小写与目录层级）" % selector
            )
        if len(candidates) > 1:
            raise PrepError(
                "归档里 %s 匹配到多个成员（%s），无法按 basename 唯一取出"
                % (selector, "、".join(sorted(candidates)))
            )
        resolved.append((candidates[0], dest.replace("\\", "/")))
    seen = {}
    for member, dest in resolved:
        if dest in seen:
            raise PrepError("prebuild.json 里 dest 重复：%s" % dest)
        seen[dest] = member
    return resolved


def is_inside(root, path):
    root = os.path.abspath(root)
    path = os.path.abspath(path)
    return path == root or path.startswith(root + os.sep)


class ArchiveReader(object):
    """统一 tar(.gz) 与 zip 两种归档的成员列举/读取。"""

    def __init__(self, path):
        self.path = path
        if path.endswith(".zip"):
            self._archive = zipfile.ZipFile(path)
            self._names = lambda: [
                info.filename for info in self._archive.infolist() if not info.is_dir()
            ]
            self._open = self._archive.open
        else:
            self._archive = tarfile.open(path, "r:*")
            self._names = lambda: [
                info.name for info in self._archive.getmembers() if info.isfile()
            ]
            self._open = self._open_tar_member

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self._archive.close()
        return False

    def names(self):
        return self._names()

    def open(self, name):
        return self._open(name)

    def _open_tar_member(self, name):
        handle = self._archive.extractfile(name)
        if handle is None:
            raise PrepError("归档成员 %s 取不出内容" % name)
        return handle


def clean_previous(package_dir):
    """清掉上一次构建留下的 payload 产物，避免跨平台残留。"""
    payload = os.path.join(package_dir, "payload")
    shutil.rmtree(os.path.join(payload, "third-party", "zword"), ignore_errors=True)
    bin_dir = os.path.join(payload, "bin")
    if os.path.isdir(bin_dir):
        for name in os.listdir(bin_dir):
            if name.lower().startswith("zword-mcp"):
                remove_quietly(os.path.join(bin_dir, name))
    remove_quietly(os.path.join(payload, "prebuild.json"))


def write_members(archive, resolved, package_dir):
    written = []
    for member, dest in resolved:
        target = os.path.join(package_dir, dest.replace("/", os.sep))
        if not is_inside(package_dir, target):
            raise PrepError("dest 越出 package 目录：%s" % dest)
        parent = os.path.dirname(target)
        if parent:
            os.makedirs(parent, exist_ok=True)
        with archive.open(member) as source, open(target, "wb") as out:
            shutil.copyfileobj(source, out, CHUNK)
        try:
            os.chmod(target, 0o755 if dest.startswith("payload/bin/") else 0o644)
        except OSError:
            pass
        written.append(dest)
    return written


def write_record(package_dir, manifest, platform, entry, bin_dest, archive_digest, written):
    engine_path = os.path.join(package_dir, bin_dest.replace("/", os.sep))
    engine_sha, engine_size = file_digest(engine_path)
    record = manifest_header(manifest)
    record.update(
        {
            "platform": platform,
            "archive": {
                "name": entry["archive"],
                "size": archive_digest[1],
                "sha256": archive_digest[0],
            },
            "bin": {"path": bin_dest, "size": engine_size, "sha256": engine_sha},
            "files": [dest for dest in written if dest != bin_dest],
        }
    )
    target = os.path.join(package_dir, "payload", "prebuild.json")
    os.makedirs(os.path.dirname(target), exist_ok=True)
    with open(target, "w", encoding="utf-8", newline="\n") as handle:
        json.dump(record, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    return record


def build_parser():
    parser = argparse.ArgumentParser(
        prog="prepare_payload.py",
        description="按平台把上游预编译的 zword-mcp 与随包合规文件放进 package/",
    )
    parser.add_argument("--platform", default="", help="目标平台三元组，默认按本机推断")
    parser.add_argument(
        "--prebuild",
        default=os.path.join(repo_root(), "prebuild.json"),
        help="预编译清单路径（默认仓库根 prebuild.json）",
    )
    parser.add_argument(
        "--package",
        default=os.path.join(repo_root(), "package"),
        help="package 目录（默认仓库根 package/）",
    )
    parser.add_argument(
        "--cache-dir",
        default=os.path.join(repo_root(), ".cache", "prebuild"),
        help="下载缓存目录（默认 .cache/prebuild/）",
    )
    parser.add_argument(
        "--base-url",
        default="",
        help="下载基址覆盖（例如指回上游 GitHub release）；默认取环境变量 %s / %s"
        % (ENV_BASE, ENV_DOMAIN),
    )
    return parser


def run(args):
    manifest = load_prebuild(args.prebuild)
    target = args.platform or host_platform()
    triple, entry = select_platform(manifest, target)

    def resolve_base():
        return resolve_base_url(manifest, args.base_url)

    say("平台 %s（上游 zword %s）" % (triple, manifest.get("version", "?")))

    # 先清掉上一次构建的 payload：本次构建失败时 package/ 不该留着旧平台的引擎
    package_dir = os.path.abspath(args.package)
    os.makedirs(package_dir, exist_ok=True)
    clean_previous(package_dir)

    archive_path, digest = download_archive(
        manifest, entry, resolve_base, args.cache_dir
    )

    with ArchiveReader(archive_path) as archive:
        resolved = select_members(
            manifest.get("docs") or [], entry.get("members") or [], archive.names()
        )
        written = write_members(archive, resolved, package_dir)

    bin_dests = [dest for dest in written if dest.startswith("payload/bin/")]
    if not bin_dests:
        raise PrepError("没有把引擎放进 payload/bin/（检查 prebuild.json 的 members）")
    record = write_record(
        package_dir, manifest, triple, entry, bin_dests[0], digest, written
    )
    for dest in written:
        say("已放入 package/%s" % dest)
    say(
        "已写 package/payload/prebuild.json（%s %s / %s）"
        % (record["engine"], record["version"], record["platform"])
    )


def main(argv=None):
    ensure_safe_stdio()
    args = build_parser().parse_args(argv)
    try:
        run(args)
    except PrepError as err:
        eprint("错误：%s" % err)
        return 1
    except OSError as err:
        eprint("错误：写 payload 失败：%s" % err)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
