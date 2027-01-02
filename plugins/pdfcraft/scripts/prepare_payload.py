#!/usr/bin/env python3
"""Fetch, verify and place the upstream PdfCraft prebuild payload.

Called by `build.sh` before cargo. For the platform being built it

  1. reads `prebuild.json` (pinned upstream version, asset names, sha256, optional size),
  2. makes sure every needed asset is in `.cache/prebuild/<version>/` — the cache
     wins, else the Qiniu mirror through an **anonymous** `GET` of
     `$PDFCRAFT_PREBUILD_BASE/prebuild/pdfcraft/<version>/<asset>` (the mirror is
     public-read: no signature, no `QINIU_*` is injected anywhere), else an
     explicit, logged fallback to the GitHub release,
  3. verifies sha256 (and size when pinned) and refuses to go on when either is
     off — every mismatch is listed and nothing is placed,
  4. only then clears `package/payload/web` and the upstream CLI binary in
     `package/payload/bin` (never the plugin's own `pdfcraft(.exe)`) and lays
     down the flattened WebASM site and `package/payload/bin/pdfcraft-cli(.exe)`.

`PDFCRAFT_SKIP_PREBUILD=1` skips 2-4 entirely and writes a stand-alone placeholder
page to `package/payload/web/index.html`, so `ui.entry` still resolves in dev
builds.

Only the CLI binary is lifted out of the upstream archive: the Windows portable
zip also carries the GUI `pdfcraft.exe` and `portable.txt`, and neither belongs in
the payload. Licence / NOTICE files from the archive ship under
`package/payload/third-party/pdfcraft/`.
"""

from __future__ import annotations

import argparse
import json
import os
import posixpath
import re
import shutil
import sys
import tarfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path
from typing import Any, Dict, List, Tuple

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

# One definition of "where an asset comes from and what counts as verified"
# lives in the mirror tool; the build-time path reuses it instead of forking it.
import prebuild_mirror as pm  # noqa: E402

PREBUILD_FILE = pm.PREBUILD_FILE
ENV_SKIP = "PDFCRAFT_SKIP_PREBUILD"
ENV_PREBUILD_BASE = pm.ENV_PREBUILD_BASE
CLI_BINARY_NAMES = ("pdfcraft-cli", "pdfcraft-cli.exe")
PLUGIN_BINARY_NAMES = ("pdfcraft", "pdfcraft.exe")
WEB_DIR = Path("package") / "payload" / "web"
BIN_DIR = Path("package") / "payload" / "bin"
THIRD_PARTY_DIR = Path("package") / "payload" / "third-party" / "pdfcraft"
WEB_ENTRY = "index.html"
DEFAULT_SECRET_API = "http://127.0.0.1:8787/api/v1/call"
DEFAULT_SECRET_GROUP = "qiniu"
SECRET_RESPONSE_LIMIT = 256 * 1024

# Licence / NOTICE style attribution files that may ride along inside an archive.
ATTRIBUTION_RE = re.compile(r"^(licen[cs]e|notice|copying|third[-_ ]?party)", re.I)

# A root-absolute `src="/..."` / `href="/..."` breaks under the host's injected
# <base href="/plugin-ui/<id>/<token>/">: the site lives at payload/web root.
ATTR_REF_RE = re.compile(r'(?P<attr>\b(?:src|href)\s*=\s*)(?P<quote>["\'])(?P<value>/[^"\']*)(?P=quote)')

MINIMAL_INDEX_HTML = """<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8"/>
  <meta name="viewport" content="width=device-width, initial-scale=1"/>
  <title>PdfCraft &middot; prebuild payload missing</title>
</head>
<body>
  <h1>PdfCraft prebuild payload missing</h1>
  <p>
    WebASM 站未包含：这次构建跑了 <code>PDFCRAFT_SKIP_PREBUILD=1</code>（或 prebuild 未取到），
    所以上游 PdfCraft WebASM 站与随包的 <code>pdfcraft-cli</code> 都没有落位，
    <code>package/payload/web</code> 里只有这个提示页。
  </p>
  <p>
    请按 prebuild 构建：去掉 <code>PDFCRAFT_SKIP_PREBUILD</code> 重跑构建（或设好
    <code>PDFCRAFT_PREBUILD_BASE</code> 指向 prebuild 镜像），这里就会是完整的 PdfCraft 界面。
  </p>
</body>
</html>
"""


class PrebuildError(pm.MirrorError):
    """Something about the pinned assets, their bytes or the payload is not what we expect."""


def eprint(message: str) -> None:
    sys.stderr.write("[prepare_payload] %s\n" % message)


# --------------------------------------------------------------------------- lookups


def load_prebuild(path: Path) -> Dict[str, Any]:
    if not path.is_file():
        raise PrebuildError(
            "%s 不存在：prebuild 资产摘要还没钉（prebuild.json 是单一事实来源）" % path
        )
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise PrebuildError("%s 不是合法 JSON：%s" % (path, error)) from error


def web_entry_for(prebuild: Dict[str, Any]) -> Dict[str, Any]:
    entry = prebuild.get("web") or {}
    if not entry.get("name"):
        raise PrebuildError('prebuild.json 里没有 "web" 资产')
    return entry


def cli_entry_for(prebuild: Dict[str, Any], platform: str) -> Dict[str, Any]:
    for entry in prebuild.get("cli") or []:
        if platform in (entry.get("platforms") or []):
            return entry
    known = sorted(p for entry in prebuild.get("cli") or [] for p in entry.get("platforms") or [])
    raise PrebuildError(
        "prebuild.json 里没有平台 %s 的 CLI 资产（已钉的平台：%s）；"
        "要支持它就先把资产加进 prebuild.json 的 \"cli\"" % (platform, ", ".join(known) or "无")
    )


def cli_binary_name(platform: str, entry: Dict[str, Any]) -> str:
    if entry.get("binary"):
        return entry["binary"]
    return "pdfcraft-cli.exe" if "windows" in platform else "pdfcraft-cli"


# --------------------------------------------------------------------------- verify


def verify_asset(path: Path, entry: Dict[str, Any]) -> List[str]:
    """Check the bytes against what prebuild.json pins; return the problems found.

    `sha256` is required: it is what the upstream SHA256SUMS.txt publishes.
    `size` is optional; when it is pinned it is checked too.
    """
    name = entry["name"]
    problems: List[str] = []
    expected_sha = entry.get("sha256")
    if not expected_sha:
        return [
            "prebuild.json 没有给 %s 钉 sha256：先把它钉进 prebuild.json（或跑 "
            "`python scripts/prebuild_mirror.py manifest --pin`）再构建" % name
        ]
    actual_sha = pm.sha256_of(path)
    if actual_sha != expected_sha:
        problems.append(
            "sha256 不符 %s：prebuild.json 钉的是 %s，实际文件是 %s（%s）"
            % (name, expected_sha, actual_sha, path)
        )
    expected_size = entry.get("size")
    if expected_size is not None:
        actual_size = path.stat().st_size
        if actual_size != expected_size:
            problems.append(
                "size 不符 %s：prebuild.json 钉的是 %s，实际文件是 %s 字节（%s）"
                % (name, expected_size, actual_size, path)
            )
    return problems


def obtain_and_verify(
    root: Path,
    prebuild: Dict[str, Any],
    entries: List[Dict[str, Any]],
    env: Dict[str, str],
    log,
) -> Dict[str, Path]:
    """Fetch every entry (cache → mirror → release) and verify it.

    Nothing is placed on disk by this function; a single mismatch raises with
    every problem listed so the build never ships unverified bytes.
    """
    problems: List[str] = []
    sources: Dict[str, Path] = {}
    for entry in entries:
        name = entry["name"]
        path = pm.obtain_asset(name, root, prebuild, env, log)
        entry_problems = verify_asset(path, entry)
        if entry_problems:
            problems.extend(entry_problems)
            continue
        sources[name] = path
        size = path.stat().st_size
        pinned_size = entry.get("size")
        log(
            "prebuild verified %s (%d bytes%s, sha256 %s…)"
            % (
                name,
                size,
                "" if pinned_size is not None else "，prebuild.json 未钉 size，只校了 sha256",
                entry["sha256"][:12],
            )
        )
    if problems:
        raise PrebuildError(
            "prebuild 校验失败，既不落位也不出包：\n  - " + "\n  - ".join(problems)
        )
    return sources


# ----------------------------------------------------------------------- payload layout


def clear_payload(root: Path, log=eprint) -> None:
    """Drop the previous web tree, the upstream CLI binaries and their attribution copy.

    Only upstream placements are touched: the plugin's own backend binary
    `payload/bin/pdfcraft(.exe)` is never removed.

    `payload/third-party/pdfcraft` is cleared too: it is unpacked fresh from the
    archive being built, so leaving the previous platform's licence/NOTICE copies
    behind would ship files from an archive this build never used (e.g. a
    `LICENSE-document.txt` from the Windows portable zip inside a Linux .spk).
    """
    web_dir = root / WEB_DIR
    if web_dir.exists():
        shutil.rmtree(web_dir)
    web_dir.mkdir(parents=True, exist_ok=True)
    bin_dir = root / BIN_DIR
    for name in CLI_BINARY_NAMES:
        candidate = bin_dir / name
        if candidate.exists():
            candidate.unlink()
            log("prebuild cleared previous upstream CLI %s" % (BIN_DIR / name).as_posix())
    third_party = root / THIRD_PARTY_DIR
    if third_party.exists():
        shutil.rmtree(third_party)
        log("prebuild cleared previous attribution %s" % THIRD_PARTY_DIR.as_posix())
    keep = [name for name in PLUGIN_BINARY_NAMES if (bin_dir / name).exists()]
    if keep:
        log("prebuild kept the plugin binary %s" % ", ".join((BIN_DIR / n).as_posix() for n in keep))


def shared_top_dir(names) -> str:
    """The single leading directory every member shares, or "" when there is none."""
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
        raise PrebuildError("拒绝解压可疑的归档成员 %r" % relative)
    return dest_dir.joinpath(*[part for part in relative.split("/") if part not in ("", ".")])


def extract_web(archive: Path, web_dir: Path, log=eprint) -> List[Path]:
    """Flatten the web zip's single top directory onto the payload web root."""
    web_dir.mkdir(parents=True, exist_ok=True)
    written: List[Path] = []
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
        raise PrebuildError("%s 里没有任何可落位的文件" % archive.name)
    log(
        "prebuild flattened %d web member(s) from %s%s to %s"
        % (
            len(written),
            archive.name,
            (" (dropped the shared top directory %s)" % prefix.strip("/")) if prefix else "",
            WEB_DIR.as_posix(),
        )
    )
    return written


def normalize_index_html(web_dir: Path, log=eprint) -> List[str]:
    """Rewrite root-absolute asset references so the site works under a base href."""
    index = web_dir / WEB_ENTRY
    if not index.is_file():
        return []
    html = index.read_text(encoding="utf-8")
    fixes: List[str] = []

    def repl(match):
        value = match.group("value")
        if value.startswith("//"):
            return match.group(0)
        fixes.append(value)
        return "%s%s.%s%s" % (
            match.group("attr"),
            match.group("quote"),
            value,
            match.group("quote"),
        )

    rewritten = ATTR_REF_RE.sub(repl, html)
    if fixes:
        index.write_text(rewritten, encoding="utf-8")
        log(
            "index.html: rewrote %d root-absolute asset reference(s) to relative (%s) "
            "so the page works under the host's base href" % (len(fixes), ", ".join(fixes))
        )
    return fixes


def require_web_entry(web_dir: Path) -> Path:
    """`ui.entry` must resolve: `payload/web/index.html` has to exist after flattening."""
    index = web_dir / WEB_ENTRY
    if not index.is_file():
        raise PrebuildError(
            "摊平后的 %s 里没有 %s：manifest 的 ui.entry 会 404，"
            "web 资产里必须有根入口 %s" % (WEB_DIR.as_posix(), WEB_ENTRY, WEB_ENTRY)
        )
    return index


class _RejectRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):  # noqa: D401
        raise urllib.error.HTTPError(req.full_url, code, "redirect not allowed", headers, fp)


def secret_mirror_base(env: Dict[str, str], log=eprint):
    """Resolve the public Qiniu mirror base from the host secret group.

    Only the domain is used for anonymous build downloads; ak/sk never leave
    this function and are never logged. The API is restricted to loopback so a
    repo-supplied env value cannot make the build post to a remote endpoint.
    """
    api = (env.get("PDFCRAFT_SECRET_API") or DEFAULT_SECRET_API).strip()
    group = (env.get("PDFCRAFT_SECRET_GROUP") or DEFAULT_SECRET_GROUP).strip()
    if not group:
        return None
    parsed = urllib.parse.urlparse(api)
    if parsed.scheme not in ("http", "https") or parsed.hostname not in (
        "127.0.0.1",
        "localhost",
        "::1",
    ):
        log("PDFCRAFT_SECRET_API is not a loopback endpoint: skipping host secret lookup")
        return None
    request = urllib.request.Request(
        api,
        data=json.dumps({"name": "secret.get", "arguments": {"id": group}}).encode("utf-8"),
        headers={"Content-Type": "application/json", "X-Svcd-Csrf": "1"},
        method="POST",
    )
    opener = urllib.request.build_opener(
        urllib.request.ProxyHandler({}), _RejectRedirects()
    )
    try:
        with opener.open(request, timeout=5) as response:
            if response.status != 200:
                raise RuntimeError("secret API returned non-200")
            raw = response.read(SECRET_RESPONSE_LIMIT + 1)
        if len(raw) > SECRET_RESPONSE_LIMIT:
            raise RuntimeError("secret API response too large")
        payload = json.loads(raw.decode("utf-8"))
    except Exception:
        log("host secret lookup for the qiniu mirror domain failed; not retrying")
        return None
    items = payload.get("items") if isinstance(payload, dict) else None
    if not isinstance(items, dict):
        items = payload if isinstance(payload, dict) else {}
    domain = items.get("domain")
    if not isinstance(domain, str) or not domain.strip():
        log("host secret group has no qiniu domain; not retrying")
        return None
    domain = domain.strip()
    if "://" in domain:
        scheme, rest = domain.split("://", 1)
        if scheme not in ("http", "https") or not rest:
            log("host secret qiniu domain has an unsupported scheme; not retrying")
            return None
        return f"{scheme}://{rest}".rstrip("/")
    return f"http://{domain.lstrip('/')}".rstrip("/")


def is_attribution(name: str) -> bool:
    return bool(ATTRIBUTION_RE.match(posixpath.basename(name)))


def extract_cli(
    archive: Path,
    binary: str,
    bin_dir: Path,
    third_party_dir: Path,
    log=eprint,
) -> Tuple[Path, List[Path]]:
    """Lift just the CLI binary (plus licence/NOTICE files) out of the upstream archive.

    Everything else in the archive — notably the Windows GUI `pdfcraft.exe` and
    `portable.txt` from the portable zip — stays behind and is reported.
    """
    name = archive.name
    lower = name.lower()
    attribution_dest = third_party_dir
    placed: List[Path] = []
    attribution: List[Path] = []
    skipped: List[str] = []

    def handle(member_name: str, open_member) -> None:
        base = posixpath.basename(member_name)
        if base == binary:
            bin_dir.mkdir(parents=True, exist_ok=True)
            target = bin_dir / binary
            with open_member() as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out, 1 << 20)
            os.chmod(target, 0o755)
            placed.append(target)
            log("prebuild placed %s <- %s:%s" % ((BIN_DIR / binary).as_posix(), name, member_name))
            return
        if is_attribution(member_name):
            attribution_dest.mkdir(parents=True, exist_ok=True)
            target = attribution_dest / base
            with open_member() as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out, 1 << 20)
            attribution.append(target)
            log("prebuild placed attribution %s <- %s:%s" % (target.as_posix(), name, member_name))
            return
        skipped.append(member_name)

    if lower.endswith(".zip"):
        with zipfile.ZipFile(archive) as zf:
            for member in zf.infolist():
                if member.is_dir():
                    continue
                handle(member.filename, lambda m=member: zf.open(m))
    elif lower.endswith(".tar.gz") or lower.endswith(".tgz"):
        with tarfile.open(archive, "r:gz") as tf:
            for member in tf.getmembers():
                if not member.isfile():
                    continue
                handle(member.name, lambda m=member: tf.extractfile(m))
    else:
        raise PrebuildError(
            "不支持的 CLI 归档类型 %s（期望 .zip / .tar.gz / .tgz）" % name
        )

    if not placed:
        raise PrebuildError("%s 里没有 %s 这个成员：取不到上游 CLI" % (name, binary))
    if skipped:
        log("prebuild skipped %d member(s) from %s: %s" % (len(skipped), name, ", ".join(sorted(skipped))))
    return placed[0], attribution


def write_minimal_index(web_dir: Path, log=eprint) -> Path:
    web_dir.mkdir(parents=True, exist_ok=True)
    index = web_dir / WEB_ENTRY
    index.write_text(MINIMAL_INDEX_HTML, encoding="utf-8")
    log(
        "%s=1: wrote placeholder %s (WebASM 站未包含，请按 prebuild 构建)"
        % (ENV_SKIP, index.as_posix())
    )
    return index


# --------------------------------------------------------------------------- the modes


def prepare(root: Path, platform: str, prebuild: Dict[str, Any], env: Dict[str, str], log=eprint) -> int:
    web_entry = web_entry_for(prebuild)
    cli_entry = cli_entry_for(prebuild, platform)
    binary = cli_binary_name(platform, cli_entry)

    # Verify first: on any mismatch nothing on disk changes and no build happens.
    sources = obtain_and_verify(root, prebuild, [web_entry, cli_entry], env, log)

    clear_payload(root, log)
    web_dir = root / WEB_DIR
    extract_web(sources[web_entry["name"]], web_dir, log)
    normalize_index_html(web_dir, log)
    index = require_web_entry(web_dir)
    extract_cli(sources[cli_entry["name"]], binary, root / BIN_DIR, root / THIRD_PARTY_DIR, log)
    log(
        "prebuild ready for %s: %s/%s + %s/%s"
        % (
            platform,
            WEB_DIR.as_posix(),
            index.name,
            BIN_DIR.as_posix(),
            binary,
        )
    )
    return 0


def skip(root: Path, log=eprint) -> int:
    log("%s=1: skipping the prebuild payload, Rust bridge only" % ENV_SKIP)
    clear_payload(root, log)
    write_minimal_index(root / WEB_DIR, log)
    return 0


# ------------------------------------------------------------------------------- main


def main(argv=None, env=None, log=None) -> int:
    root_default = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description="Fetch, verify and place the PdfCraft prebuild payload")
    parser.add_argument("--root", default=str(root_default), help="repository root (default: this repo)")
    parser.add_argument("--platform", default="", help="cargo target triple being built")
    parser.add_argument("--prebuild", default="", help="path to prebuild.json (default: <root>/prebuild.json)")
    args = parser.parse_args(argv)

    env = os.environ if env is None else env
    if log is None:
        log = eprint
    if (
        env.get(ENV_SKIP) != "1"
        and not (env.get(ENV_PREBUILD_BASE) or "").strip()
    ):
        base = secret_mirror_base(env, log)
        if base:
            env = dict(env)
            env[ENV_PREBUILD_BASE] = base
            log(
                "PDFCRAFT_PREBUILD_BASE is not set: using the qiniu domain "
                "from the host secret group"
            )
    root = Path(args.root).resolve()
    prebuild_path = Path(args.prebuild) if args.prebuild else root / PREBUILD_FILE

    try:
        if env.get(ENV_SKIP) == "1":
            return skip(root, log)
        platform = args.platform
        if not platform:
            raise PrebuildError("--platform 是必需的（build.sh 传 cargo target triple）")
        prebuild = load_prebuild(prebuild_path)
        return prepare(root, platform, prebuild, env, log)
    except pm.MirrorError as error:
        # PrebuildError 与取件/下载抛的 MirrorError 都要落成可读的一行，不留 traceback
        log("error: %s" % error)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
