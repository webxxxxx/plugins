#!/usr/bin/env python3
"""Fetch PhotoCraft's prebuilt CLI and WebASM site into the package payload.

The plugin does not vendor PhotoCraft in git. At build time this script picks
the asset for the target triple from `prebuild.json`, downloads it (GitHub
release by default, or `--base` / `PHOTOCRAFT_PREBUILD_BASE` for a Qiniu
mirror), verifies its SHA-256, and puts only what the package needs into
`package/payload/`:

    payload/bin/photocraft-cli[.exe]   the CLI the bridge spawns
    payload/web/web/                   the static WebASM site

Standard library only; no qiniu SDK is needed to *download* from a public
mirror.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sys
import tarfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent.parent
MANIFEST = HERE / "prebuild.json"
USER_AGENT = "svcd-photocraft-build/0.1"
CHUNK = 1024 * 1024
MAX_ATTEMPTS = 3


def fail(message: str) -> "NoReturn":
    print(f"photocraft: {message}", file=sys.stderr)
    raise SystemExit(1)


def human(size: int) -> str:
    value = float(size)
    for unit in ("B", "KiB", "MiB", "GiB"):
        if value < 1024 or unit == "GiB":
            return f"{value:.1f} {unit}"
        value /= 1024
    return f"{size} B"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(CHUNK), b""):
            digest.update(chunk)
    return digest.hexdigest()


def download(url: str, dest: Path, expected_sha: str, expected_size: int) -> None:
    if dest.is_file() and dest.stat().st_size == expected_size:
        if sha256_file(dest) == expected_sha:
            print(f"cache hit {dest} ({human(expected_size)})", file=sys.stderr)
            return
        dest.unlink()
    dest.parent.mkdir(parents=True, exist_ok=True)
    part = dest.with_name(dest.name + ".part")
    for attempt in range(1, MAX_ATTEMPTS + 1):
        part.unlink(missing_ok=True)
        try:
            request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
            with urllib.request.urlopen(request, timeout=120) as response, part.open("wb") as out:
                total = int(response.headers.get("Content-Length") or 0)
                done = 0
                next_report = 0
                while True:
                    chunk = response.read(CHUNK)
                    if not chunk:
                        break
                    out.write(chunk)
                    done += len(chunk)
                    if done >= next_report:
                        percent = f" {done * 100 // total}%" if total else ""
                        print(
                            f"  {dest.name}: {human(done)}{percent}",
                            file=sys.stderr,
                            end="\r",
                            flush=True,
                        )
                        next_report = done + 32 * CHUNK
            if done == 0:
                raise OSError("empty response")
            print(file=sys.stderr)
        except (urllib.error.URLError, OSError) as error:
            part.unlink(missing_ok=True)
            if attempt == MAX_ATTEMPTS:
                fail(f"download {url} failed: {error}")
            wait = 2 ** attempt
            print(f"  retry {attempt}/{MAX_ATTEMPTS} in {wait}s: {error}", file=sys.stderr)
            time.sleep(wait)
            continue
        size = part.stat().st_size
        if expected_size and size != expected_size:
            part.unlink(missing_ok=True)
            fail(f"{dest.name}: expected {expected_size} bytes, got {size}")
        digest = sha256_file(part)
        if digest != expected_sha:
            part.unlink(missing_ok=True)
            fail(f"{dest.name}: sha256 {digest} does not match {expected_sha}")
        os.replace(part, dest)
        print(f"downloaded {dest.name} ({human(size)})", file=sys.stderr)
        return


def choose_member(names: list[str], basename: str) -> str:
    wanted = PurePosixPath(basename).name
    candidates = [
        name
        for name in names
        if not name.endswith("/") and PurePosixPath(name).name == wanted
    ]
    if not candidates:
        fail(f"archive has no {basename}")
    candidates.sort(key=lambda name: (name.count("/"), name))
    return candidates[0]


def extract_cli(archive: Path, basename: str, target: Path) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    target.unlink(missing_ok=True)
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as bundle:
            member = choose_member(bundle.namelist(), basename)
            target.write_bytes(bundle.read(member))
    elif archive.name.endswith((".tar.gz", ".tgz")):
        with tarfile.open(archive, "r:gz") as bundle:
            member = choose_member([item.name for item in bundle.getmembers() if item.isfile()], basename)
            source = bundle.extractfile(member)
            if source is None:
                fail(f"cannot read {member} from {archive.name}")
            with target.open("wb") as out:
                shutil.copyfileobj(source, out)
    else:
        fail(f"unsupported archive: {archive.name}")
    target.chmod(0o755)
    print(f"cli   -> {target} ({human(target.stat().st_size)})", file=sys.stderr)


def safe_join(root: Path, relative: str) -> Path:
    path = PurePosixPath(relative)
    if path.is_absolute() or any(part in ("", ".", "..") for part in path.parts):
        fail(f"unsafe path in web archive: {relative}")
    return root.joinpath(*path.parts)


def extract_web(archive: Path, target: Path) -> None:
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True)
    with zipfile.ZipFile(archive) as bundle:
        names = [name for name in bundle.namelist() if not name.endswith("/")]
        roots = {PurePosixPath(name).parts[0] for name in names if PurePosixPath(name).parts}
        strip = len(roots) == 1
        for name in names:
            if "__MACOSX" in name or PurePosixPath(name).name == ".DS_Store":
                continue
            parts = PurePosixPath(name).parts[1:] if strip else PurePosixPath(name).parts
            if not parts:
                continue
            relative = "/".join(parts)
            destination = safe_join(target, relative)
            destination.parent.mkdir(parents=True, exist_ok=True)
            with bundle.open(name) as source, destination.open("wb") as out:
                shutil.copyfileobj(source, out)
    entry = target / "index.html"
    if not entry.is_file():
        fail(f"web archive has no index.html after extraction ({entry})")
    # wasm-bindgen puts the eframe snippet at the site root, but
    # `app/photocraft-web.js` imports it as `./snippets/...`, i.e. app/snippets.
    # Keep the root copy for index.html's modulepreload and add the one the app
    # module actually resolves. Without it the app stalls on "Loading
    # PhotoCraft..." with a 404 for app/snippets/... in the console.
    snippets = target / "snippets"
    if snippets.is_dir():
        destination = target / "app" / "snippets"
        if destination.exists():
            shutil.rmtree(destination)
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(snippets, destination)
    print(f"web   -> {target} ({sum(p.stat().st_size for p in target.rglob('*') if p.is_file())} bytes)", file=sys.stderr)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform", required=True, help="cargo target triple")
    parser.add_argument("--payload", default=str(HERE / "package" / "payload"))
    parser.add_argument("--cache", default=str(HERE / ".cache" / "prebuild"))
    parser.add_argument(
        "--manifest",
        default=os.environ.get("PHOTOCRAFT_PREBUILD_MANIFEST", str(MANIFEST)),
        help=argparse.SUPPRESS,
    )
    parser.add_argument("--base", default=os.environ.get("PHOTOCRAFT_PREBUILD_BASE", ""))
    parser.add_argument("--version", default="", help="must match prebuild.json when set")
    parser.add_argument("--skip-web", action="store_true")
    parser.add_argument("--web-only", action="store_true")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    manifest = json.loads(Path(args.manifest).read_text(encoding="utf-8"))
    if args.version and args.version != manifest["version"]:
        fail(f"prebuild.json is {manifest['version']}, requested {args.version}")
    asset = manifest["assets"].get(args.platform)
    if asset is None:
        fail(
            f"no prebuilt asset for {args.platform}; known: "
            + ", ".join(sorted(manifest["assets"]))
        )
    base = args.base.rstrip("/") if args.base else f"{manifest['source']}/{manifest['tag']}"
    url = f"{base}/{asset['file']}"
    web = manifest["web"]
    web_url = f"{base}/{web['file']}"

    payload = Path(args.payload)
    cache = Path(args.cache)
    cli_name = "photocraft-cli.exe" if args.platform.endswith("windows-msvc") else "photocraft-cli"
    cli_target = payload / "bin" / cli_name

    print(f"photocraft {manifest['version']} for {args.platform}", file=sys.stderr)
    print(f"  cli: {url}", file=sys.stderr)
    if not args.skip_web:
        print(f"  web: {web_url}", file=sys.stderr)
    if args.dry_run:
        return

    if not args.web_only:
        archive = cache / asset["file"]
        download(url, archive, asset["sha256"], asset["size"])
        for old in (payload / "bin").glob("photocraft-cli*"):
            old.unlink()
        extract_cli(archive, asset["member"], cli_target)

    if not args.skip_web:
        web_archive = cache / web["file"]
        download(web_url, web_archive, web["sha256"], web["size"])
        extract_web(web_archive, payload / "web")

    record = {
        "version": manifest["version"],
        "platform": args.platform,
        "asset": asset["file"],
        "sha256": asset["sha256"],
        "web": None if args.skip_web else {"file": web["file"], "sha256": web["sha256"]},
    }
    (payload / "prebuild-info.json").write_text(
        json.dumps(record, indent=2) + "\n", encoding="utf-8"
    )


if __name__ == "__main__":
    main()
