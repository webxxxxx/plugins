#!/usr/bin/env python3
"""C/PowerShell/shell 协议壳与 C/PowerShell WebXUI SDK runtime 的测试。

用真实子进程跑夹具：一次性发多帧，handler 从 stdin 读到的是空设备/EOF，
handler 自身与子进程的 stdout 不进入 JSON-RPC 协议流，后续请求仍正常。
没有对应解释器/编译器的平台跳过该项（CI 在 Windows/Linux 互补覆盖）。
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CALLS = [
    ("echo", "hello"),
    ("read", "read:eof"),
    ("token", "token:absent"),
    ("spawn", "spawned"),
    ("echo", "hello"),
]


def run_fixture(argv: list[str], label: str) -> None:
    request = "".join(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": index + 1,
                "method": "tools/call",
                "params": {"name": name, "arguments": {}},
            }
        )
        + "\n"
        for index, (name, _) in enumerate(CALLS)
    )
    try:
        completed = subprocess.run(
            argv,
            input=request,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=30,
            cwd=ROOT,
            env={**os.environ, "SVCD_PLUGIN_TOKEN": "fixture-token"},
        )
    except subprocess.TimeoutExpired as error:
        raise AssertionError(f"{label}: fixture timed out") from error
    lines = [line for line in completed.stdout.splitlines() if line.strip()]
    frames = []
    for line in lines:
        try:
            frames.append(json.loads(line))
        except json.JSONDecodeError as error:
            raise AssertionError(
                f"{label}: 非协议输出进入 stdout: {line!r}\nstderr: {completed.stderr}"
            ) from error
    if len(frames) != len(CALLS):
        raise AssertionError(
            f"{label}: 期望 {len(CALLS)} 帧，实际 {len(frames)} 帧: {frames!r}\n"
            f"stderr: {completed.stderr}"
        )
    for index, ((name, expected), frame) in enumerate(zip(CALLS, frames), start=1):
        if frame.get("id") != index:
            raise AssertionError(f"{label}: 第 {index} 帧 id 不匹配: {frame!r}")
        result = frame.get("result") or {}
        if result.get("isError") is not False:
            raise AssertionError(f"{label}: {name} 不应失败: {frame!r}")
        content = result.get("content") or []
        text = content[0].get("text", "") if content else ""
        # shell 夹具的子进程 stdout 会落进 handler 结果文本，因此只要求以目标文本结尾；
        # 关键是不进入协议流。
        if not (text == expected or text.endswith("\n" + expected)):
            raise AssertionError(
                f"{label}: {name} 期望 {expected!r}，实际 {text!r}\nstderr: {completed.stderr}"
            )
    if completed.returncode != 0:
        raise AssertionError(
            f"{label}: 进程退出码 {completed.returncode}\nstderr: {completed.stderr}"
        )


def test_shell() -> None:
    shell = shutil.which("sh")
    if not shell:
        print("sdk-stdio-test: 跳过 shell（找不到 sh）")
        return
    run_fixture([shell, str(ROOT / "sdk/shell/tests/stdio_claim.sh")], "shell")
    print("sdk-stdio-test: shell 通过")


def test_powershell() -> None:
    shells = [candidate for candidate in ("pwsh", "powershell") if shutil.which(candidate)]
    if not shells:
        print("sdk-stdio-test: 跳过 PowerShell（找不到 pwsh/powershell）")
        return
    for shell in shells:
        run_fixture(
            [
                shutil.which(shell),
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                str(ROOT / "sdk/powershell/tests/stdio_claim.ps1"),
            ],
            shell,
        )
        print(f"sdk-stdio-test: {shell} 通过")


def test_c() -> None:
    compiler = next(
        (candidate for candidate in ("cc", "gcc", "clang") if shutil.which(candidate)),
        None,
    )
    if not compiler:
        print("sdk-stdio-test: 跳过 C（找不到 cc/gcc/clang）")
        return
    with tempfile.TemporaryDirectory(prefix="svcd-c-stdio-") as directory:
        binary = Path(directory) / "stdio_claim"
        if sys.platform == "win32":
            binary = binary.with_suffix(".exe")
        build = subprocess.run(
            [
                shutil.which(compiler),
                "-std=c99",
                "-I",
                str(ROOT / "sdk/c"),
                str(ROOT / "sdk/c/tests/stdio_claim.c"),
                "-o",
                str(binary),
            ],
            capture_output=True,
            text=True,
        )
        if build.returncode != 0:
            raise AssertionError(
                f"C 夹具编译失败:\n{build.stdout}\n{build.stderr}"
            )
        run_fixture([str(binary)], "C")
    print("sdk-stdio-test: C 通过")


def test_c_webxui_runtime() -> None:
    compiler = next(
        (candidate for candidate in ("cc", "gcc", "clang") if shutil.which(candidate)),
        None,
    )
    if not compiler:
        print("sdk-stdio-test: 跳过 C webxui runtime（找不到 cc/gcc/clang）")
        return
    with tempfile.TemporaryDirectory(prefix="svcd-c-webxui-runtime-") as directory:
        root = Path(directory)
        plugin_dir = root / "plugin"
        plugin_dir.mkdir()
        binary = root / "webxui_runtime"
        if sys.platform == "win32":
            binary = binary.with_suffix(".exe")
        build = subprocess.run(
            [
                shutil.which(compiler),
                "-std=c11",
                "-I",
                str(ROOT / "sdk/c"),
                str(ROOT / "sdk/c/tests/webxui_runtime.c"),
                "-o",
                str(binary),
            ],
            capture_output=True,
            text=True,
        )
        if build.returncode != 0:
            raise AssertionError(
                f"C webxui runtime 夹具编译失败:\n{build.stdout}\n{build.stderr}"
            )
        run = subprocess.run(
            [str(binary), str(plugin_dir)],
            capture_output=True,
            text=True,
            timeout=30,
        )
        if run.returncode != 0:
            raise AssertionError(
                f"C webxui runtime 失败:\n{run.stdout}\n{run.stderr}"
            )
    print("sdk-stdio-test: C webxui runtime 通过")


def test_powershell_webxui_runtime() -> None:
    shells = [candidate for candidate in ("pwsh", "powershell") if shutil.which(candidate)]
    if not shells:
        print("sdk-stdio-test: 跳过 PowerShell webxui runtime（找不到 pwsh/powershell）")
        return
    with tempfile.TemporaryDirectory(prefix="svcd-ps-webxui-runtime-") as directory:
        plugin_dir = Path(directory) / "plugin"
        plugin_dir.mkdir()
        for shell in shells:
            run = subprocess.run(
                [
                    shutil.which(shell),
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    str(ROOT / "sdk/powershell/tests/webxui_runtime.ps1"),
                    str(plugin_dir),
                ],
                capture_output=True,
                text=True,
                timeout=60,
            )
            if run.returncode != 0:
                raise AssertionError(
                    f"{shell} webxui runtime 失败:\n{run.stdout}\n{run.stderr}"
                )
            print(f"sdk-stdio-test: {shell} webxui runtime 通过")


def main() -> int:
    failures = []
    for check in (
        test_shell,
        test_powershell,
        test_c,
        test_c_webxui_runtime,
        test_powershell_webxui_runtime,
    ):
        try:
            check()
        except AssertionError as error:
            failures.append(str(error))
            print(f"::error::{error}", file=sys.stderr)
    if failures:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
