#!/usr/bin/env python3
"""Headless probe for the bundled `deckcraft-cli`: measure the tool surface.

This is the tie-breaker the plugin's thin-wrapper list is decided by (requirement
`deckcraft-req-0001`, ticket 7): start a real **headless** MCP session with the CLI
that ships inside the package, walk every wrapper candidate with arguments it
accepts, and record what the upstream answered (or the exact error text).

Usage:

    python scripts/headless_probe.py --cli package/payload/bin/deckcraft-cli.exe \
        --read-root .probe/read --write-root .probe/write --json probe.json

It only speaks stdio JSON-RPC 2.0 to the CLI it is given: no network, no
credentials, no window. Everything it writes stays under the two roots it is
given (plus the PNG the probe drops into the read root for `insert_picture`).
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import subprocess
import sys
import threading
from pathlib import Path

CLIENT_INFO = {"name": "deckcraft-headless-probe", "version": "0.1.0"}
PROTOCOL_VERSION = "2025-06-18"

# The 26 wrapper candidates (upstream v0.21.0's 27 tools minus the colliding `batch`).
CANDIDATES = [
    "list_commands",
    "run_command",
    "new_presentation",
    "open_presentation",
    "save_presentation",
    "export",
    "inspect_document",
    "inspect_slide",
    "list_presentations",
    "render_slide",
    "add_slide",
    "go_to_slide",
    "add_shape",
    "add_text_box",
    "set_text",
    "insert_picture",
    "insert_table",
    "insert_chart",
    "select",
    "pointer",
    "select_tool",
    "key",
    "type_text",
    "screenshot",
    "call_app",
    "agent_folders",
]

# A 1x1 transparent PNG: `insert_picture` wants real image bytes.
PNG_BYTES = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="
)


class Session:
    """One `deckcraft-cli mcp` child process speaking newline JSON-RPC."""

    def __init__(self, argv: list[str], env: dict | None = None):
        self.proc = subprocess.Popen(
            argv,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            env={**os.environ, **(env or {})},
        )
        self.next_id = 0
        self.stderr_tail: list[str] = []
        threading.Thread(target=self._read_stderr, daemon=True).start()

    def _read_stderr(self) -> None:
        assert self.proc.stderr is not None
        for line in self.proc.stderr:
            self.stderr_tail.append(line.rstrip())
            del self.stderr_tail[:-20]

    def send(self, frame: dict) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(frame) + "\n")
        self.proc.stdin.flush()

    def request(self, method: str, params: dict, timeout: float = 60.0) -> dict:
        self.next_id += 1
        want = self.next_id
        self.send({"jsonrpc": "2.0", "id": want, "method": method, "params": params})
        assert self.proc.stdout is not None
        holder: dict = {}

        def read() -> None:
            for line in self.proc.stdout:
                line = line.strip()
                if not line:
                    continue
                try:
                    frame = json.loads(line)
                except json.JSONDecodeError:
                    holder["invalid"] = line
                    return
                if frame.get("id") == want:
                    holder["frame"] = frame
                    return

        worker = threading.Thread(target=read, daemon=True)
        worker.start()
        worker.join(timeout)
        if worker.is_alive():
            return {"error": {"message": f"timeout after {timeout}s"}}
        if "invalid" in holder:
            return {"error": {"message": f"invalid JSON from upstream: {holder['invalid']!r}"}}
        frame = holder.get("frame") or {}
        if "error" in frame:
            return {"error": frame["error"]}
        return {"result": frame.get("result", {})}

    def initialize(self) -> dict:
        reply = self.request(
            "initialize",
            {"protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "clientInfo": CLIENT_INFO},
        )
        if "result" in reply:
            self.send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
        return reply

    def list_tools(self) -> dict:
        return self.request("tools/list", {})

    def call_tool(self, tool: str, arguments: dict, timeout: float = 120.0) -> dict:
        return self.request("tools/call", {"name": tool, "arguments": arguments}, timeout=timeout)

    def close(self) -> None:
        try:
            self.proc.kill()
            self.proc.wait(timeout=10)
        except Exception:  # noqa: BLE001 - best effort cleanup
            pass


def text_of(reply: dict) -> str:
    result = reply.get("result") or {}
    parts = []
    for block in result.get("content") or []:
        if block.get("type") == "text":
            parts.append(block.get("text", ""))
        elif block.get("type") == "image":
            parts.append(f"<image {block.get('mimeType', '?')} {len(block.get('data', ''))} base64 chars>")
        else:
            parts.append(f"<{block.get('type', '?')} block>")
    return "\n".join(parts)


def summarize(reply: dict) -> dict:
    if "error" in reply:
        error = reply["error"] or {}
        return {"ok": False, "layer": "jsonrpc", "code": error.get("code"), "message": error.get("message", "")}
    result = reply.get("result") or {}
    is_error = bool(result.get("isError"))
    return {"ok": not is_error, "layer": "tool", "isError": is_error, "text": text_of(reply)[:4000]}


def first_json(text: str):
    """Upstream answers are JSON documents in a text block; fall back to the raw text."""
    try:
        return json.loads(text)
    except Exception:  # noqa: BLE001
        return None


def scenario(read_root: Path, write_root: Path) -> list[tuple[str, str, dict]]:
    """The ordered probe script: every candidate with arguments the upstream accepts.

    Ends with the end-to-end chain the acceptance record documents. Shape ids are
    filled in while the script runs (see `fill` placeholders).
    """
    picture = read_root / "probe-picture.png"
    picture.write_bytes(PNG_BYTES)
    deck = write_root / "probe.pptx"
    # `open_presentation` is confined to the read roots, so reopen a copy from there.
    deck_copy = read_root / "probe-copy.pptx"
    pdf = write_root / "probe.pdf"
    png = write_root / "probe.png"
    return [
        ("list_commands", "list_commands", {}),
        ("run_command(file.new)", "run_command", {"command": "file.new"}),
        ("new_presentation", "new_presentation", {}),
        ("add_slide", "add_slide", {"title": "Headless probe", "body": "measured without a window"}),
        ("add_text_box", "add_text_box", {"x": 40, "y": 40, "w": 400, "h": 60, "text": "hello headless"}),
        ("set_text", "set_text", {"id": "{text_box_id}", "text": "set by the probe"}),
        ("add_shape(rect)", "add_shape", {"preset": "rect", "x": 60, "y": 140, "w": 200, "h": 90}),
        ("add_shape(ellipse)", "add_shape", {"preset": "ellipse", "x": 60, "y": 140, "w": 200, "h": 90}),
        ("add_shape(roundRect)", "add_shape", {"preset": "roundRect", "x": 60, "y": 140, "w": 200, "h": 90}),
        ("add_shape(rectangle)", "add_shape", {"preset": "rectangle", "x": 60, "y": 140, "w": 200, "h": 90}),
        ("insert_table", "insert_table", {"rows": 2, "cols": 3, "x": 60, "y": 260, "w": 400, "h": 120}),
        (
            "insert_chart",
            "insert_chart",
            {
                "type": "bar",
                "title": "Probe",
                "categories": ["a", "b"],
                "series": [{"name": "s1", "values": [1, 2]}],
                "x": 500,
                "y": 140,
                "w": 300,
                "h": 200,
            },
        ),
        ("insert_picture", "insert_picture", {"path": str(picture), "x": 500, "y": 380, "w": 80, "h": 80}),
        ("inspect_slide", "inspect_slide", {"index": 0}),
        ("inspect_document", "inspect_document", {}),
        ("list_presentations", "list_presentations", {}),
        ("go_to_slide", "go_to_slide", {"index": 0}),
        ("render_slide", "render_slide", {"slide": 0}),
        ("select", "select", {"ids": ["{text_box_id}"]}),
        ("pointer", "pointer", {"events": [{"kind": "move", "x": 100, "y": 100}, {"kind": "down", "x": 100, "y": 100}, {"kind": "up", "x": 100, "y": 100}]}),
        ("select_tool", "select_tool", {"tool": "select"}),
        ("key", "key", {"key": "ArrowRight"}),
        ("type_text", "type_text", {"text": "typed by the probe"}),
        ("screenshot", "screenshot", {}),
        ("call_app", "call_app", {"method": "app.info"}),
        ("agent_folders", "agent_folders", {}),
        ("save_presentation", "save_presentation", {"path": str(deck)}),
        ("export_pdf", "export", {"path": str(pdf), "format": "pdf"}),
        ("export_png", "export", {"path": str(png), "format": "png"}),
        # `open_presentation` only reads inside the read roots: reopen a copy placed there.
        ("open_presentation", "open_presentation", {"path": str(deck_copy)}),
        ("inspect_document_after_open", "inspect_document", {}),
    ]


def substitute(arguments: dict, values: dict) -> dict:
    out = {}
    for key, value in arguments.items():
        if isinstance(value, str) and value.startswith("{") and value.endswith("}") and value[1:-1] in values:
            out[key] = values[value[1:-1]]
        else:
            out[key] = value
    return out


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", required=True, help="path to deckcraft-cli(.exe)")
    parser.add_argument("--read-root", required=True)
    parser.add_argument("--write-root", required=True)
    parser.add_argument("--json", default="", help="also write the findings as JSON here")
    parser.add_argument("--timeout", type=float, default=120.0)
    args = parser.parse_args(argv)

    read_root = Path(args.read_root).resolve()
    write_root = Path(args.write_root).resolve()
    read_root.mkdir(parents=True, exist_ok=True)
    write_root.mkdir(parents=True, exist_ok=True)

    cli_argv = [
        args.cli,
        "mcp",
        "--headless",
        "--automation-read-root",
        str(read_root),
        "--automation-write-root",
        str(write_root),
    ]
    session = Session(cli_argv)
    findings: dict = {
        "argv": cli_argv,
        "protocol": {},
        "tools": [],
        "steps": [],
        "candidates": {},
    }

    handshake = session.initialize()
    protocol = (handshake.get("result") or {}).get("protocolVersion")
    findings["protocol"] = {"requested": PROTOCOL_VERSION, "negotiated": protocol}
    print(f"initialize: protocolVersion={protocol}")
    if "result" not in handshake:
        print(json.dumps(handshake, ensure_ascii=False)[:2000], file=sys.stderr)
        session.close()
        return 1

    listing = session.list_tools()
    tools = (listing.get("result") or {}).get("tools") or []
    findings["tools"] = tools
    names = [tool.get("name") for tool in tools]
    print(f"tools/list: {len(tools)} tools")

    known: dict = dict()
    for label, tool, arguments in scenario(read_root, write_root):
        payload = substitute(arguments, known)
        reply = session.call_tool(tool, payload, timeout=args.timeout)
        outcome = summarize(reply)
        outcome["label"] = label
        outcome["tool"] = tool
        outcome["arguments"] = payload
        findings["steps"].append(outcome)
        status = "ok" if outcome.get("ok") else "FAILED"
        detail = (outcome.get("message") or outcome.get("text") or "").replace("\n", " ")[:150]
        print(f"  {label} [{status}] {detail}")
        if tool in CANDIDATES:
            entry = findings["candidates"].setdefault(tool, {"ok": outcome.get("ok"), "source": label})
            if outcome.get("ok"):
                entry.update({"ok": True, "layer": outcome["layer"]})
            elif entry.get("ok") is not True:
                entry.update(
                    {
                        "ok": False,
                        "layer": outcome["layer"],
                        "code": outcome.get("code"),
                        "message": outcome.get("message") or outcome.get("text"),
                    }
                )
        parsed = first_json(outcome.get("text", "")) if outcome.get("ok") else None
        if isinstance(parsed, dict) and parsed.get("id") is not None and "text_box_id" not in known:
            if tool in {"add_text_box", "add_shape", "insert_table", "insert_chart"}:
                known["text_box_id"] = parsed["id"]
        if tool == "save_presentation" and outcome.get("ok") and isinstance(parsed, dict) and parsed.get("path"):
            saved = Path(parsed["path"])
            if saved.is_file():
                copy_to = read_root / "probe-copy.pptx"
                copy_to.write_bytes(saved.read_bytes())
                print(f"  copied {saved.name} -> {copy_to}")

    missing = [name for name in CANDIDATES if name not in findings["candidates"]]
    for name in missing:
        findings["candidates"][name] = {"ok": False, "layer": "probe", "message": "not exercised"}
    findings["toolCount"] = len(names)
    findings["candidateOrder"] = CANDIDATES

    session.close()
    if args.json:
        Path(args.json).write_text(json.dumps(findings, indent=2, ensure_ascii=False), encoding="utf-8")
        print(f"wrote {args.json}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
