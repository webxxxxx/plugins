#!/usr/bin/env python3
"""Fetch, verify and place the upstream GridCraft prebuild payload.

Called by build.sh before cargo. For the platform being built it

  1. reads prebuild.json (pinned upstream version, asset names, sha256, size),
  2. makes sure every needed asset is in .cache/prebuild/<version>/ (qiniu mirror
     first via $GRIDCRAFT_PREBUILD_BASE, else an explicit, logged fallback to the
     GitHub release),
  3. verifies size + sha256 and refuses to go on when either is off,
  4. only then clears package/payload/web and the CLI binary in package/payload/bin
     and lays down the web site (flattened to the payload root) and
     package/payload/bin/gridcraft-cli(.exe).

GRIDCRAFT_SKIP_PREBUILD=1 skips 2-4 entirely and writes a stand-alone placeholder
page to package/payload/web/index.html, so `ui.entry` still resolves in dev builds.

`--pin` is the maintenance mode: it downloads the named assets, checks them against
the upstream SHA256SUMS.txt (whose own digest is pinned in prebuild.json) and writes
sha256/size into prebuild.json. It refuses to write when any digest disagrees.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import posixpath
import re
import shutil
import struct
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

PREBUILD_FILE = "prebuild.json"
MIRROR_PREFIX = "prebuild/gridcraft"
CLI_BINARY_NAMES = ("gridcraft-cli", "gridcraft-cli.exe")
WEB_DIR = Path("package") / "payload" / "web"
BIN_DIR = Path("package") / "payload" / "bin"
ICONS_DIR = Path("package") / "payload" / "icons"
ICON_NAME = "gridcraft.png"

MINIMAL_INDEX_HTML = """<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8"/>
  <meta name="viewport" content="width=device-width, initial-scale=1"/>
  <title>GridCraft &middot; prebuild payload missing</title>
</head>
<body>
  <h1>GridCraft prebuild payload missing</h1>
  <p>
    This build ran with <code>GRIDCRAFT_SKIP_PREBUILD=1</code>, so the upstream
    GridCraft WebASM site and the bundled <code>gridcraft-cli</code> were not
    fetched. <code>package/payload/web</code> holds this placeholder page only.
  </p>
  <p>
    Rebuild without <code>GRIDCRAFT_SKIP_PREBUILD</code> to get the real GridCraft
    UI at this address.
  </p>
</body>
</html>
"""

ATTR_REF_RE = re.compile(r'(?P<attr>\b(?:src|href)\s*=\s*)(?P<quote>["\'])(?P<value>/[^"\']*)(?P=quote)')


class PrebuildError(RuntimeError):
    """Something about the pinned assets or their bytes is not what we expect."""


# --------------------------------------------------------------------------- utils


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def load_prebuild(path: Path) -> dict:
    if not path.is_file():
        raise PrebuildError(f"{path} is missing: the prebuild asset digests are not pinned")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        raise PrebuildError(f"{path} is not valid JSON: {exc}") from exc


def cache_dir_for(root: Path, prebuild: dict) -> Path:
    return root / ".cache" / "prebuild" / prebuild["version"]


def cli_binary_name(platform: str, entry: dict) -> str:
    if entry.get("binary"):
        return entry["binary"]
    return "gridcraft-cli.exe" if "windows" in platform else "gridcraft-cli"


def cli_entry_for(prebuild: dict, platform: str) -> dict:
    for entry in prebuild.get("cli") or []:
        if platform in (entry.get("platforms") or []):
            return entry
    raise PrebuildError(
        f"prebuild.json pins no CLI asset for platform {platform}; "
        f"add an entry to \"cli\" before building for it"
    )


def web_entry_for(prebuild: dict) -> dict:
    entry = prebuild.get("web")
    if not entry:
        raise PrebuildError("prebuild.json has no \"web\" asset")
    return entry


def pinned_assets(prebuild: dict, platform: str) -> list:
    return [web_entry_for(prebuild), cli_entry_for(prebuild, platform)]


def mirror_url(env: dict, prebuild: dict, name: str):
    base = (env.get("GRIDCRAFT_PREBUILD_BASE") or "").strip()
    if not base:
        return None
    return f"{base.rstrip('/')}/{MIRROR_PREFIX}/{prebuild['version']}/{name}"


def release_base(env: dict, prebuild: dict) -> str:
    base = (env.get("GRIDCRAFT_RELEASE_BASE") or prebuild.get("release_base") or "").strip()
    if not base:
        raise PrebuildError(
            "no release base for the GitHub fallback: set GRIDCRAFT_RELEASE_BASE "
            "or pin release_base in prebuild.json"
        )
    return base.rstrip("/")


def fetch_to(url: str, dst: Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    partial = dst.with_name(dst.name + ".part")
    try:
        with urllib.request.urlopen(url, timeout=600) as resp, open(partial, "wb") as fh:
            shutil.copyfileobj(resp, fh, 1 << 20)
        os.replace(partial, dst)
    finally:
        if partial.exists():
            partial.unlink()


def obtain_asset(name: str, root: Path, prebuild: dict, env: dict, log) -> Path:
    """Return the cached copy of `name`, downloading it from mirror or release."""
    cached = cache_dir_for(root, prebuild) / name
    if cached.is_file():
        log(f"prebuild cache hit: {cached}")
        return cached

    mirror = mirror_url(env, prebuild, name)
    if mirror:
        try:
            fetch_to(mirror, cached)
            log(f"prebuild fetched from qiniu mirror: {mirror}")
            return cached
        except Exception as exc:  # noqa: BLE001 - any miss means "try the release"
            log(f"prebuild mirror miss for {name} ({mirror}): {exc}")
    else:
        log("GRIDCRAFT_PREBUILD_BASE is not set: no qiniu mirror to try")

    fallback = f"{release_base(env, prebuild)}/{name}"
    log(f"prebuild fallback to GitHub release: {fallback}")
    try:
        fetch_to(fallback, cached)
    except Exception as exc:  # noqa: BLE001
        raise PrebuildError(f"cannot download {name} from mirror or GitHub release: {exc}") from exc
    return cached


def verify_asset(path: Path, entry: dict) -> None:
    expected_sha = entry.get("sha256")
    expected_size = entry.get("size")
    if not expected_sha or expected_size is None:
        raise PrebuildError(
            f"prebuild.json pins no sha256/size for {entry['name']}: "
            f"run scripts/prepare_payload.py --pin after verifying the download"
        )
    actual_size = path.stat().st_size
    if actual_size != expected_size:
        raise PrebuildError(
            f"size mismatch for {entry['name']}: prebuild.json says {expected_size}, "
            f"the file is {actual_size} bytes"
        )
    actual_sha = sha256_of(path)
    if actual_sha != expected_sha:
        raise PrebuildError(
            f"sha256 mismatch for {entry['name']}: prebuild.json says {expected_sha}, "
            f"the file is {actual_sha}"
        )


# ----------------------------------------------------------------------- payload layout


def clear_payload(root: Path) -> None:
    """Drop the previous web tree, the CLI binaries and the extracted icon.

    Never touches the plugin binary itself (payload/bin/gridcraft(.exe))."""
    web_dir = root / WEB_DIR
    if web_dir.exists():
        shutil.rmtree(web_dir)
    web_dir.mkdir(parents=True, exist_ok=True)
    bin_dir = root / BIN_DIR
    for name in CLI_BINARY_NAMES:
        candidate = bin_dir / name
        if candidate.exists():
            candidate.unlink()
    icons_dir = root / ICONS_DIR
    if icons_dir.exists():
        shutil.rmtree(icons_dir)


def shared_top_dir(names) -> str:
    names = [name for name in names if name]
    if not names:
        return ""
    tops = {name.split("/", 1)[0] for name in names}
    if len(tops) != 1:
        return ""
    top = tops.pop()
    if all(name == top or name.startswith(top + "/") for name in names):
        return top + "/"
    return ""


def safe_member_path(dest_dir: Path, relative: str) -> Path:
    if relative.startswith("/") or ".." in relative.split("/"):
        raise PrebuildError(f"refusing to extract suspicious archive member {relative!r}")
    return dest_dir.joinpath(*[part for part in relative.split("/") if part not in ("", ".")])


def extract_web(archive: Path, web_dir: Path, log) -> list:
    """Flatten the web zip's single top directory onto the payload web root."""
    written = []
    with zipfile.ZipFile(archive) as zf:
        members = zf.infolist()
        prefix = shared_top_dir([m.filename for m in members])
        for member in members:
            if member.is_dir():
                continue
            relative = member.filename[len(prefix):] if prefix else member.filename
            if not relative:
                continue
            target = safe_member_path(web_dir, relative)
            target.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(member) as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out, 1 << 20)
            written.append(target)
    if not written:
        raise PrebuildError(f"{archive.name} has no files to place")
    log(f"prebuild flattened {len(written)} web member(s) from {archive.name} to {WEB_DIR.as_posix()}")
    return written


def extract_cli(archive: Path, binary: str, bin_dir: Path, log) -> Path:
    """Lift just the CLI binary out of the upstream archive (zip or tar.gz)."""
    name = archive.name
    if name.endswith(".zip"):
        with zipfile.ZipFile(archive) as zf:
            for member in zf.infolist():
                if member.is_dir() or posixpath.basename(member.filename) != binary:
                    continue
                bin_dir.mkdir(parents=True, exist_ok=True)
                target = bin_dir / binary
                with zf.open(member) as src, open(target, "wb") as out:
                    shutil.copyfileobj(src, out, 1 << 20)
                os.chmod(target, 0o755)
                log(f"prebuild placed {(BIN_DIR / binary).as_posix()} <- {name}:{member.filename}")
                return target
        raise PrebuildError(f"{name} carries no {binary} member")
    if name.endswith(".tar.gz") or name.endswith(".tgz"):
        with tarfile.open(archive, "r:gz") as tf:
            for member in tf.getmembers():
                if not member.isfile() or posixpath.basename(member.name) != binary:
                    continue
                bin_dir.mkdir(parents=True, exist_ok=True)
                target = bin_dir / binary
                source = tf.extractfile(member)
                if source is None:
                    continue
                with source, open(target, "wb") as out:
                    shutil.copyfileobj(source, out, 1 << 20)
                os.chmod(target, 0o755)
                log(f"prebuild placed {(BIN_DIR / binary).as_posix()} <- {name}:{member.name}")
                return target
        raise PrebuildError(f"{name} carries no {binary} member")
    raise PrebuildError(f"unsupported CLI archive type for {name} (expected .zip, .tar.gz or .tgz)")


PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def largest_png_in_ico(data: bytes) -> bytes:
    """Pull the biggest PNG embedded in an .ico (Vista+ icon containers are PNGs)."""
    if len(data) < 6:
        raise PrebuildError("ICO 文件太小，没有图像条目")
    _reserved, kind, count = struct.unpack_from("<HHH", data, 0)
    if kind != 1:
        raise PrebuildError(f"不是 .ico 文件（type={kind}）")
    best = b""
    for index in range(count):
        offset = 6 + index * 16
        if offset + 16 > len(data):
            break
        _w, _h, _colors, _res, _planes, _bpp, size, image_offset = struct.unpack_from(
            "<BBBBHHII", data, offset
        )
        blob = data[image_offset : image_offset + size]
        if blob.startswith(PNG_MAGIC) and len(blob) > len(best):
            best = blob
    if not best:
        raise PrebuildError(".ico 里没有 PNG 图像条目（只有旧式 BMP 条目）")
    return best


def extract_icon(web_dir: Path, icons_dir: Path, log) -> Path:
    """Take the upstream app icon out of the flattened web site and write it as PNG.

    The web zip ships the app icon as `gridcraft-<hash>.ico`; its entries are PNGs,
    so the largest one becomes `payload/icons/gridcraft.png` (the manifest's `icons`).
    """
    icons = sorted(web_dir.glob("*.ico"))
    if not icons:
        raise PrebuildError(
            f"{WEB_DIR.as_posix()} 里没有 .ico 文件：manifest 声明的 icons 会落位失败"
        )
    source = icons[0]
    png = largest_png_in_ico(source.read_bytes())
    icons_dir.mkdir(parents=True, exist_ok=True)
    target = icons_dir / ICON_NAME
    target.write_bytes(png)
    log(
        f"prebuild extracted the app icon: {(ICONS_DIR / ICON_NAME).as_posix()} "
        f"({len(png)} bytes, largest PNG in {source.name})"
    )
    return target


def normalize_index_html(web_dir: Path, log) -> list:
    """Rewrite root-absolute asset references so the site works under a base href."""
    index = web_dir / "index.html"
    if not index.is_file():
        return []
    html = index.read_text(encoding="utf-8")
    fixes = []

    def repl(match):
        value = match.group("value")
        if value.startswith("//"):
            return match.group(0)
        fixes.append(value)
        return f'{match.group("attr")}{match.group("quote")}.{value}{match.group("quote")}'

    rewritten = ATTR_REF_RE.sub(repl, html)
    if fixes:
        index.write_text(rewritten, encoding="utf-8")
        log(
            f"index.html: rewrote {len(fixes)} root-absolute asset reference(s) to relative "
            f"({', '.join(fixes)}) so the page works under the host's base href"
        )
    return fixes


def write_minimal_index(web_dir: Path, log) -> Path:
    web_dir.mkdir(parents=True, exist_ok=True)
    index = web_dir / "index.html"
    index.write_text(MINIMAL_INDEX_HTML, encoding="utf-8")
    log(f"GRIDCRAFT_SKIP_PREBUILD=1: wrote placeholder {index.as_posix()} (prebuild payload missing)")
    return index


# --------------------------------------------------------------------------- the modes


def prepare(root: Path, platform: str, prebuild: dict, env: dict, log) -> int:
    entries = pinned_assets(prebuild, platform)
    cli_entry = entries[1]
    binary = cli_binary_name(platform, cli_entry)

    # verify first: on any mismatch nothing on disk changes and no build happens
    sources = {}
    for entry in entries:
        path = obtain_asset(entry["name"], root, prebuild, env, log)
        verify_asset(path, entry)
        log(f"prebuild verified {entry['name']} ({entry['size']} bytes, sha256 {entry['sha256'][:12]}…)")
        sources[entry["name"]] = path

    clear_payload(root)
    web_dir = root / WEB_DIR
    extract_web(sources[web_entry_for(prebuild)["name"]], web_dir, log)
    normalize_index_html(web_dir, log)
    extract_icon(web_dir, root / ICONS_DIR, log)
    extract_cli(sources[cli_entry["name"]], binary, root / BIN_DIR, log)
    log(f"prebuild ready for {platform}: {WEB_DIR.as_posix()}/index.html + {BIN_DIR.as_posix()}/{binary}")
    return 0


def parse_sums(text: str) -> dict:
    sums = {}
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        digest, name = parts[0], parts[-1].lstrip("*")
        sums[name] = digest
    return sums


def pin(root: Path, prebuild: dict, prebuild_path: Path, env: dict, log) -> int:
    sums_sha = prebuild.get("sums_sha256")
    if not sums_sha:
        raise PrebuildError(
            "prebuild.json pins no sums_sha256; the upstream SHA256SUMS.txt cannot be trusted"
        )
    sums_name = prebuild.get("sums_asset", "SHA256SUMS.txt")
    sums_path = obtain_asset(sums_name, root, prebuild, env, log)
    actual_sums_sha = sha256_of(sums_path)
    if actual_sums_sha != sums_sha:
        raise PrebuildError(
            f"{sums_name} sha256 mismatch: prebuild.json pins {sums_sha}, the file is {actual_sums_sha}"
        )
    sums = parse_sums(sums_path.read_text(encoding="utf-8"))

    entries = [web_entry_for(prebuild)] + list(prebuild.get("cli") or [])
    resolved = []
    for entry in entries:
        path = obtain_asset(entry["name"], root, prebuild, env, log)
        actual_sha = sha256_of(path)
        expected = sums.get(entry["name"])
        if expected is None:
            raise PrebuildError(f"{entry['name']} is not listed in {sums_name}: refusing to pin it")
        if actual_sha != expected:
            raise PrebuildError(
                f"{entry['name']} sha256 mismatch against {sums_name}: "
                f"upstream says {expected}, the file is {actual_sha}"
            )
        resolved.append((entry, actual_sha, path.stat().st_size))
        log(f"prebuild pin verified {entry['name']} ({path.stat().st_size} bytes)")

    for entry, actual_sha, actual_size in resolved:
        entry["sha256"] = actual_sha
        entry["size"] = actual_size
    prebuild_path.write_text(json.dumps(prebuild, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    log(f"prebuild pin wrote {len(resolved)} digest(s) to {prebuild_path.name}")
    return 0


# ------------------------------------------------------------------------------- main


def main(argv=None, env=None, log=None) -> int:
    root_default = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description="Fetch, verify and place the GridCraft prebuild payload")
    parser.add_argument("--root", default=str(root_default), help="repository root (default: this repo)")
    parser.add_argument("--platform", default="", help="cargo target triple being built")
    parser.add_argument("--prebuild", default="", help="path to prebuild.json (default: <root>/prebuild.json)")
    parser.add_argument("--pin", action="store_true", help="verify digests against upstream SHA256SUMS.txt and write prebuild.json")
    args = parser.parse_args(argv)

    env = os.environ if env is None else env
    if log is None:
        log = lambda message: print(f"[prepare_payload] {message}", file=sys.stderr)  # noqa: E731

    root = Path(args.root).resolve()
    prebuild_path = Path(args.prebuild) if args.prebuild else root / PREBUILD_FILE
    try:
        prebuild = load_prebuild(prebuild_path)
        if args.pin:
            return pin(root, prebuild, prebuild_path, env, log)
        if env.get("GRIDCRAFT_SKIP_PREBUILD") == "1":
            log("GRIDCRAFT_SKIP_PREBUILD=1: skipping the prebuild payload, Rust bridge only")
            clear_payload(root)
            write_minimal_index(root / WEB_DIR, log)
            return 0
        platform = args.platform
        if not platform:
            raise PrebuildError("--platform is required (build.sh passes the cargo target triple)")
        return prepare(root, platform, prebuild, env, log)
    except PrebuildError as exc:
        log(f"error: {exc}")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
