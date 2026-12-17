#!/usr/bin/env python3
"""在临时目录中实跑扫描命令，并核对已知文件的占用结果。"""

import argparse
import os
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def target_directory() -> Path:
    configured = os.environ.get("CARGO_TARGET_DIR")
    if configured is None:
        return REPOSITORY_ROOT / "target"
    path = Path(configured).expanduser()
    return path if path.is_absolute() else REPOSITORY_ROOT / path


def build_binary() -> Path:
    result = subprocess.run(
        ["cargo", "build", "--locked", "--quiet", "--bin", "spacehound"],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode:
        raise RuntimeError(
            f"构建失败（退出码 {result.returncode}）：{result.stderr.strip()}"
        )
    binary = target_directory() / "debug" / "spacehound"
    if not binary.is_file():
        raise RuntimeError(f"找不到已构建的 Spacehound 可执行文件：{binary}")
    return binary.resolve()


def resolve_binary(configured: Path | None) -> Path:
    if configured is None:
        binary = build_binary()
    else:
        path = configured.expanduser()
        if path.is_absolute():
            candidates = [path]
        else:
            candidates = [Path.cwd() / path, REPOSITORY_ROOT / path]
            if path.parts and path.parts[0] == "target":
                candidates.append(target_directory().joinpath(*path.parts[1:]))
        binary = next(
            (candidate.resolve() for candidate in candidates if candidate.is_file()),
            None,
        )
        if binary is None:
            raise RuntimeError(f"找不到 Spacehound 可执行文件：{configured}")

    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"Spacehound 可执行文件不存在或不可执行：{binary}")
    return binary


def run_scan(binary: Path, root: Path) -> subprocess.CompletedProcess[str]:
    command = [str(binary), "scan", "--path", str(root)]
    print(f"执行真实 CLI：{shlex.join(command)}")
    result = subprocess.run(
        command,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode:
        raise RuntimeError(
            f"命令失败（退出码 {result.returncode}）：{shlex.join(command)}\n"
            f"标准输出：\n{result.stdout}\n标准错误：\n{result.stderr}"
        )
    print("真实 CLI 输出：")
    print(result.stdout, end="" if result.stdout.endswith("\n") else "\n")
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary",
        type=Path,
        help="使用现有 Spacehound 可执行文件，不自动构建",
    )
    binary = resolve_binary(parser.parse_args().binary)

    with tempfile.TemporaryDirectory(prefix="spacehound-current-head-scan-") as directory:
        root = Path(directory).resolve() / "scan"
        nested = root / "nested"
        empty = root / "empty"
        nested.mkdir(parents=True)
        empty.mkdir()
        root_file = root / "sample.bin"
        nested_file = nested / "notes.txt"
        root_file.write_bytes(b"abc")
        nested_file.write_bytes(b"12345")

        result = run_scan(binary, root)
        canonical_root = root.resolve()
        expected = (
            f"Spacehound 扫描结果：{canonical_root}",
            "总占用 8 B · 2 个文件 · 3 个目录",
            f"{'3 B':>10}  {root_file.resolve()}",
            f"{'5 B':>10}  {nested_file.resolve()}",
            str(root_file.resolve()),
            str(nested_file.resolve()),
            "空目录：",
            str(empty.resolve()),
        )
        for fragment in expected:
            if fragment not in result.stdout:
                raise AssertionError(
                    f"扫描结果缺少 {fragment!r}：\n{result.stdout}"
                )
        if result.stderr:
            raise AssertionError(f"扫描命令输出了非预期的标准错误：\n{result.stderr}")

    print("通过：扫描结果包含规范化根目录和精确的文件、目录占用合计")
    print("通过：扫描结果列出两个已知文件及空目录")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError) as error:
        print(f"失败：{error}", file=sys.stderr)
        raise SystemExit(1)
