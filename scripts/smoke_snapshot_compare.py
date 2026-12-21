#!/usr/bin/env python3
"""Run a small end-to-end snapshot comparison against real temporary files."""

import argparse
import csv
import os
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
    command = ["cargo", "build", "--locked", "--quiet", "--bin", "spacehound"]
    result = subprocess.run(
        command,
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
        raise RuntimeError(f"构建后未找到 Spacehound：{binary}")
    return binary


def resolve_binary(configured: Path) -> Path:
    path = configured.expanduser()
    if path.is_absolute():
        return path.resolve()

    candidates = [Path.cwd() / path, REPOSITORY_ROOT / path]
    if path.parts and path.parts[0] == "target":
        candidates.append(target_directory().joinpath(*path.parts[1:]))

    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    return candidates[0].resolve()


def run_cli(binary: Path, *arguments: object) -> str:
    command = [str(binary), *(str(argument) for argument in arguments)]
    result = subprocess.run(
        command,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode:
        raise RuntimeError(
            f"命令失败（退出码 {result.returncode}）：{' '.join(command)}\n"
            f"{result.stderr.strip()}"
        )
    return result.stdout


def verify_csv(csv_path: Path, expected_rows: list[dict[str, str]]) -> None:
    with csv_path.open(encoding="utf-8", newline="") as csv_file:
        rows = list(csv.DictReader(csv_file))
    if rows != expected_rows:
        raise AssertionError(f"CSV 变化清单不匹配：{rows!r}")


def main() -> None:
    parser = argparse.ArgumentParser(description="使用真实临时文件验证 Spacehound 快照比较")
    parser.add_argument(
        "--binary",
        type=Path,
        help="使用指定的 Spacehound 可执行文件，省略时自动构建 debug 版本",
    )
    binary = parser.parse_args().binary
    binary = resolve_binary(binary) if binary else build_binary()
    if not binary.is_file():
        parser.error(f"未找到 Spacehound 可执行文件：{binary}")

    with tempfile.TemporaryDirectory(prefix="spacehound-snapshot-compare-") as directory:
        scratch = Path(directory).resolve()
        root = scratch / "扫描目录"
        growth = root / "增长" / "扩写.bin"
        added = root / "增长" / "新增.bin"
        removed = root / "缩减" / "删除.bin"
        unchanged = root / "保持" / "原样.bin"
        for path in (growth, removed, unchanged):
            path.parent.mkdir(parents=True, exist_ok=True)
        growth.write_bytes(b"abc")
        removed.write_bytes(b"r" * 11)
        unchanged.write_bytes(b"u" * 17)

        old_snapshot = scratch / "before.snapshot"
        run_cli(binary, "scan", root, "--output", old_snapshot)

        added.write_bytes(b"n" * 257)
        growth.write_bytes(b"abcdefgh")
        removed.unlink()

        new_snapshot = scratch / "after.snapshot"
        run_cli(binary, "scan", root, "--output", new_snapshot)
        changes_csv = scratch / "changes.csv"
        compare_output = run_cli(
            binary,
            "compare",
            old_snapshot,
            new_snapshot,
            "--format",
            "csv",
            "--output",
            changes_csv,
        )
        if "比较结果已写入" not in compare_output or not changes_csv.is_file():
            raise AssertionError(f"比较命令未生成 CSV：{compare_output!r}")

        expected_rows = [
            {
                "变化类型": "新增",
                "路径": str(added),
                "之前大小字节": "",
                "当前大小字节": "257",
                "变化字节": "257",
            },
            {
                "变化类型": "消失",
                "路径": str(removed),
                "之前大小字节": "11",
                "当前大小字节": "",
                "变化字节": "-11",
            },
            {
                "变化类型": "大小变化",
                "路径": str(growth),
                "之前大小字节": "3",
                "当前大小字节": "8",
                "变化字节": "5",
            },
        ]
        verify_csv(changes_csv, expected_rows)

    print("PASS: 两次真实扫描正确比较新增、删除和大小变化")
    print("PASS: CSV 变化清单字段、路径和按变化量排序正确")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError, csv.Error) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
