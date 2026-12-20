#!/usr/bin/env python3
"""通过 Cargo 元数据定位二进制并运行增长比较冒烟检查。"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

from smoke_scan_growth_compare import main as run_growth_compare_smoke


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def cargo_target_directory() -> Path:
    command = ["cargo", "metadata", "--format-version", "1", "--no-deps"]
    try:
        result = subprocess.run(
            command,
            cwd=REPOSITORY_ROOT,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
    except OSError as error:
        raise RuntimeError(f"无法运行 Cargo 元数据命令：{error}") from error
    if result.returncode:
        raise RuntimeError(
            "Cargo 元数据命令失败（退出码 "
            f"{result.returncode}）：{' '.join(command)}\n"
            f"{result.stderr.strip()}"
        )

    try:
        metadata = json.loads(result.stdout)
        target_directory = Path(metadata["target_directory"])
    except (json.JSONDecodeError, KeyError, TypeError) as error:
        raise RuntimeError(f"Cargo 元数据缺少有效的 target_directory：{error}") from error
    return target_directory.resolve()


def resolve_binary(configured: Path | None) -> Path:
    executable = "spacehound.exe" if os.name == "nt" else "spacehound"
    if configured is not None:
        return configured.expanduser().resolve()

    target_directory = cargo_target_directory()
    return (target_directory / "debug" / executable).resolve()


def main() -> int:
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--binary", type=Path, help="指定 Spacehound 可执行文件")
    arguments, delegated_arguments = parser.parse_known_args()

    if "--help" in delegated_arguments or "-h" in delegated_arguments:
        sys.argv = [sys.argv[0], *delegated_arguments]
        return run_growth_compare_smoke()

    try:
        binary = resolve_binary(arguments.binary)
    except RuntimeError as error:
        print(f"错误：{error}", file=sys.stderr)
        return 2

    if not binary.is_file():
        print(
            f"错误：未找到 Spacehound 可执行文件：{binary}；"
            "请先构建程序，或通过 --binary 指定路径。",
            file=sys.stderr,
        )
        return 2

    sys.argv = [sys.argv[0], *delegated_arguments, "--binary", str(binary)]
    return run_growth_compare_smoke()


if __name__ == "__main__":
    raise SystemExit(main())
