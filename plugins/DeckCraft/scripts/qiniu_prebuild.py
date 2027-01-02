#!/usr/bin/env python3
"""Upload prebuilt packages to a Qiniu prebuild/<project>/<version>/ mirror.

The tool is self-contained: it uses only the Python 3.8+ standard library and
imports the Qiniu SDK lazily, only for a real upload.  It writes three kinds of
objects under the version prefix:

    <prefix>/<version>/<asset files>
    <prefix>/<version>/SHA256SUMS
    <prefix>/<version>/manifest.json

Typical usage:

    QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=... \\
        python3 qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild

    python3 qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --dry-run
    python3 qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --out-dir /tmp/mirror

A manifest has the shape:

    {
      "schema": 1,
      "prefix": "prebuild/my-plugin",
      "version": "1.2.3",
      "files": [
        {"name": "my-plugin-1.2.3-linux.tar.gz", "sha256": "...", "size": 123},
        "my-plugin-1.2.3-windows.zip"
      ]
    }

`files` items may be plain names or objects with extra metadata (platform,
members, ...).  An object without sha256/size is hashed and measured locally.
Top-level metadata other than schema/prefix/version/files is copied into the
generated mirror manifest.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import sys
from pathlib import Path
from typing import Any, Dict, List, NamedTuple, Optional, Tuple

SCHEMA = 1
RESERVED_NAMES = {"SHA256SUMS", "manifest.json"}
ENV_ACCESS = "QINIU_ACCESS_KEY"
ENV_SECRET = "QINIU_SECRET_KEY"
ENV_BUCKET = "QINIU_BUCKET"
ENV_DOMAIN = "QINIU_DOMAIN"
SDK_HINT = "python3 -m pip install 'qiniu==7.18.0'"
VERSION_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._+-]*$")
SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")


class PrebuildError(Exception):
    """An expected user/upload error with an actionable message."""


def say(message: str) -> None:
    sys.stdout.write("[qiniu-prebuild] %s\n" % message)


def eprint(message: str) -> None:
    sys.stderr.write("[qiniu-prebuild] %s\n" % message)


def file_digest(path: Path) -> Tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            size += len(chunk)
            digest.update(chunk)
    return digest.hexdigest(), size


def normalize_prefix(value: Any) -> str:
    if not isinstance(value, str) or not value.strip():
        raise PrebuildError("prefix must be a non-empty string")
    raw = value.strip()
    if raw.startswith("/"):
        raise PrebuildError("prefix must not be an absolute path: %r" % value)
    if "\\" in raw or "://" in raw or "\x00" in raw or ":" in raw:
        raise PrebuildError(
            "prefix must be a bucket key prefix, not a URL or backslash path: %r" % value
        )
    prefix = raw.rstrip("/")
    if not prefix:
        raise PrebuildError("prefix must not be empty or only slashes")
    parts = prefix.split("/")
    if any(part in ("", ".", "..") for part in parts):
        raise PrebuildError("prefix contains an empty or relative segment: %r" % value)
    return prefix


def normalize_version(value: Any) -> str:
    if not isinstance(value, str):
        raise PrebuildError("version must be a string")
    version = value.strip()
    if not VERSION_RE.match(version):
        raise PrebuildError(
            "version must match [A-Za-z0-9][A-Za-z0-9._+-]*: %r" % value
        )
    return version


def validate_name(value: Any) -> str:
    if not isinstance(value, str) or not value:
        raise PrebuildError("file name must be a non-empty string")
    if (
        value != value.strip()
        or "/" in value
        or "\\" in value
        or "\x00" in value
        or ":" in value
    ):
        raise PrebuildError(
            "file name must be a plain name without path separators or ':': %r" % value
        )
    if value in (".", ".."):
        raise PrebuildError("invalid file name: %r" % value)
    if value in RESERVED_NAMES:
        raise PrebuildError("file name %r is reserved for generated metadata" % value)
    return value


def validate_sha256(value: Any, name: str) -> str:
    if not isinstance(value, str) or not SHA256_RE.match(value):
        raise PrebuildError("%s: sha256 must be 64 hex characters" % name)
    return value.lower()


def validate_size(value: Any, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise PrebuildError("%s: size must be a non-negative integer" % name)
    return value


def load_manifest(path: Path) -> Dict[str, Any]:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        raise PrebuildError("cannot read manifest %s: %s" % (path, error))
    try:
        data = json.loads(text)
    except ValueError as error:
        raise PrebuildError("%s is not valid JSON: %s" % (path, error))
    if not isinstance(data, dict):
        raise PrebuildError("%s: manifest must be a JSON object" % path)
    if data.get("schema", SCHEMA) != SCHEMA:
        raise PrebuildError(
            "%s: unsupported schema %r (expected %s)" % (path, data.get("schema"), SCHEMA)
        )
    prefix = normalize_prefix(data.get("prefix"))
    version = normalize_version(data.get("version"))
    files = data.get("files")
    if not isinstance(files, list) or not files:
        raise PrebuildError("%s: files must be a non-empty array" % path)
    entries: List[Dict[str, Any]] = []
    seen = set()
    for index, item in enumerate(files):
        if isinstance(item, str):
            name = validate_name(item)
            entry: Dict[str, Any] = {"name": name}
        elif isinstance(item, dict):
            name = validate_name(item.get("name"))
            entry = dict(item)
            entry["name"] = name
            if "sha256" in item:
                entry["sha256"] = validate_sha256(item.get("sha256"), name)
            if "size" in item:
                entry["size"] = validate_size(item.get("size"), name)
        else:
            raise PrebuildError(
                "%s: files[%d] must be a file name or an object" % (path, index)
            )
        if name in seen:
            raise PrebuildError("%s: duplicate file %r" % (path, name))
        seen.add(name)
        entries.append(entry)
    extras = {
        key: value
        for key, value in data.items()
        if key not in ("schema", "prefix", "version", "files")
    }
    return {"prefix": prefix, "version": version, "entries": entries, "extras": extras}


def entries_from_cli(directory: Path, files: List[str], upload_all: bool) -> List[Dict[str, Any]]:
    names: List[str] = []
    if files:
        names = [validate_name(name) for name in files]
    elif upload_all:
        if not directory.is_dir():
            raise PrebuildError("asset directory not found: %s" % directory)
        names = [
            child.name
            for child in sorted(directory.iterdir(), key=lambda item: item.name)
            if child.is_file()
            and not child.name.startswith(".")
            and child.name not in RESERVED_NAMES
        ]
        if not names:
            raise PrebuildError("no files to upload in %s" % directory)
    else:
        raise PrebuildError("pass --files or --all when --manifest is not given")
    seen = set()
    entries: List[Dict[str, Any]] = []
    for name in names:
        if name in seen:
            raise PrebuildError("duplicate file name: %s" % name)
        seen.add(name)
        entries.append({"name": name})
    return entries


def describe_entry(entry: Dict[str, Any]) -> str:
    details = []
    if "size" in entry:
        details.append("%s bytes" % entry["size"])
    if "sha256" in entry:
        details.append("sha256 %s" % entry["sha256"])
    return ", ".join(details)


def key_prefix(prefix: str, version: str) -> str:
    return "%s/%s/" % (prefix, version)


def sorted_entries(entries: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    return sorted(entries, key=lambda item: item["name"])


def announce_plan(prefix: str, version: str, entries: List[Dict[str, Any]]) -> None:
    base = key_prefix(prefix, version)
    for entry in sorted_entries(entries):
        detail = describe_entry(entry)
        say(
            "plan: %s%s%s"
            % (base, entry["name"], (" (%s)" % detail) if detail else "")
        )
    say("plan: %sSHA256SUMS (generated)" % base)
    say("plan: %smanifest.json (generated)" % base)


def verify_files(directory: Path, entries: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    if not directory.is_dir():
        raise PrebuildError("asset directory not found: %s" % directory)
    problems: List[str] = []
    verified: List[Dict[str, Any]] = []
    for entry in sorted_entries(entries):
        name = entry["name"]
        path = directory / name
        if not path.is_file():
            problems.append("missing file %s (expected at %s)" % (name, path))
            continue
        digest, size = file_digest(path)
        entry_problems: List[str] = []
        expected_sha = entry.get("sha256")
        if expected_sha is not None and digest != expected_sha:
            entry_problems.append(
                "%s: sha256 mismatch (expected %s, got %s)"
                % (name, expected_sha, digest)
            )
        expected_size = entry.get("size")
        if expected_size is not None and size != expected_size:
            entry_problems.append(
                "%s: size mismatch (expected %s, got %s)"
                % (name, expected_size, size)
            )
        if entry_problems:
            problems.extend(entry_problems)
            continue
        updated = dict(entry)
        updated["sha256"] = digest
        updated["size"] = size
        verified.append(updated)
    if problems:
        raise PrebuildError("\n".join(problems))
    return verified


def sha256sums_bytes(entries: List[Dict[str, Any]]) -> bytes:
    lines = ["%s  %s" % (entry["sha256"], entry["name"]) for entry in entries]
    return ("\n".join(lines) + "\n").encode("utf-8")


def manifest_bytes(
    prefix: str,
    version: str,
    entries: List[Dict[str, Any]],
    extras: Dict[str, Any],
) -> bytes:
    record = dict(extras)
    record["schema"] = SCHEMA
    record["prefix"] = key_prefix(prefix, version)
    record["version"] = version
    record["files"] = [dict(entry) for entry in entries]
    return (json.dumps(record, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode(
        "utf-8"
    )


def mime_for(name: str) -> str:
    lower = name.lower()
    if lower.endswith(".json"):
        return "application/json; charset=utf-8"
    if (
        name == "SHA256SUMS"
        or lower.endswith(".txt")
        or lower.endswith(".sha256")
        or lower.endswith(".pub")
    ):
        return "text/plain; charset=utf-8"
    if lower.endswith(".zip"):
        return "application/zip"
    if lower.endswith(".tar.gz") or lower.endswith(".tgz"):
        return "application/gzip"
    if lower.endswith(".tar"):
        return "application/x-tar"
    return "application/octet-stream"


class MirrorObject:
    def __init__(
        self,
        key: str,
        mime: str,
        size: int,
        path: Optional[Path] = None,
        data: Optional[bytes] = None,
    ) -> None:
        self.key = key
        self.mime = mime
        self.size = size
        self.path = path
        self.data = data


def build_objects(
    directory: Path,
    prefix: str,
    version: str,
    entries: List[Dict[str, Any]],
    extras: Dict[str, Any],
) -> List[MirrorObject]:
    base = key_prefix(prefix, version)
    objects: List[MirrorObject] = []
    for entry in entries:
        objects.append(
            MirrorObject(
                key=base + entry["name"],
                mime=mime_for(entry["name"]),
                size=entry["size"],
                path=directory / entry["name"],
            )
        )
    sums = sha256sums_bytes(entries)
    objects.append(
        MirrorObject(
            key=base + "SHA256SUMS",
            mime=mime_for("SHA256SUMS"),
            size=len(sums),
            data=sums,
        )
    )
    manifest = manifest_bytes(prefix, version, entries, extras)
    objects.append(
        MirrorObject(
            key=base + "manifest.json",
            mime=mime_for("manifest.json"),
            size=len(manifest),
            data=manifest,
        )
    )
    return objects


def write_out_dir(out_dir: Path, objects: List[MirrorObject]) -> None:
    for obj in objects:
        target = out_dir / obj.key
        target.parent.mkdir(parents=True, exist_ok=True)
        if obj.path is not None:
            shutil.copyfile(str(obj.path), str(target))
        else:
            target.write_bytes(obj.data if obj.data is not None else b"")
        say("wrote %s" % target)


class Credentials(NamedTuple):
    access: str
    secret: str
    bucket: str


def credentials_from_env() -> Credentials:
    values = {
        name: (os.environ.get(name) or "").strip()
        for name in (ENV_ACCESS, ENV_SECRET, ENV_BUCKET)
    }
    missing = [name for name, value in values.items() if not value]
    if missing:
        raise PrebuildError(
            "missing Qiniu credentials: %s. Set them in the environment or CI secrets; "
            "--dry-run and --out-dir work without credentials." % ", ".join(missing)
        )
    return Credentials(values[ENV_ACCESS], values[ENV_SECRET], values[ENV_BUCKET])


def import_sdk() -> Any:
    try:
        import qiniu  # type: ignore
    except ImportError as error:
        raise PrebuildError(
            "the qiniu Python SDK is not installed (%s). Install it with: %s"
            % (error, SDK_HINT)
        )
    return qiniu


def upload_objects(
    sdk: Any,
    credentials: Credentials,
    objects: List[MirrorObject],
) -> None:
    access, secret, bucket = credentials
    try:
        auth = sdk.Auth(access, secret)
    except Exception as error:
        raise PrebuildError("Qiniu Auth failed: %s" % error)
    for obj in objects:
        try:
            token = auth.upload_token(bucket, obj.key, 3600)
            if obj.path is not None:
                result, info = sdk.put_file(
                    token, obj.key, str(obj.path), mime_type=obj.mime
                )
            else:
                result, info = sdk.put_data(
                    token, obj.key, obj.data, mime_type=obj.mime
                )
        except Exception as error:
            raise PrebuildError("upload %s failed: %s" % (obj.key, error))
        status = getattr(info, "status_code", None)
        returned_key = result.get("key") if isinstance(result, dict) else None
        if status != 200 or returned_key != obj.key:
            detail = getattr(info, "text_body", "") or ""
            if not detail and isinstance(result, dict):
                detail = str(result.get("error") or "")
            raise PrebuildError(
                "upload %s to bucket %s failed: HTTP %s %s"
                % (obj.key, bucket, status, detail.strip())
            )
        say("uploaded %s (%s bytes)" % (obj.key, obj.size))


def run(args: argparse.Namespace) -> int:
    directory = Path(args.dir)
    manifest_path = args.manifest
    if manifest_path:
        if args.files or args.all:
            raise PrebuildError("--manifest cannot be combined with --files or --all")
        manifest = load_manifest(Path(manifest_path))
        prefix = manifest["prefix"]
        version = manifest["version"]
        entries = manifest["entries"]
        extras = manifest["extras"]
        if args.prefix:
            requested = normalize_prefix(args.prefix)
            if requested != prefix:
                raise PrebuildError(
                    "--prefix %r does not match manifest prefix %r" % (requested, prefix)
                )
        if args.version:
            requested = normalize_version(args.version)
            if requested != version:
                raise PrebuildError(
                    "--version %r does not match manifest version %r"
                    % (requested, version)
                )
    else:
        if not args.prefix:
            raise PrebuildError("--prefix is required when --manifest is not given")
        if not args.version:
            raise PrebuildError("--version is required when --manifest is not given")
        prefix = normalize_prefix(args.prefix)
        version = normalize_version(args.version)
        entries = entries_from_cli(directory, args.files or [], args.all)
        extras = {}

    if not directory.is_dir():
        raise PrebuildError("asset directory not found: %s" % directory)

    sdk = None
    credentials = None
    if not args.dry_run and not args.out_dir:
        credentials = credentials_from_env()
        sdk = import_sdk()

    say(
        "mirror %s (%d asset file%s)"
        % (key_prefix(prefix, version), len(entries), "" if len(entries) == 1 else "s")
    )
    announce_plan(prefix, version, entries)
    verified = verify_files(directory, entries)
    if args.dry_run:
        say(
            "dry run: %d objects would be uploaded (nothing sent)"
            % (len(verified) + 2)
        )
        return 0
    objects = build_objects(directory, prefix, version, verified, extras)
    if args.out_dir:
        out_dir = Path(args.out_dir)
        write_out_dir(out_dir, objects)
        say("wrote %d objects to %s" % (len(objects), out_dir))
        return 0
    upload_objects(sdk, credentials, objects)
    say(
        "done: %d objects uploaded to bucket %s prefix %s"
        % (len(objects), credentials.bucket, key_prefix(prefix, version))
    )
    domain = (args.domain or os.environ.get(ENV_DOMAIN, "")).strip().rstrip("/")
    if domain:
        say(
            "public manifest: %s/%smanifest.json"
            % (domain, key_prefix(prefix, version))
        )
    else:
        eprint(
            "hint: pass --domain or set %s to print the public manifest URL"
            % ENV_DOMAIN
        )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="qiniu_prebuild.py",
        description=(
            "Mirror prebuilt packages to <prefix>/<version>/ on Qiniu Kodo with "
            "SHA256SUMS and manifest.json."
        ),
    )
    parser.add_argument("--dir", required=True, help="directory containing the asset files")
    parser.add_argument(
        "--manifest",
        default="",
        help="generic prebuild.json with prefix, version and files",
    )
    parser.add_argument(
        "--prefix",
        default="",
        help="bucket key prefix, e.g. prebuild/my-plugin (required without --manifest)",
    )
    parser.add_argument(
        "--version",
        default="",
        help="version directory name (required without --manifest)",
    )
    files_group = parser.add_mutually_exclusive_group()
    files_group.add_argument(
        "--files",
        nargs="+",
        default=[],
        help="asset file names inside --dir (when no --manifest is given)",
    )
    files_group.add_argument(
        "--all",
        action="store_true",
        help="upload all direct regular files in --dir except hidden/generated files",
    )
    mode_group = parser.add_mutually_exclusive_group()
    mode_group.add_argument(
        "--dry-run",
        action="store_true",
        help="print the plan and validate local files; needs no credentials or SDK",
    )
    mode_group.add_argument(
        "--out-dir",
        default="",
        help="write the mirror layout to this local directory instead of uploading",
    )
    parser.add_argument(
        "--domain",
        default="",
        help="public CDN domain used only to print the manifest URL (or QINIU_DOMAIN)",
    )
    return parser


def main(argv: Optional[List[str]] = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return run(args)
    except PrebuildError as error:
        eprint(str(error))
        return 1
    except OSError as error:
        eprint("I/O error: %s" % error)
        return 1


if __name__ == "__main__":
    sys.exit(main())
