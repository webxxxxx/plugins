#!/usr/bin/env python3
"""Mirror the DeckCraft prebuild assets to the Qiniu `prebuild/deckcraft/<version>/` prefix.

`prebuild.json` is the single source of truth: this tool derives the upload
manifest from it (the skill-shaped manifest `scripts/qiniu_prebuild.py` takes),
makes sure the pinned files are in `.cache/prebuild/<version>/` and verified,
then either dry-runs, lays the mirror out locally, or uploads.

Modes:

    manifest  print the derived upload manifest (optionally to --out PATH)
    plan      fetch + verify the assets and dry-run the upload (no credentials)
    local     fetch + verify and write the mirror layout to --out-dir DIR
    upload    refuse if the version directory exists, upload, then read every
              object back and check size + sha256 against the manifest and
              SHA256SUMS
    verify    read-back check only (against an existing mirror)

The version directory is immutable: if `<prefix>/<version>/manifest.json`
already exists at the public base the upload is refused with a non-zero exit
and nothing is written — publish a new version instead.

Credentials and the domain never live in the repo: `QINIU_ACCESS_KEY`,
`QINIU_SECRET_KEY`, `QINIU_BUCKET` (and optionally `QINIU_DOMAIN` / `--domain`)
come from the environment or CI secrets.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import prepare_payload as pp  # noqa: E402
import qiniu_prebuild as qp  # noqa: E402

ENV_DOMAIN = "QINIU_DOMAIN"
UPSTREAM_SOURCE = "https://github.com/storytold/deckcraft"
UPLOAD_MANIFEST = Path(".cache") / "prebuild-mirror" / "upload-manifest.json"


class MirrorError(RuntimeError):
    """An expected, actionable failure."""


def say(message: str) -> None:
    sys.stdout.write("[prebuild-mirror] %s\n" % message)


def eprint(message: str) -> None:
    sys.stderr.write("[prebuild-mirror] %s\n" % message)


# --------------------------------------------------------------------------- manifest


def _file_entry(name: str, sha256: Any, size: Any, **extra: Any) -> Dict[str, Any]:
    """One upload-manifest file entry; `size` stays out when prebuild.json does not pin it."""
    entry: Dict[str, Any] = {"name": name, "sha256": sha256}
    if size is not None:
        entry["size"] = size
    entry.update(extra)
    return entry


def mirror_manifest(prebuild: Dict[str, Any]) -> Dict[str, Any]:
    """The upload manifest derived from `prebuild.json` (skill schema: prefix/version/files)."""
    version = prebuild.get("version")
    if not version:
        raise MirrorError("prebuild.json 里没有 version，推不出镜像版本目录")

    files: List[Dict[str, Any]] = []
    web = prebuild.get("web") or {}
    if not web.get("name"):
        raise MirrorError("prebuild.json 里没有 web 资产")
    files.append(_file_entry(web["name"], web.get("sha256"), web.get("size"), role="web"))
    for entry in prebuild.get("cli") or []:
        files.append(
            _file_entry(
                entry["name"],
                entry.get("sha256"),
                entry.get("size"),
                role="cli",
                platforms=list(entry.get("platforms") or []),
            )
        )
    sums_name = prebuild.get("sums_asset") or "SHA256SUMS.txt"
    if not prebuild.get("sums_sha256"):
        raise MirrorError("prebuild.json 里没有 sums_sha256，SHA256SUMS 没有摘要可钉")
    files.append({"name": sums_name, "sha256": prebuild["sums_sha256"], "role": "sums"})

    manifest: Dict[str, Any] = {
        "schema": 1,
        "prefix": pp.MIRROR_PREFIX,
        "version": version,
        "tag": version,
        "source": UPSTREAM_SOURCE,
        "files": files,
    }
    release_base = (prebuild.get("release_base") or "").strip().rstrip("/")
    if release_base:
        manifest["releaseUrl"] = release_base + "/"
    return manifest


def pinned_by_name(prebuild: Dict[str, Any]) -> Dict[str, Dict[str, Any]]:
    """What prebuild.json pins, keyed by asset name (for local verification)."""
    pinned: Dict[str, Dict[str, Any]] = {}
    web = prebuild.get("web") or {}
    if web.get("name"):
        pinned[web["name"]] = {"name": web["name"], "sha256": web.get("sha256"), "size": web.get("size")}
    for entry in prebuild.get("cli") or []:
        pinned[entry["name"]] = {
            "name": entry["name"],
            "sha256": entry.get("sha256"),
            "size": entry.get("size"),
        }
    sums_name = prebuild.get("sums_asset") or "SHA256SUMS.txt"
    pinned[sums_name] = {"name": sums_name, "sha256": prebuild.get("sums_sha256")}
    return pinned


def ensure_assets(
    root: Path,
    prebuild: Dict[str, Any],
    pinned: Dict[str, Dict[str, Any]],
    env: Optional[Dict[str, str]] = None,
) -> Path:
    """Fetch (mirror → release) and verify every pinned asset; return the cache dir."""
    env = os.environ if env is None else env
    cache = pp.cache_dir_for(root, prebuild)
    for name, entry in pinned.items():
        path = pp.obtain_asset(name, root, prebuild, env, say)
        expected_sha = entry.get("sha256")
        if not expected_sha:
            raise MirrorError("prebuild.json 没有给 %s 钉 sha256" % name)
        actual_sha = pp.sha256_of(path)
        if actual_sha != expected_sha:
            raise MirrorError(
                "sha256 mismatch for %s: prebuild.json 钉的是 %s，实际文件是 %s（%s）"
                % (name, expected_sha, actual_sha, path)
            )
        expected_size = entry.get("size")
        if expected_size is not None:
            actual_size = path.stat().st_size
            if actual_size != expected_size:
                raise MirrorError(
                    "size mismatch for %s: prebuild.json 钉的是 %s，实际文件是 %s 字节（%s）"
                    % (name, expected_size, actual_size, path)
                )
        say("verified %s (%d bytes)" % (name, path.stat().st_size))
    return cache


def write_upload_manifest(root: Path, manifest: Dict[str, Any]) -> Path:
    target = root / UPLOAD_MANIFEST
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return target


# --------------------------------------------------------------------------- remote


def version_base(domain: str, prefix: str, version: str) -> str:
    """The public base of one version directory, trailing slash included."""
    cleaned = (domain or "").strip().rstrip("/")
    if not cleaned:
        raise MirrorError(
            "upload/verify 需要公网基址来查「版本目录是否已存在」并回读校验："
            "设 %s（或传 --domain），例如 QINIU_DOMAIN=https://<你的 CDN 域名>。"
            "版本目录不可变，没有基址就没法确认它还没被占。" % ENV_DOMAIN
        )
    return "%s/%s/%s/" % (cleaned, prefix, version)


def fetch_bytes(url: str) -> bytes:
    with urllib.request.urlopen(url, timeout=120) as response:
        return response.read()


def object_exists(base: str, name: str, fetch: Callable[[str], bytes] = fetch_bytes) -> bool:
    try:
        fetch(base + name)
        return True
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return False
        raise
    except urllib.error.URLError:
        return False
    except FileNotFoundError:
        return False


def parse_sums(text: str) -> Dict[str, str]:
    sums: Dict[str, str] = {}
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        sums[parts[-1].lstrip("*")] = parts[0].lower()
    return sums


def verify_remote(
    base: str,
    expected: Dict[str, Any],
    fetch: Callable[[str], bytes] = fetch_bytes,
) -> Tuple[int, List[str]]:
    """Read every object back and check it against the expected manifest.

    Returns (objects checked, problems). Empty problems means the mirror is
    exactly what prebuild.json says it should be.
    """
    problems: List[str] = []
    checked = 0

    try:
        manifest_bytes = fetch(base + "manifest.json")
    except Exception as error:  # noqa: BLE001 - any read error is a problem to report
        return 0, ["回读不到 %smanifest.json：%s" % (base, error)]
    checked += 1
    try:
        remote = json.loads(manifest_bytes.decode("utf-8"))
    except ValueError as error:
        return checked, ["回读到的 manifest.json 不是合法 JSON：%s" % error]

    if remote.get("version") != expected["version"]:
        problems.append(
            "manifest.json 的 version 是 %r，expect prebuild.json 里的 %r"
            % (remote.get("version"), expected["version"])
        )
    wanted_prefix = "%s/%s/" % (expected["prefix"], expected["version"])
    if remote.get("prefix") != wanted_prefix:
        problems.append("manifest.json 的 prefix 是 %r，应是 %r" % (remote.get("prefix"), wanted_prefix))

    remote_files = {entry.get("name"): entry for entry in remote.get("files") or [] if isinstance(entry, dict)}
    expected_files = {entry["name"]: entry for entry in expected["files"]}
    for missing in sorted(set(expected_files) - set(remote_files)):
        problems.append("manifest.json 少了文件 %s" % missing)
    for extra in sorted(set(remote_files) - set(expected_files)):
        problems.append("manifest.json 多了文件 %s" % extra)

    for name, wanted in sorted(expected_files.items()):
        got = remote_files.get(name)
        if got is None:
            continue
        if got.get("sha256") != wanted.get("sha256"):
            problems.append(
                "manifest.json 里 %s 的 sha256 是 %r，prebuild.json 钉的是 %r"
                % (name, got.get("sha256"), wanted.get("sha256"))
            )
        if wanted.get("size") is not None and got.get("size") != wanted.get("size"):
            problems.append(
                "manifest.json 里 %s 的 size 是 %r，prebuild.json 钉的是 %r"
                % (name, got.get("size"), wanted.get("size"))
            )

    try:
        sums_bytes = fetch(base + "SHA256SUMS")
        checked += 1
        sums = parse_sums(sums_bytes.decode("utf-8"))
    except Exception as error:  # noqa: BLE001
        sums = {}
        problems.append("回读不到 %sSHA256SUMS：%s" % (base, error))
    else:
        for name in sorted(set(expected_files) - set(sums)):
            problems.append("SHA256SUMS 少了 %s" % name)
        for name in sorted(set(sums) - set(expected_files)):
            problems.append("SHA256SUMS 多了 %s" % name)
        for name, digest in sorted(sums.items()):
            wanted = expected_files.get(name)
            if wanted is not None and wanted.get("sha256") and digest != wanted["sha256"]:
                problems.append(
                    "SHA256SUMS 里 %s 的摘要 %s 与 manifest.json/prebuild.json 的 %s 不一致"
                    % (name, digest, wanted["sha256"])
                )

    for name, wanted in sorted(expected_files.items()):
        try:
            data = fetch(base + name)
        except Exception as error:  # noqa: BLE001
            problems.append("回读不到 %s%s：%s" % (base, name, error))
            continue
        checked += 1
        actual_sha = hashlib.sha256(data).hexdigest()
        if wanted.get("sha256") and actual_sha != wanted["sha256"]:
            problems.append(
                "%s 的回读 sha256 不符：expect %s，got %s" % (name, wanted["sha256"], actual_sha)
            )
        if wanted.get("size") is not None and len(data) != wanted["size"]:
            problems.append(
                "%s 的回读 size 不符：expect %s，got %s" % (name, wanted["size"], len(data))
            )

    return checked, problems


# --------------------------------------------------------------------------- modes


def load_prebuild(root: Path) -> Dict[str, Any]:
    path = root / pp.PREBUILD_FILE
    if not path.is_file():
        raise MirrorError("%s 不存在：上传清单得从 prebuild.json 推（先有票据 1 的钉死摘要）" % path)
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise MirrorError("%s 不是合法 JSON：%s" % (path, error))


def run_qiniu_tool(args: List[str]) -> int:
    return qp.main(args)


def mode_plan(root: Path, manifest: Dict[str, Any], cache: Path) -> int:
    path = write_upload_manifest(root, manifest)
    say("upload manifest: %s" % path)
    return run_qiniu_tool(["--manifest", str(path), "--dir", str(cache), "--dry-run"])


def mode_local(root: Path, manifest: Dict[str, Any], cache: Path, out_dir: str) -> int:
    if not out_dir:
        raise MirrorError("local 需要 --out-dir：本地落盘自检的输出目录（镜像布局写到 <out-dir>/prebuild/deckcraft/<version>/）")
    path = write_upload_manifest(root, manifest)
    return run_qiniu_tool(["--manifest", str(path), "--dir", str(cache), "--out-dir", out_dir])


def mode_upload(
    root: Path,
    manifest: Dict[str, Any],
    cache: Path,
    domain: str,
    prefix: str,
    version: str,
    fetch: Callable[[str], bytes] = fetch_bytes,
) -> int:
    base = version_base(domain, prefix, version)
    if object_exists(base, "manifest.json", fetch):
        raise MirrorError(
            "版本目录 %s/%s/ 已存在：镜像版本目录不可变，拒绝覆盖。"
            "要换内容就发新版本（升 prebuild.json 的 version 并重开一张票），"
            "不要往旧版本目录里写字节。已有对象一个都没动。"
            % (prefix, version)
        )
    path = write_upload_manifest(root, manifest)
    code = run_qiniu_tool(
        ["--manifest", str(path), "--dir", str(cache), "--domain", domain.strip()]
    )
    if code != 0:
        return code
    say("upload done; 开始回读校验（size + sha256 对 manifest.json / SHA256SUMS / prebuild.json）")
    checked, problems = verify_remote(base, manifest, fetch)
    if problems:
        for problem in problems:
            eprint("verify: %s" % problem)
        eprint("回读校验失败：%d 个问题（共读了 %d 个对象）" % (len(problems), checked))
        return 1
    say("回读校验通过：%d 个对象的 size 与 sha256 与 manifest.json / SHA256SUMS 一致" % checked)
    return 0


def mode_verify(manifest: Dict[str, Any], domain: str, prefix: str, version: str, fetch: Callable[[str], bytes] = fetch_bytes) -> int:
    base = version_base(domain, prefix, version)
    checked, problems = verify_remote(base, manifest, fetch)
    if problems:
        for problem in problems:
            eprint("verify: %s" % problem)
        eprint("回读校验失败：%d 个问题（共读了 %d 个对象）" % (len(problems), checked))
        return 1
    say("回读校验通过：%d 个对象的 size 与 sha256 与 manifest.json / SHA256SUMS 一致" % checked)
    return 0


# --------------------------------------------------------------------------- cli


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="prebuild_mirror.py",
        description="Mirror the DeckCraft prebuild assets to prebuild/deckcraft/<version>/.",
    )
    parser.add_argument(
        "mode",
        choices=["manifest", "plan", "local", "upload", "verify"],
        help="what to do: emit the manifest, dry-run, write a local mirror, upload, or verify",
    )
    parser.add_argument("--root", default=str(HERE.parent), help="repository root (default: this repo)")
    parser.add_argument("--out", default="", help="manifest mode: write the derived upload manifest here")
    parser.add_argument("--out-dir", default="", help="local mode: where to write the mirror layout")
    parser.add_argument(
        "--domain",
        default="",
        help="public CDN base used for the immutability check and the read-back (or %s)" % ENV_DOMAIN,
    )
    return parser


def main(argv: Optional[List[str]] = None, env: Optional[Dict[str, str]] = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    env = os.environ if env is None else env
    root = Path(args.root).resolve()
    try:
        prebuild = load_prebuild(root)
        manifest = mirror_manifest(prebuild)

        if args.mode == "manifest":
            text = json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n"
            if args.out:
                target = Path(args.out)
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text, encoding="utf-8")
                say("wrote %s" % target)
            else:
                sys.stdout.write(text)
            return 0

        if args.mode == "verify":
            domain = args.domain or env.get(ENV_DOMAIN, "")
            return mode_verify(manifest, domain, manifest["prefix"], manifest["version"])

        pinned = pinned_by_name(prebuild)
        cache = ensure_assets(root, prebuild, pinned, env)

        if args.mode == "plan":
            return mode_plan(root, manifest, cache)
        if args.mode == "local":
            return mode_local(root, manifest, cache, args.out_dir)
        domain = args.domain or env.get(ENV_DOMAIN, "")
        return mode_upload(root, manifest, cache, domain, manifest["prefix"], manifest["version"])
    except MirrorError as error:
        eprint(str(error))
        return 1


if __name__ == "__main__":
    sys.exit(main())
