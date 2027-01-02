"""Shared offline fixture for the prebuild tests.

A throw-away repo root with a pinned `prebuild.json` and tiny fixture archives
(a WebASM zip, a Windows portable zip carrying a GUI exe we must NOT ship, a
Linux CLI tarball, a macOS CLI zip) inside a `file://` "release". Nothing here
touches the network or needs a credential.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SCRIPTS = REPO / "scripts"
PREPARE = SCRIPTS / "prepare_payload.py"

VERSION = "v0.23.2"
WEB_NAME = "pdfcraft-web-0.23.2.zip"
WIN_NAME = "pdfcraft-0.23.2-windows-x64-portable.zip"
LINUX_NAME = "pdfcraft-cli-0.23.2-linux-x86_64.tar.gz"
MAC_NAME = "pdfcraft-cli-0.23.2-macos-universal.zip"
WIN = "x86_64-pc-windows-msvc"
LINUX = "x86_64-unknown-linux-gnu"
MAC = "x86_64-apple-darwin"

INDEX_HTML = (
    "<!DOCTYPE html><html><head>"
    '<link rel="stylesheet" href="/assets/app.css">'
    '<script type="module" src="/assets/app.js"></script>'
    '<link rel="preload" href="./assets/font.woff2">'
    '<a href="//example.invalid/never">x</a>'
    "</head><body><div id=app></div></body></html>"
)

WEB_TOP = "pdfcraft-web-0.23.2"


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def make_zip(path: Path, members) -> Path:
    with zipfile.ZipFile(path, "w") as zf:
        for name, payload in members.items():
            zf.writestr(name, payload)
    return path


def make_targz(path: Path, members) -> Path:
    with tarfile.open(path, "w:gz") as tf:
        for name, payload in members.items():
            data = payload.encode("utf-8") if isinstance(payload, str) else payload
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = 0o755
            tf.addfile(info, io.BytesIO(data))
    return path


def default_web_members():
    return {
        "%s/index.html" % WEB_TOP: INDEX_HTML,
        "%s/assets/app.js" % WEB_TOP: "console.log('pdfcraft');",
        "%s/assets/app.css" % WEB_TOP: "body{margin:0}",
        "%s/assets/font.woff2" % WEB_TOP: b"\x00\x01font",
        "%s/nested/deep/chunk.js" % WEB_TOP: "export default 1;",
    }


def default_win_members():
    top = "pdfcraft-0.23.2-windows-x64-portable"
    return {
        "%s/pdfcraft.exe" % top: b"MZ gui binary",
        "%s/pdfcraft-cli.exe" % top: b"MZ cli binary",
        "%s/portable.txt" % top: "portable mode",
        "%s/LICENSE-MIT" % top: "MIT licence text",
    }


def default_linux_members():
    top = "pdfcraft-cli-0.23.2-linux-x86_64"
    return {
        "%s/bin/pdfcraft-cli" % top: b"\x7fELF cli binary",
        "%s/bin/pdfcraft" % top: b"\x7fELF gui binary",
    }


def default_mac_members():
    top = "pdfcraft-cli-0.23.2-macos-universal"
    return {
        "%s/pdfcraft-cli" % top: b"\xcf\xfa\xed\xfe cli binary",
        "%s/NOTICE" % top: "third party notices",
    }


class Fixture:
    """A throw-away repo root with prebuild.json + fixture archives in a fake release."""

    def __init__(
        self,
        tmpdir: str,
        web_members=None,
        win_members=None,
        linux_members=None,
        mac_members=None,
    ):
        self.tmpdir = Path(tmpdir)
        self.root = self.tmpdir / "repo"
        self.root.mkdir(parents=True)
        self.release = self.tmpdir / "release"
        self.release.mkdir(parents=True)

        self.web = make_zip(self.release / WEB_NAME, web_members or default_web_members())
        self.win = make_zip(self.release / WIN_NAME, win_members or default_win_members())
        self.linux = make_targz(self.release / LINUX_NAME, linux_members or default_linux_members())
        self.mac = make_zip(self.release / MAC_NAME, mac_members or default_mac_members())
        self.sources = {
            WEB_NAME: self.web,
            WIN_NAME: self.win,
            LINUX_NAME: self.linux,
            MAC_NAME: self.mac,
        }

        def pinned(path: Path, **extra):
            entry = {"name": path.name, "sha256": sha256_of(path), "size": path.stat().st_size}
            entry.update(extra)
            return entry

        self.prebuild = {
            "cli": [
                pinned(self.win, platforms=[WIN]),
                pinned(self.linux, platforms=[LINUX]),
                pinned(self.mac, platforms=[MAC, "aarch64-apple-darwin"]),
            ],
            "release_base": self.release.as_uri(),
            "version": VERSION,
            "web": pinned(self.web),
        }
        self.prebuild_path = self.root / "prebuild.json"
        self.prebuild_path.write_text(json.dumps(self.prebuild, indent=2), encoding="utf-8")

    # ---------------------------------------------------------------- helpers

    def env(self, extra=None):
        env = {
            key: value
            for key, value in os.environ.items()
            if key
            not in (
                "PDFCRAFT_PREBUILD_BASE",
                "PDFCRAFT_RELEASE_BASE",
                "PDFCRAFT_SKIP_PREBUILD",
                "PDFCRAFT_SECRET_API",
                "PDFCRAFT_SECRET_GROUP",
                "QINIU_ACCESS_KEY",
                "QINIU_SECRET_KEY",
                "QINIU_BUCKET",
                "QINIU_DOMAIN",
            )
        }
        env["PYTHONIOENCODING"] = "utf-8"
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        # Keep offline tests away from a developer machine's live host API.
        env["PDFCRAFT_SECRET_API"] = "http://secret.invalid"
        env["PDFCRAFT_SECRET_GROUP"] = "qiniu"
        if extra:
            env.update(extra)
        return env

    def rewrite_prebuild(self, mutate):
        record = json.loads(self.prebuild_path.read_text(encoding="utf-8"))
        mutate(record)
        self.prebuild_path.write_text(json.dumps(record, indent=2), encoding="utf-8")

    def run(self, args, extra_env=None, root=None):
        return subprocess.run(
            [sys.executable, str(PREPARE), "--root", str(root or self.root)] + list(args),
            env=self.env(extra_env),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )

    def prepare(self, platform=WIN, extra_env=None):
        return self.run(["--platform", platform], extra_env)

    def cache_dir(self):
        return self.root / ".cache" / "prebuild" / VERSION

    def stage_cache(self, names=(), root=None):
        target = (root or self.root) / ".cache" / "prebuild" / VERSION
        target.mkdir(parents=True, exist_ok=True)
        for name in names:
            (target / name).write_bytes(self.sources[name].read_bytes())
        return target

    @property
    def web_dir(self):
        return self.root / "package" / "payload" / "web"

    @property
    def bin_dir(self):
        return self.root / "package" / "payload" / "bin"

    @property
    def third_party_dir(self):
        return self.root / "package" / "payload" / "third-party" / "pdfcraft"


def temporary_directory():
    return tempfile.TemporaryDirectory()
