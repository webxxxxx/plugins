#!/usr/bin/env python3
"""Upload PhotoCraft's prebuilt packages to the Qiniu mirror.

Layout written under the bucket:

    <prefix>/<version>/<asset>
    <prefix>/<version>/SHA256SUMS
    <prefix>/<version>/manifest.json

The build reads the same layout when `PHOTOCRAFT_PREBUILD_BASE` points at
`https://<domain>/<prefix>/<version>`; otherwise it downloads from GitHub.

Usage (needs `pip install qiniu==7.18.0`):

    QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=... \
    python3 scripts/upload_prebuild.py --dir .cache/prebuild

`--dry-run` needs no SDK and no credentials.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
MANIFEST = HERE / "prebuild.json"
DEFAULT_PREFIX = "prebuild/photocraft"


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
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def mime_for(name: str) -> str:
    if name.endswith(".zip"):
        return "application/zip"
    if name.endswith((".tar.gz", ".tgz")):
        return "application/gzip"
    if name.endswith(".json"):
        return "application/json"
    if name.endswith(".txt"):
        return "text/plain"
    return "application/octet-stream"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", required=True, help="directory holding the downloaded assets")
    parser.add_argument("--prefix", default=DEFAULT_PREFIX)
    parser.add_argument("--version", default="")
    parser.add_argument("--all", action="store_true", help="upload every file in --dir, not just the manifest set")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--bucket", default=os.environ.get("QINIU_BUCKET", ""))
    parser.add_argument("--access-key", default=os.environ.get("QINIU_ACCESS_KEY", ""))
    parser.add_argument("--secret-key", default=os.environ.get("QINIU_SECRET_KEY", ""))
    args = parser.parse_args()

    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    version = args.version or manifest["version"]
    if version != manifest["version"]:
        fail(f"prebuild.json is {manifest['version']}, requested {version}")
    source = Path(args.dir)
    if not source.is_dir():
        fail(f"no such directory: {source}")

    if args.all:
        files = sorted(path for path in source.iterdir() if path.is_file())
    else:
        wanted = {asset["file"] for asset in manifest["assets"].values()}
        wanted.add(manifest["web"]["file"])
        files = [source / name for name in sorted(wanted)]
        missing = [path.name for path in files if not path.is_file()]
        if missing:
            fail("missing assets: " + ", ".join(missing))

    expected = {
        entry["file"]: entry["sha256"]
        for entry in list(manifest["assets"].values()) + [manifest["web"]]
    }
    entries = []
    for path in files:
        digest = sha256_file(path)
        known = expected.get(path.name)
        if known and known != digest:
            fail(f"{path.name}: sha256 {digest} does not match prebuild.json {known}")
        entries.append(
            {"name": path.name, "size": path.stat().st_size, "sha256": digest}
        )
        print(f"{path.name}\t{human(path.stat().st_size)}\t{digest}", file=sys.stderr)

    sums = "\n".join(f"{entry['sha256']}  {entry['name']}" for entry in entries) + "\n"
    record = {
        "version": version,
        "prefix": f"{args.prefix.rstrip('/')}/{version}",
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "files": entries,
    }
    out_dir = source / "_upload"
    out_dir.mkdir(exist_ok=True)
    (out_dir / "SHA256SUMS").write_text(sums, encoding="utf-8")
    (out_dir / "manifest.json").write_text(
        json.dumps(record, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    files.extend([out_dir / "SHA256SUMS", out_dir / "manifest.json"])

    prefix = f"{args.prefix.rstrip('/')}/{version}"
    if args.dry_run:
        for path in files:
            print(f"would upload {prefix}/{path.name}  ({human(path.stat().st_size)})")
        return
    if not (args.bucket and args.access_key and args.secret_key):
        fail("QINIU_BUCKET, QINIU_ACCESS_KEY and QINIU_SECRET_KEY are required (or use --dry-run)")
    try:
        import qiniu  # noqa: PLC0415
    except ImportError:
        fail("the qiniu SDK is required: pip install qiniu==7.18.0")

    auth = qiniu.Auth(args.access_key, args.secret_key)
    for path in files:
        key = f"{prefix}/{path.name}"
        token = auth.upload_token(args.bucket, key, 3600)
        print(f"upload {key} ({human(path.stat().st_size)})", file=sys.stderr)
        result, info = qiniu.put_file(
            token,
            key,
            str(path),
            mime_type=mime_for(path.name),
        )
        if info.status_code != 200 or result.get("key") != key:
            fail(f"upload {key} failed: HTTP {info.status_code} {result}")
    print(f"uploaded {len(files)} files to qs://{args.bucket}/{prefix}", file=sys.stderr)


if __name__ == "__main__":
    main()
