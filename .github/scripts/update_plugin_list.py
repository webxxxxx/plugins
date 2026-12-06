#!/usr/bin/env python3
"""Generate docs/plugins.md (docs), docs/index.json (data) and docs/core.json (the
core-package subset) from the latest stable GitHub release assets, enriched with
the plugin's own manifest.

The page lists the newest .spk for every plugin/platform/device triple. A
per-plugin release therefore only replaces that plugin's rows, while other
plugins keep their current build.

The JSON file is what the store component reads: the same rows plus the display name,
summary, author, project page, long-description URL, license and icon that the
manifest declares. The Markdown table stays the human/back-compat view and keeps
its five columns.

`docs/core.json` is the same document with only the rows whose `kind` is
`core`: the host-managed packages get a list of their own without changing the
install flow, which keeps reading `index.json` (that one still carries every
row).

Metadata only comes from a source manifest whose version matches the released
row. When it does not (the source has moved on, or the row is older than the
checkout) the previous JSON row is carried forward; a row with neither simply
has fewer fields, and the store degrades to name/version/platform/size.
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path
from urllib.parse import quote

ASSET_RE = re.compile(
    r"^(?P<plugin>.+?)-(?P<version>\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)-"
    r"(?P<platform>(?:x86_64|aarch64|armv7|i686|universal2)-"
    r"(?:unknown-linux-(?:gnu|musl(?:eabihf)?)|apple-darwin|pc-windows-(?:msvc|gnu)))"
    r"(?:-(?P<device>[a-z0-9][a-z0-9._-]*))?\.spk$"
)

# One vendor today. The shape is the one a multi-vendor registry will use, so
# the store code does not need a second contract later.
PUBLISHER = {
    "vendorId": "webxxxxx",
    "name": "webxxxxx",
    "url": "https://github.com/webxxxxx",
    "keyId": "signing",
}

# The store renders a small list icon, not a wallpaper. The host's own ceiling
# (1 MiB) is about desktop icon sets; a catalog icon above this is a mistake.
MAX_ICON_BYTES = 256 * 1024

# The console's 更新日志 section reads this file, never the GitHub API: a user
# behind a blocked github.com and the Qiniu/Gitee mirrors must read the same
# text (#448). Five versions and 4 KiB of notes keep the file small; older
# entries live in the releases page.
CHANGELOG_KEEP = 5
CHANGELOG_NOTES_LIMIT = 4096
PLUGIN_TAG_RE = re.compile(
    r"^(?P<plugin>[a-z0-9][a-z0-9-]*)-v(?P<version>\d+\.\d+\.\d+)$"
)
# svcd's own releases are `v<version>` and belong to the whole repository, so
# the core changelog has no path filter. It keeps more versions than a plugin:
# the check-update dialog shows everything between the installed and the latest
# version, and the daemon releases far more often than a plugin.
CORE_TAG_RE = re.compile(r"^v(?P<version>\d+\.\d+\.\d+)$")
CORE_CHANGELOG_KEEP = 20
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"

# The core-package catalog sits next to the full one and has the same document
# shape; only its `packages` are filtered to `kind == "core"`.
CORE_CATALOG_NAME = "core.json"

# 展示分类的形态（决定在 plugin-manager 仓：#513 / ADR-0048）。目录只携带
# 消费者能用来筛选的值；`builtin` 是宿主保留值，作者声明它不算数。
CATEGORY_RE = re.compile(r"^[a-z][a-z0-9-]{0,31}$")


def api_get(url: str, token: str | None) -> object:
    headers = {
        "Accept": "application/vnd.github+json",
        "User-Agent": "plugin-list-updater",
    }
    if token:
        headers["Authorization"] = f"Bearer {token}"
    request = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)
    except urllib.error.HTTPError as exc:
        body = exc.read().decode("utf-8", "replace")
        raise SystemExit(f"GitHub API {exc.code} for {url}: {body}") from exc
    except urllib.error.URLError as exc:
        raise SystemExit(f"could not reach GitHub API: {exc}") from exc


def iter_releases(repo: str, token: str | None):
    page = 1
    while True:
        url = f"https://api.github.com/repos/{repo}/releases?per_page=100&page={page}"
        batch = api_get(url, token)
        if not isinstance(batch, list):
            raise SystemExit(f"unexpected GitHub API response for {url}")
        yield from batch
        if len(batch) < 100:
            return
        page += 1


def parse_asset(name: str) -> dict[str, str] | None:
    match = ASSET_RE.match(name)
    return match.groupdict() if match else None


def human_size(size: int) -> str:
    return f"{size / (1024 * 1024):.1f} MiB"


def row_key(row: dict[str, object]) -> tuple[str, str, str, str]:
    return (
        str(row.get("plugin") or ""),
        str(row.get("version") or ""),
        str(row.get("platform") or ""),
        str(row.get("device") or ""),
    )


def load_sources(root: Path) -> dict[str, dict[str, object]]:
    """`manifest.id` -> {manifest, package} for every plugin in this checkout.

    A directory without `package/manifest.json` is not a plugin (templates and
    samples are outside `plugins/`). Duplicate ids are a repository error, but
    the catalog must still be generated: keep the first and warn.
    """
    sources: dict[str, dict[str, object]] = {}
    plugins = root / "plugins"
    if not plugins.is_dir():
        print(f"warning: no plugins directory under {root}", file=sys.stderr)
        return sources
    for entry in sorted(plugins.iterdir()):
        package = entry / "package"
        manifest_path = package / "manifest.json"
        if not manifest_path.is_file():
            continue
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            print(f"warning: cannot read {manifest_path}: {error}", file=sys.stderr)
            continue
        if not isinstance(manifest, dict):
            print(f"warning: {manifest_path} is not a JSON object", file=sys.stderr)
            continue
        plugin_id = str(manifest.get("id") or entry.name)
        if plugin_id in sources:
            print(
                f"warning: duplicate plugin id {plugin_id} (keeping {entry.name})",
                file=sys.stderr,
            )
            continue
        sources[plugin_id] = {
            "manifest": manifest,
            "package": package,
            "kind": build_kind(entry),
        }
    return sources


# The catalog kind a package carries. The release CI's `CORE_LIST` names the
# system components (`mcp,store,...`) and also writes the manifest's `kind`; the
# host routes on that field, so when the variable is set it is authoritative for
# both. Without it (a local regeneration) the packaging descriptor answers.
KINDS = ("plugin", "core")
DEFAULT_KIND = "plugin"
CORE_LIST_ENV = "CORE_LIST"


def core_ids() -> set[str] | None:
    """The ids `CORE_LIST` marks as system components; `None` when unset."""
    raw = os.environ.get(CORE_LIST_ENV)
    if raw is None:
        return None
    return {item for item in raw.replace(",", " ").split() if item}


def build_kind(directory: Path) -> str:
    """`plugins/<id>/build.json`'s `kind`, defaulting to a plugin.

    A set `CORE_LIST` overrides the descriptor: the release signs those packages
    as `kind: core`, and the catalog has to agree with the signed manifests.
    """
    claimed = core_ids()
    if claimed is not None:
        return "core" if directory.name in claimed else DEFAULT_KIND
    path = directory / "build.json"
    if not path.is_file():
        return DEFAULT_KIND
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        print(f"warning: cannot read {path}: {error}", file=sys.stderr)
        return DEFAULT_KIND
    kind = document.get("kind") if isinstance(document, dict) else None
    if kind is None:
        return DEFAULT_KIND
    if kind not in KINDS:
        print(
            f"warning: {path}: kind must be one of {KINDS}, got {kind!r}; using {DEFAULT_KIND}",
            file=sys.stderr,
        )
        return DEFAULT_KIND
    return str(kind)


def load_previous(path: Path) -> dict[tuple[str, str, str, str], dict[str, object]]:
    """The previous catalog, keyed by identity, for rows this run cannot enrich."""
    if not path.is_file():
        return {}
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        print(f"warning: ignoring unreadable {path}: {error}", file=sys.stderr)
        return {}
    rows = document.get("packages") if isinstance(document, dict) else None
    if not isinstance(rows, list):
        return {}
    previous: dict[tuple[str, str, str, str], dict[str, object]] = {}
    for row in rows:
        if isinstance(row, dict):
            previous[row_key(row)] = row
    return previous


def url_field(manifest: dict[str, object], name: str, *, https_only: bool = False) -> str | None:
    value = manifest.get(name)
    if not isinstance(value, str):
        return None
    value = value.strip()
    if not value or len(value) > 2048 or any(character.isspace() for character in value):
        return None
    schemes = ("https://",) if https_only else ("https://", "http://")
    if not value.startswith(schemes):
        return None
    host = value.split("://", 1)[1].split("/", 1)[0].split("?", 1)[0]
    return value if host and "@" not in host else None


def ui_surface(manifest: dict[str, object]) -> bool:
    """A declared GUI surface; ``headerless`` is a UI object but not a page."""
    ui = manifest.get("ui")
    return isinstance(ui, dict) and ui.get("type") != "headerless"


def category_field(manifest: dict[str, object]) -> str | None:
    """The author's display category, or None when absent or unusable.

    The host validates the same slug shape; the catalog carries only what a
    consumer can filter on, so an invalid value is warned about and dropped
    (the store then shows ``other``) — never repaired into something else.
    """
    value = manifest.get("category")
    if value is None:
        return None
    if isinstance(value, str) and CATEGORY_RE.fullmatch(value) and value != "builtin":
        return value
    print(
        f"warning: {manifest.get('id')}: ignoring invalid category {value!r}",
        file=sys.stderr,
    )
    return None


def author_field(manifest: dict[str, object]) -> dict[str, str] | None:
    author = manifest.get("author")
    if not isinstance(author, dict):
        return None
    name = author.get("name")
    if not isinstance(name, str):
        return None
    name = name.strip()
    if not name or len(name) > 128 or any(ord(character) < 32 or ord(character) == 127 for character in name):
        return None
    entry = {"name": name}
    url = author.get("url")
    if isinstance(url, str):
        checked = url_field({"url": url}, "url")
        if checked:
            entry["url"] = checked
    return entry


def icon_for(
    package: Path, manifest: dict[str, object], icons_dir: Path, plugin: str
) -> str | None:
    """Copy the package's icon into `docs/icons/` under a content hash.

    PNG is preferred because every desktop shell can read it; an SVG is the
    fallback for web-only storefronts (the store displays both). The catalog
    carries a path relative to itself, so the same JSON works from
    raw.githubusercontent, jsDelivr and a mirror that keeps the same layout.
    """
    icons = manifest.get("icons")
    if not isinstance(icons, dict):
        return None
    chosen = None
    for fmt in ("png", "svg"):
        candidate = icons.get(fmt)
        if isinstance(candidate, str) and candidate:
            chosen = (fmt, candidate)
            break
    if chosen is None:
        return None
    fmt, relative = chosen
    source = package / relative
    try:
        source.resolve().relative_to(package.resolve())
    except (OSError, ValueError):
        print(f"warning: {plugin}: icon path escapes the package: {relative}", file=sys.stderr)
        return None
    try:
        data = source.read_bytes()
    except OSError as error:
        print(f"warning: {plugin}: cannot read icon {source}: {error}", file=sys.stderr)
        return None
    if len(data) > MAX_ICON_BYTES:
        print(
            f"warning: {plugin}: icon {source} is {len(data)} bytes; skipping",
            file=sys.stderr,
        )
        return None
    if fmt == "png" and not data.startswith(PNG_MAGIC):
        print(f"warning: {plugin}: icon {source} is not a PNG; skipping", file=sys.stderr)
        return None
    if fmt == "svg" and not data.lstrip().startswith((b"<svg", b"<?xml")):
        print(f"warning: {plugin}: icon {source} is not an SVG; skipping", file=sys.stderr)
        return None
    if fmt == "svg":
        # Git normalises text files to LF on checkout/commit. Hashing the
        # CRLF bytes a Windows checkout just read names the copy after bytes
        # that will never be stored, and the next Linux run writes a second
        # file for the same icon. Normalise before hashing *and* writing so the
        # content-addressed name is the same on every platform.
        data = data.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
    digest = hashlib.sha256(data).hexdigest()[:8]
    name = f"{plugin}-{digest}.{fmt}"
    icons_dir.mkdir(parents=True, exist_ok=True)
    target = icons_dir / name
    if not target.is_file():
        target.write_bytes(data)
    return f"icons/{name}"


def metadata_for(
    row: dict[str, object],
    sources: dict[str, dict[str, object]],
    previous: dict[tuple[str, str, str, str], dict[str, object]],
    icons_dir: Path,
) -> dict[str, object]:
    """The display fields for one release row.

    Prefer the source manifest when its version is the released one: that is
    the exact manifest the package was built from. Otherwise carry the previous
    catalog's values forward; never borrow a newer version's description for an
    older row.
    """
    source = sources.get(str(row["plugin"]))
    if source is not None:
        manifest = source["manifest"]
        if str(manifest.get("version")) == str(row["version"]):
            package = source["package"]
            assert isinstance(package, Path)
            fields: dict[str, object] = {
                "id": str(manifest.get("id") or row["plugin"]),
                "name": str(manifest.get("name") or row["plugin"]),
                "desc": str(manifest.get("desc") or ""),
                # Whether the package declares a browser/GUI surface. The store
                # uses it to pick its default icon; it is not a security fact.
                "ui": ui_surface(manifest),
            }
            category = category_field(manifest)
            if category:
                fields["category"] = category
            author = author_field(manifest)
            if author:
                fields["author"] = author
            homepage = url_field(manifest, "homepage")
            if homepage:
                fields["homepage"] = homepage
            detail = url_field(manifest, "detailUrl", https_only=True)
            if detail:
                fields["detailUrl"] = detail
            license_name = manifest.get("license")
            if isinstance(license_name, str) and 0 < len(license_name.strip()) <= 64:
                fields["license"] = license_name.strip()
            icon = icon_for(package, manifest, icons_dir, str(row["plugin"]))
            if icon:
                fields["icon"] = icon
            return fields

    carried = previous.get(row_key(row), {})
    fields = {}
    for name in (
        "id",
        "name",
        "desc",
        "ui",
        "category",
        "author",
        "homepage",
        "detailUrl",
        "license",
        "icon",
    ):
        if name in carried:
            fields[name] = carried[name]
    return fields


def enrich_rows(
    rows: list[dict[str, object]],
    sources: dict[str, dict[str, object]],
    previous: dict[tuple[str, str, str, str], dict[str, object]],
    icons_dir: Path,
) -> list[dict[str, object]]:
    enriched: list[dict[str, object]] = []
    for row in rows:
        item = {
            "plugin": row["plugin"],
            "version": row["version"],
            "platform": row["platform"],
            "device": row.get("device") or None,
            "file": row["file"],
            "size": row["size"],
            "url": row["url"],
            "released": row.get("published_at") or None,
        }
        item.update(metadata_for(row, sources, previous, icons_dir))
        # UI presence is a package-shape fact, not a version detail: a row whose
        # release is older than the checkout still gets the right default icon.
        source = sources.get(str(row["plugin"]))
        if "ui" not in item:
            if source is not None:
                item["ui"] = isinstance(source["manifest"].get("ui"), dict)
        # `kind` is a package-level fact too: the checkout answers it, and a
        # plugin no longer in the tree keeps the previous catalog's answer.
        if source is not None:
            item["kind"] = source["kind"]
        else:
            item.setdefault("kind", DEFAULT_KIND)
        item["publisher"] = PUBLISHER
        enriched.append(item)
    enriched.sort(
        key=lambda item: (
            str(item["plugin"]),
            str(item["platform"]),
            str(item.get("device") or ""),
        )
    )
    prune_icons(icons_dir, enriched)
    return enriched


def prune_icons(icons_dir: Path, rows: list[dict[str, object]]) -> list[str]:
    """Delete catalog icons no row references.

    Icons are content-addressed, so changing an icon writes a new file and
    leaves the old one behind; without this every icon edit would keep both in
    `docs/icons` (and the Qiniu mirror) forever. Only this directory is
    touched, and only png/svg/webp files.
    """
    if not icons_dir.is_dir():
        return []
    keep = {
        Path(str(row["icon"])).name
        for row in rows
        if isinstance(row.get("icon"), str)
    }
    removed: list[str] = []
    for path in sorted(icons_dir.iterdir()):
        if (
            path.is_file()
            and path.suffix.lower() in (".png", ".svg", ".webp")
            and path.name not in keep
        ):
            path.unlink()
            removed.append(path.name)
    if removed:
        print(
            f"removed {len(removed)} unreferenced icon(s): {', '.join(removed)}",
            file=sys.stderr,
        )
    return removed


def version_key(entry: dict[str, object]) -> tuple[int, ...]:
    return tuple(int(part) for part in str(entry["version"]).split("."))


# `gh release create --generate-notes` only writes a compare link when the tag
# has no pull requests, which is exactly how these plugins are released. Notes
# of that shape are worse than none: the changelog section then points at a URL
# a blocked reader cannot open. The compare endpoint turns them into one bullet
# per commit instead (#448).
COMPARE_LINK_RE = re.compile(r"^\**Full Changelog\**\s*:?\s*\S*compare\S*\s*$")
# Catalog and version-bump commits say nothing a reader of the changelog wants;
# the compare range between two plugin tags is full of them. The generated
# changelog file sits inside each plugin's directory, so the commit that writes
# it also lands in every plugin's path-filtered history — filter that scope too.
NOTE_NOISE_RE = re.compile(
    r"^(?:docs: update plugin list|chore\(release\):|Update plugin list"
    r"|(?:feat|fix|refactor|docs|test|chore)\((?:catalog|release)\):"
    r"|Merge remote-tracking branch|Merge branch|Merge pull request)"
)


def notes_are_useful(notes: str) -> bool:
    for line in notes.splitlines():
        stripped = line.strip()
        if stripped and not COMPARE_LINK_RE.match(stripped):
            return True
    return False


def notes_are_generated(notes: str) -> bool:
    """A `--generate-notes` body always carries a compare link.

    It may also list pull requests, but those are repository-wide: the range
    starts at the previous release *of any plugin*. Such a body cannot describe
    one plugin, so it is rebuilt from that plugin's own commits.
    """
    return any(
        COMPARE_LINK_RE.match(line.strip())
        for line in notes.splitlines()
        if line.strip()
    )


def commit_subject(commit: object) -> str:
    message = str(((commit or {}).get("commit") or {}).get("message") or "")
    return message.splitlines()[0].strip() if message else ""


def path_commits(
    repo: str, ref: str, path: str, token: str | None, fetch
) -> dict[str, str]:
    """`sha -> subject` for commits reachable from `ref` that touched `path`.

    Two snapshots — the tag and the previous release of the same plugin — are
    subtracted into exactly the commits this release brought. A single compare
    cannot do that: its range starts at the previous release of the whole
    repository, which may belong to another plugin.
    """
    subjects: dict[str, str] = {}
    page = 1
    while True:
        url = (
            f"https://api.github.com/repos/{repo}/commits"
            f"?sha={quote(ref, safe='')}&path={quote(path, safe='')}"
            f"&per_page=100&page={page}"
        )
        batch = fetch(url, token)
        if not isinstance(batch, list):
            break
        for commit in batch:
            sha = str((commit or {}).get("sha") or "")
            if sha:
                subjects[sha] = commit_subject(commit)
        if len(batch) < 100:
            break
        page += 1
    return subjects


def compare_commits(
    repo: str, previous: str, tag: str, token: str | None, fetch
) -> list[str]:
    """Every subject in `previous...tag`; svcd's range is its own repository."""
    url = (
        f"https://api.github.com/repos/{repo}/compare/"
        f"{quote(previous, safe='')}...{quote(tag, safe='')}"
    )
    document = fetch(url, token)
    commits = document.get("commits") if isinstance(document, dict) else None
    return [commit_subject(commit) for commit in commits or []]


def commit_note(
    repo: str,
    previous: str,
    tag: str,
    path: str | None,
    token: str | None,
    fetch,
) -> str:
    """Bullets for what one release brought, filtered to `path` when given."""
    if path is None:
        subjects = compare_commits(repo, previous, tag, token, fetch)
    else:
        current = path_commits(repo, tag, path, token, fetch)
        before = path_commits(repo, previous, path, token, fetch) if previous else {}
        subjects = [subject for sha, subject in current.items() if sha not in before]
    lines: list[str] = []
    for subject in subjects:
        if not subject or NOTE_NOISE_RE.match(subject):
            continue
        line = f"- {subject}"
        if line not in lines:
            lines.append(line)
    return "\n".join(lines[:40])


def collect_changelog(releases) -> dict[str, list[dict[str, object]]]:
    """Stable per-plugin release notes, newest version first.

    Only tags shaped `<plugin>-v<version>` carry a plugin's story; the
    repository-wide `v<version>` bundles the toolchain and has no plugin page.
    Prereleases and drafts are skipped: they are not what the catalog offers.
    """
    by_plugin: dict[str, list[dict[str, object]]] = {}
    for release in releases:
        if release.get("draft") or release.get("prerelease"):
            continue
        tag = str(release.get("tag_name") or "")
        matched = PLUGIN_TAG_RE.match(tag)
        if matched is None:
            continue
        notes = str(release.get("body") or "").strip()
        by_plugin.setdefault(matched.group("plugin"), []).append(
            {
                "version": matched.group("version"),
                "released": str(release.get("published_at") or ""),
                "notes": notes,
                "tag": tag,
            }
        )
    for entries in by_plugin.values():
        entries.sort(key=version_key, reverse=True)
        # The entry that follows is the previous release of this plugin: it is
        # what the compare call diffs against, even when it falls outside the
        # window this file keeps.
        for index, entry in enumerate(entries):
            entry["previous_tag"] = entries[index + 1]["tag"] if index + 1 < len(entries) else ""
        del entries[CHANGELOG_KEEP:]
    return by_plugin


def fill_compare_notes(by_plugin: dict[str, list[dict[str, object]]], repo: str, token: str | None, fetch=None) -> None:
    """Replace generated notes with commits that touched this plugin's directory."""
    fetch = fetch or api_get
    for plugin, entries in by_plugin.items():
        path = f"plugins/{plugin}"
        for entry in entries:
            notes = str(entry.get("notes") or "")
            if notes_are_useful(notes) and not notes_are_generated(notes):
                continue
            previous = str(entry.get("previous_tag") or "")
            if not previous:
                continue
            bullets = commit_note(repo, previous, str(entry["tag"]), path, token, fetch)
            if bullets:
                entry["notes"] = bullets


def collect_core_changelog(releases) -> list[dict[str, object]]:
    """svcd's stable releases, newest first, as the same document shape.

    The core repository has one release line (`v<version>`), and its commits all
    belong to the daemon, so the notes need no path filter — only the same
    generated-body rebuild and noise filtering the plugin files get.
    """
    entries: list[dict[str, object]] = []
    for release in releases:
        if release.get("draft") or release.get("prerelease"):
            continue
        tag = str(release.get("tag_name") or "")
        matched = CORE_TAG_RE.match(tag)
        if matched is None:
            continue
        entries.append(
            {
                "version": matched.group("version"),
                "released": str(release.get("published_at") or ""),
                "notes": str(release.get("body") or "").strip(),
                "tag": tag,
            }
        )
    entries.sort(key=version_key, reverse=True)
    for index, entry in enumerate(entries):
        # The next entry is the previous daemon release: the compare range the
        # notes are rebuilt from.
        entry["previous_tag"] = entries[index + 1]["tag"] if index + 1 < len(entries) else ""
    del entries[CORE_CHANGELOG_KEEP:]
    return entries


def fill_core_notes(entries: list[dict[str, object]], repo: str, token: str | None, fetch=None) -> None:
    """Replace generated svcd notes with one bullet per commit in the range."""
    fetch = fetch or api_get
    for entry in entries:
        notes = str(entry.get("notes") or "")
        if notes_are_useful(notes) and not notes_are_generated(notes):
            continue
        previous = str(entry.get("previous_tag") or "")
        if not previous:
            continue
        bullets = commit_note(repo, previous, str(entry["tag"]), None, token, fetch)
        if bullets:
            entry["notes"] = bullets


def build_changelog(plugin: str, entries: list[dict[str, object]]) -> dict[str, object]:
    """One document per plugin: a plugin's notes stay next to its source.

    A single catalog-wide file would grow with every plugin and every release,
    and a reader would pay for all of it to show one plugin (#448).
    """
    return {
        "schema": 1,
        "id": plugin,
        "generated_at": datetime.datetime.now(datetime.timezone.utc).strftime(
            "%Y-%m-%dT%H:%M:%SZ"
        ),
        "releases": [
            {
                "version": entry["version"],
                "released": entry["released"],
                "notes": _clamp_notes(str(entry.get("notes") or "")),
            }
            for entry in entries
        ],
    }


def _clamp_notes(notes: str) -> str:
    if len(notes) <= CHANGELOG_NOTES_LIMIT:
        return notes
    return notes[:CHANGELOG_NOTES_LIMIT].rstrip() + "\n..."


def core_rows(rows: list[dict[str, object]]) -> list[dict[str, object]]:
    """The host-managed rows of a catalog, keeping their order.

    `core.json` is generated by running this over the same enriched rows as
    `index.json`, so the two files can only disagree if the `kind` does.
    """
    return [row for row in rows if str(row.get("kind")) == "core"]


def now_stamp() -> str:
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def build_document(
    rows: list[dict[str, object]], repo: str, generated_at: str | None = None
) -> dict[str, object]:
    return {
        "schema": 1,
        # Both catalogs of one run share the stamp: a reader can tell they were
        # generated together instead of comparing two clocks.
        "generated_at": generated_at or now_stamp(),
        "repo": f"https://github.com/{repo}",
        "publisher": PUBLISHER,
        "packages": rows,
    }


def render_markdown(repo: str, rows: list[dict[str, object]]) -> str:
    ordered = sorted(
        rows,
        key=lambda row: (
            str(row["plugin"]),
            str(row["platform"]),
            str(row.get("device") or ""),
        ),
    )
    if not ordered:
        raise SystemExit("no stable .spk assets were found")

    updated = max((str(row.get("released") or "") for row in ordered), default="")[:10] or "未知"
    release_url = f"https://github.com/{repo}/releases"
    lines = [
        "# 插件下载",
        "",
        "> 本文件由 CI 自动生成，请勿手改。只列每个插件/平台/设备的最新稳定版；"
        f"预发布和历史版本见 [Releases]({release_url})。",
        ">",
        "> 安装前先信任发布公钥：[docs/signing.pub](signing.pub)。",
        "",
        f"最后更新：{updated} · 共 {len(ordered)} 个包",
        "",
        # `类型` is the LAST column on purpose: readers that parse this table by
        # column position keep working, and the data itself lives in index.json.
        "| 插件 | 版本 | 平台 | 大小 | 下载地址 | 类型 |",
        "| --- | --- | --- | ---: | --- | --- |",
    ]

    for row in ordered:
        kind = "系统组件" if str(row.get("kind")) == "core" else "插件"
        lines.append(
            f"| {row['plugin']} | {row['version']} | {row['platform']} | "
            f"{human_size(int(row['size']))} | [{row['file']}]({row['url']}) | {kind} |"
        )

    lines.append("")
    return "\n".join(lines)


def write_json(path: Path, document: dict[str, object]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(
        json.dumps(document, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    os.replace(tmp, path)


def write_changelogs(root: Path, by_plugin: dict[str, list[dict[str, object]]]) -> int:
    """Write `plugins/<id>/changelog.json`, one per plugin.

    A plugin whose directory is not in the checkout is a tag from a plugin that
    moved or was removed; skip it instead of creating a directory that is not a
    source tree. Files of plugins with no releases are removed, so the mirror
    never serves notes for a plugin the catalog does not have.
    """
    written = 0
    for plugin, entries in sorted(by_plugin.items()):
        directory = root / plugin
        if not directory.is_dir():
            print(f"warning: no source directory for {plugin}; changelog skipped", file=sys.stderr)
            continue
        write_json(directory / "changelog.json", build_changelog(plugin, entries))
        written += 1
    if root.is_dir():
        for stale in sorted(root.glob("*/changelog.json")):
            if stale.parent.name not in by_plugin:
                stale.unlink()
                print(f"removed stale changelog: {stale.relative_to(root.parent)}", file=sys.stderr)
    return written


def collect_latest(releases) -> list[dict[str, object]]:
    """The newest stable .spk per plugin/platform/device triple.

    Kept separate from the API call so a fixture (or a repository snapshot) can
    drive the same selection in a test.
    """
    latest: dict[tuple[str, str, str], dict[str, object]] = {}
    for release in releases:
        if release.get("draft") or release.get("prerelease"):
            continue
        published_at = str(release.get("published_at") or "")
        tag = str(release.get("tag_name") or "")
        for asset in release.get("assets") or []:
            name = str(asset.get("name") or "")
            if not name.endswith(".spk"):
                continue
            parsed = parse_asset(name)
            if parsed is None:
                print(f"warning: cannot parse asset name: {name}", file=sys.stderr)
                continue
            key = (parsed["plugin"], parsed["platform"], parsed.get("device") or "")
            row = {
                **parsed,
                "tag": tag,
                "published_at": published_at,
                "file": name,
                "device": parsed.get("device") or "",
                "size": int(asset.get("size") or 0),
                "url": str(asset.get("browser_download_url") or ""),
            }
            if key not in latest or published_at > str(latest[key]["published_at"]):
                latest[key] = row
    return list(latest.values())


def checkout_rows(
    rows: list[dict[str, object]], sources: dict[str, dict[str, object]]
) -> list[dict[str, object]]:
    """The rows whose package is still in the checkout.

    Release assets are never deleted, so a retired package would otherwise come
    back on the next regeneration from the releases it still has (ADR-0037: a
    retired id gets no alias). The catalog follows the tree, like the changelog
    files below do.
    """
    return [row for row in rows if str(row["plugin"]) in sources]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", nargs="?", default="docs/plugins.md")
    parser.add_argument(
        "--repo",
        default=os.environ.get("GH_REPO") or os.environ.get("GITHUB_REPOSITORY"),
        help="GitHub repository, for example webxxxxx/plugins",
    )
    parser.add_argument(
        "--repo-root",
        default=".",
        help="checkout root that contains plugins/<id>/package/manifest.json",
    )
    parser.add_argument(
        "--json-output",
        default=None,
        help="enriched catalog (default: index.json next to the Markdown file)",
    )
    parser.add_argument(
        "--icons-dir",
        default=None,
        help="where catalog icons are copied (default: icons/ next to the Markdown file)",
    )
    parser.add_argument(
        "--previous-json",
        default=None,
        help="previous catalog used to carry metadata forward (default: the JSON output)",
    )
    parser.add_argument(
        "--changelog-dir",
        default=None,
        help="directory holding plugins/<id>/, each getting its own changelog.json "
        "(default: the plugin sources under --repo-root)",
    )
    parser.add_argument(
        "--core-repo",
        default=os.environ.get("GH_CORE_REPO") or None,
        help="svcd's repository (owner/name); when set, its changelog is written too",
    )
    parser.add_argument(
        "--core-changelog",
        default=None,
        help="svcd changelog path (default: <repo-root>/changelog/svcd.json)",
    )
    parser.add_argument(
        "--core-only",
        action="store_true",
        help="regenerate only the svcd changelog and exit (the mirror job uses this)",
    )
    args = parser.parse_args()

    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
    core_path = (
        Path(args.core_changelog)
        if args.core_changelog
        else Path(args.repo_root) / "changelog" / "svcd.json"
    )

    def write_core_changelog() -> int:
        if not args.core_repo:
            raise SystemExit("--core-repo is required to write the svcd changelog")
        core_releases = list(iter_releases(args.core_repo, token))
        entries = collect_core_changelog(core_releases)
        fill_core_notes(entries, args.core_repo, token)
        core_path.parent.mkdir(parents=True, exist_ok=True)
        write_json(core_path, build_changelog("svcd", entries))
        return len(entries)

    if args.core_only:
        count = write_core_changelog()
        print(f"wrote {core_path} ({count} svcd releases)")
        return

    if not args.repo:
        raise SystemExit("--repo (or GH_REPO/GITHUB_REPOSITORY) is required")

    output = Path(args.output)
    json_output = Path(args.json_output) if args.json_output else output.parent / "index.json"
    icons_dir = Path(args.icons_dir) if args.icons_dir else output.parent / "icons"
    previous_path = Path(args.previous_json) if args.previous_json else json_output

    releases = list(iter_releases(args.repo, token))
    rows = collect_latest(releases)
    sources = load_sources(Path(args.repo_root))
    rows = checkout_rows(rows, sources)
    previous = load_previous(previous_path)
    enriched = enrich_rows(rows, sources, previous, icons_dir)

    output.parent.mkdir(parents=True, exist_ok=True)
    tmp = output.with_name(output.name + ".tmp")
    tmp.write_text(render_markdown(args.repo, enriched), encoding="utf-8", newline="\n")
    os.replace(tmp, output)
    stamp = now_stamp()
    write_json(json_output, build_document(enriched, args.repo, stamp))
    # The core subset is written after the full catalog, from the same enriched
    # rows and with the same stamp: `index.json` keeps every row, so nothing
    # that reads it (store, the download command) changes behaviour.
    cores = core_rows(enriched)
    core_output = json_output.with_name(CORE_CATALOG_NAME)
    write_json(core_output, build_document(cores, args.repo, stamp))
    changelog_root = (
        Path(args.changelog_dir) if args.changelog_dir else Path(args.repo_root) / "plugins"
    )
    changelog = collect_changelog(releases)
    fill_compare_notes(changelog, args.repo, token)
    written = write_changelogs(changelog_root, changelog)
    print(
        f"wrote {output}, {json_output}, {core_output} and {written} changelog file(s) "
        f"under {changelog_root} ({len(enriched)} packages, {len(cores)} core, "
        f"{sum(1 for row in enriched if row.get('icon'))} icons, "
        f"{len(changelog)} plugins with notes)"
    )
    if args.core_repo:
        count = write_core_changelog()
        print(f"wrote {core_path} ({count} svcd releases)")


if __name__ == "__main__":
    main()
