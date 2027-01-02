#!/usr/bin/env python3
"""Generic prebuild mirror uploader for local and GitHub Actions use.

`--mode local` reads the Qiniu secret group from the local svcd operator API
(or uses already-exported QINIU_* variables); `--mode githubci` only uses the
environment supplied by the CI runner.  Credentials never enter the workspace.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path


def say(message: str) -> None:
    print(f"[prebuild-upload] {message}", flush=True)


def fail(message: str) -> "NoReturn":
    print(f"[prebuild-upload] error: {message}", file=sys.stderr, flush=True)
    raise SystemExit(1)


def normalize_domain(value: str) -> str:
    domain = (value or "").strip().rstrip("/")
    if not domain:
        return ""
    if not domain.startswith(("http://", "https://")):
        domain = "http://" + domain
    return domain


def fetch_host_secret(base: str, group: str) -> dict[str, str]:
    base = (base or "http://127.0.0.1:8787").rstrip("/")
    payload = json.dumps({"name": "secret.get", "arguments": {"id": group}}).encode()
    request = urllib.request.Request(
        base + "/api/v1/call",
        data=payload,
        headers={
            "content-type": "application/json",
            "X-Svcd-Csrf": "1",
            "Origin": base,
        },
        method="POST",
    )
    try:
        response = json.loads(urllib.request.urlopen(request, timeout=30).read())
        data = response
        if not isinstance(data, dict) or not isinstance(data.get("items"), dict):
            result = response.get("result") if isinstance(response, dict) else None
            content = result.get("content") if isinstance(result, dict) else None
            first = content[0] if isinstance(content, list) and content else None
            text = first.get("text") if isinstance(first, dict) else None
            if isinstance(text, str):
                data = json.loads(text)
    except Exception as error:
        fail(f"无法从宿主 secret 组 {group!r} 取凭据：{error}")
    items = data.get("items") if isinstance(data, dict) else None
    if not isinstance(items, dict):
        fail(f"宿主 secret 组 {group!r} 响应缺少 items")
    mapping = {
        "QINIU_ACCESS_KEY": "ak",
        "QINIU_SECRET_KEY": "sk",
        "QINIU_BUCKET": "bucket",
        "QINIU_DOMAIN": "domain",
    }
    values = {}
    for env_name, item_name in mapping.items():
        value = items.get(item_name)
        if isinstance(value, str) and value.strip():
            values[env_name] = value.strip()
    missing = [
        name
        for name in ("QINIU_ACCESS_KEY", "QINIU_SECRET_KEY", "QINIU_BUCKET")
        if name not in values
    ]
    if missing:
        fail(f"宿主 secret 组 {group!r} 缺少：" + "、".join(missing))
    values["QINIU_DOMAIN"] = normalize_domain(values.get("QINIU_DOMAIN", ""))
    say(f"已从宿主 secret 组 {group!r} 读取 Qiniu 凭据（未输出明文）")
    return values


def load_credentials(
    env: dict[str, str],
    mode: str,
    *,
    secret_url: str,
    secret_group: str,
) -> None:
    required = ("QINIU_ACCESS_KEY", "QINIU_SECRET_KEY", "QINIU_BUCKET")
    if mode == "local" and all((env.get(name) or "").strip() for name in required) and (
        env.get("QINIU_DOMAIN") or ""
    ).strip():
        env["QINIU_DOMAIN"] = normalize_domain(env["QINIU_DOMAIN"])
        return
    if mode == "local":
        values = fetch_host_secret(secret_url, secret_group)
        env.update(values)
        return
    missing = [name for name in required if not (env.get(name) or "").strip()]
    if missing:
        fail("GitHub CI 缺少 Qiniu 环境变量：" + "、".join(missing))
    if not (env.get("QINIU_DOMAIN") or "").strip():
        fail("GitHub CI 缺少 Qiniu 环境变量：QINIU_DOMAIN")
    env["QINIU_DOMAIN"] = normalize_domain(env["QINIU_DOMAIN"])


def find_qiniu_tool(explicit: str) -> Path:
    candidates = []
    if explicit:
        candidates.append(Path(explicit))
    configured = os.environ.get("PREBUILD_QINIU_TOOL", "")
    if configured:
        candidates.append(Path(configured))
    here = Path(__file__).resolve()
    candidates.extend(
        [
            here.parent / "qiniu_prebuild.py",
        ]
    )
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    fail(
        "找不到 qiniu_prebuild.py；请把工具放到入口同目录、设置 "
        "PREBUILD_QINIU_TOOL，或使用带通用工具的镜像"
    )


def run_command(command: list[str], cwd: Path, env: dict[str, str]) -> None:
    say("run: " + " ".join(shlex.quote(part) for part in command))
    subprocess.run(command, cwd=str(cwd), env=env, check=True)


def run_shell(command: str, cwd: Path, env: dict[str, str]) -> None:
    say("run: " + command)
    if os.name == "nt":
        subprocess.run(command, cwd=str(cwd), env=env, shell=True, check=True)
    else:
        shell = shutil.which("bash") or "/bin/sh"
        subprocess.run([shell, "-lc", command], cwd=str(cwd), env=env, check=True)


def load_manifest(path: Path) -> dict:
    if not path.is_file():
        fail(f"上传清单不存在：{path}")
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        fail(f"上传清单不是合法 JSON：{path}: {error}")
    if not isinstance(value, dict):
        fail("上传清单根必须是对象")
    return value


def local_entries(manifest: dict, cache_root: Path) -> list[dict]:
    version = manifest.get("version")
    files = manifest.get("files")
    if not isinstance(version, str) or not version:
        fail("上传清单缺少 version")
    if not isinstance(files, list) or not files:
        fail("上传清单缺少非空 files")
    directory = cache_root / version
    entries = []
    for item in files:
        if isinstance(item, str):
            name = item
            expected_sha = ""
            expected_size = None
        elif isinstance(item, dict):
            name = item.get("name")
            expected_sha = str(item.get("sha256") or "").lower()
            expected_size = item.get("size")
        else:
            fail("上传清单 files 项必须是文件名或对象")
        if not isinstance(name, str) or not name:
            fail("上传清单 files 项缺少 name")
        path = directory / name
        if not path.is_file():
            fail(f"缺少资产：{path}")
        digest = hashlib.sha256()
        with path.open("rb") as handle:
            for block in iter(lambda: handle.read(1024 * 1024), b""):
                digest.update(block)
        actual_sha = digest.hexdigest()
        actual_size = path.stat().st_size
        if expected_sha and expected_sha != actual_sha:
            fail(f"{name} sha256 不符：清单 {expected_sha}，本地 {actual_sha}")
        if expected_size is not None and int(expected_size) != actual_size:
            fail(f"{name} size 不符：清单 {expected_size}，本地 {actual_size}")
        entries.append(
            {"name": name, "sha256": actual_sha, "size": actual_size}
        )
    return entries


def read_bytes(url: str, timeout: int = 120) -> bytes:
    with urllib.request.urlopen(url, timeout=timeout) as response:
        return response.read()


def remote_digest(url: str) -> tuple[int, str]:
    digest = hashlib.sha256()
    size = 0
    with urllib.request.urlopen(url, timeout=600) as response:
        for block in iter(lambda: response.read(1024 * 1024), b""):
            digest.update(block)
            size += len(block)
    return size, digest.hexdigest()


def verify_remote(manifest_path: Path, cache_root: Path, domain: str) -> None:
    manifest = load_manifest(manifest_path)
    prefix = str(manifest.get("prefix") or "").strip("/")
    version = str(manifest.get("version") or "")
    if not prefix or not version:
        fail("上传清单缺少 prefix/version")
    entries = local_entries(manifest, cache_root)
    base = f"{domain}/{prefix}/{version}/"
    say(f"回读校验：{base}")
    remote_manifest = json.loads(
        read_bytes(base + "manifest.json").decode("utf-8")
    )
    if remote_manifest.get("version") != version:
        fail(f"远端 manifest version 不符：{remote_manifest.get('version')!r}")
    if str(remote_manifest.get("prefix") or "").strip("/") != f"{prefix}/{version}":
        fail(f"远端 manifest prefix 不符：{remote_manifest.get('prefix')!r}")
    remote_entries = {}
    for item in remote_manifest.get("files") or []:
        if not isinstance(item, dict) or not item.get("name"):
            fail("远端 manifest files 项无效")
        remote_entries[item["name"]] = item
    local_by_name = {item["name"]: item for item in entries}
    if set(remote_entries) != set(local_by_name):
        fail(
            "远端 manifest files 集合与本地不一致："
            f"remote={sorted(remote_entries)} local={sorted(local_by_name)}"
        )
    for name in sorted(local_by_name):
        local = local_by_name[name]
        remote = remote_entries[name]
        if remote.get("sha256") != local["sha256"]:
            fail(f"远端 manifest {name} sha256 不符")
        if int(remote.get("size") or -1) != local["size"]:
            fail(f"远端 manifest {name} size 不符")
        size, digest = remote_digest(base + name)
        if size != local["size"] or digest != local["sha256"]:
            fail(f"回读资产 {name} 的 size/sha256 不符")
        say(f"回读通过：{name} ({size} bytes, {digest[:12]}…)")
    sums = {
        line.split("  ", 1)[1]: line.split("  ", 1)[0]
        for line in read_bytes(base + "SHA256SUMS").decode("utf-8").splitlines()
        if "  " in line
    }
    if sums != {item["name"]: item["sha256"] for item in entries}:
        fail("远端 SHA256SUMS 与本地资产摘要不一致")
    say("回读校验通过：manifest / SHA256SUMS / 全部资产 size 与 sha256 一致")


def main() -> int:
    parser = argparse.ArgumentParser(description="通用 prebuild 上传七牛入口")
    parser.add_argument(
        "--mode",
        required=True,
        choices=("local", "githubci"),
        help="local: 从本机 svcd secret 取凭据；githubci: 只读 CI 注入的 QINIU_* 环境变量",
    )
    parser.add_argument("--project", default="/workspace", help="项目根目录，默认 /workspace")
    parser.add_argument("--cache-dir", default=".cache/prebuild", help="本地 prebuild 缓存的父目录")
    parser.add_argument("--manifest", default="", help="generic upload manifest；相对项目根目录")
    parser.add_argument("--manifest-command", default="", help="在项目根运行并写出 PREBUILD_UPLOAD_MANIFEST 的命令")
    parser.add_argument("--prepare-command", default="", help="运行前准备资产的命令")
    parser.add_argument("--upload-command", default="", help="直接运行项目自己的上传命令；不再做 generic 推导")
    parser.add_argument("--qiniu-tool", default="", help="覆盖 qiniu_prebuild.py 路径")
    parser.add_argument("--domain", default="", help="覆盖 QINIU_DOMAIN 的公网基址")
    parser.add_argument("--secret-url", default="http://127.0.0.1:8787", help="local 模式的 svcd operator HTTP 地址")
    parser.add_argument("--secret-group", default="qiniu", help="local 模式的宿主 secret 组")
    parser.add_argument("--dry-run", action="store_true", help="只校验和打印计划，不上传")
    parser.add_argument("--skip-verify", action="store_true", help="上传后跳过逐对象回读（generic 路径）")
    args = parser.parse_args()

    project = Path(args.project).resolve()
    if not project.is_dir():
        fail(f"项目目录不存在：{project}")
    cache_root = (project / args.cache_dir).resolve()
    env = os.environ.copy()
    domain = normalize_domain(args.domain or env.get("QINIU_DOMAIN", ""))
    env["QINIU_DOMAIN"] = domain
    env["PREBUILD_UPLOAD_DRY_RUN"] = "1" if args.dry_run else "0"

    if not args.dry_run:
        if args.domain:
            env["QINIU_DOMAIN"] = normalize_domain(args.domain)
        load_credentials(
            env,
            args.mode,
            secret_url=args.secret_url,
            secret_group=args.secret_group,
        )
        domain = normalize_domain(env.get("QINIU_DOMAIN", ""))
        env["QINIU_DOMAIN"] = domain
        if not domain and not args.skip_verify:
            fail("真实上传并回读需要 QINIU_DOMAIN；仅上传不校验时显式传 --skip-verify")

    if args.prepare_command:
        run_shell(args.prepare_command, project, env)

    upload_command = args.upload_command.strip()
    if upload_command:
        if args.dry_run:
            fail(
                "--dry-run 不能和 --upload-command 同用；请改用项目脚本自己的 "
                "dry-run/plan 入口，或走 generic manifest / prebuild_mirror.py 路径"
            )
        run_shell(upload_command, project, env)
        return 0

    wrapper = project / "scripts" / "prebuild_mirror.py"
    explicit_manifest = args.manifest.strip()
    manifest_command = args.manifest_command.strip()
    wrapper_mode = not explicit_manifest and not manifest_command and wrapper.is_file()

    if wrapper_mode:
        mode = "plan" if args.dry_run else "upload"
        command = [sys.executable, "scripts/prebuild_mirror.py", mode]
        if domain:
            command.extend(["--domain", domain])
        run_command(command, project, env)
        return 0

    cache_root.mkdir(parents=True, exist_ok=True)
    temporary_manifest: Path | None = None
    try:
        manifest_path: Path
        if explicit_manifest:
            manifest_path = (project / explicit_manifest).resolve()
        elif manifest_command:
            fd, temporary = tempfile.mkstemp(
                prefix="prebuild-upload-", suffix=".json", dir=str(cache_root)
            )
            os.close(fd)
            temporary_manifest = Path(temporary)
            manifest_path = temporary_manifest
            env["PREBUILD_UPLOAD_MANIFEST"] = str(manifest_path)
            run_shell(manifest_command, project, env)
            if not manifest_path.is_file() or manifest_path.stat().st_size == 0:
                fail("manifest-command 没有写出 PREBUILD_UPLOAD_MANIFEST")
        else:
            candidate = project / "prebuild.json"
            if not candidate.is_file():
                fail(
                    "找不到上传清单：请传 --manifest / --manifest-command，"
                    "或提供 scripts/prebuild_mirror.py；generic 项目需在 prebuild.json "
                    "提供 prefix/version/files"
                )
            manifest = load_manifest(candidate)
            if not all(key in manifest for key in ("prefix", "version", "files")):
                fail(
                    "项目 prebuild.json 不是 generic upload manifest；"
                    "请用项目的 prebuild_mirror.py 生成清单，或显式传 --manifest"
                )
            manifest_path = candidate

        manifest = load_manifest(manifest_path)
        version = manifest.get("version")
        if not isinstance(version, str) or not version.strip():
            fail("上传清单缺少 version")
        cache_root = cache_root.resolve()
        asset_root = (cache_root / version).resolve()
        if asset_root.parent != cache_root:
            fail(f"上传清单 version 不能包含路径分隔符：{version!r}")

        tool = find_qiniu_tool(args.qiniu_tool)
        command = [
            sys.executable,
            str(tool),
            "--manifest",
            str(manifest_path),
            "--dir",
            str(asset_root),
        ]
        if domain:
            command.extend(["--domain", domain])
        if args.dry_run:
            command.append("--dry-run")
        run_command(command, project, env)
        if not args.dry_run and not args.skip_verify:
            verify_remote(manifest_path, cache_root, domain)
        return 0
    finally:
        if temporary_manifest is not None:
            try:
                temporary_manifest.unlink()
            except OSError:
                pass


if __name__ == "__main__":
    raise SystemExit(main())
