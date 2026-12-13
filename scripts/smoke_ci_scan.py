#!/usr/bin/env python3
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def format_bytes(size):
    units = ("B", "KiB", "MiB", "GiB", "TiB")
    value = float(size)
    unit = 0
    while value >= 1024 and unit < len(units) - 1:
        value /= 1024
        unit += 1
    return f"{size} B" if unit == 0 else f"{value:.1f} {units[unit]}"


def main():
    with TemporaryDirectory(prefix="spacehound-ci-scan-") as temporary_directory:
        root = Path(temporary_directory).resolve()
        subdirectory = root / "资料"
        subdirectory.mkdir()
        small_file = root / "readme.txt"
        large_file = subdirectory / "large.bin"
        small_file.write_bytes(b"small-file")
        large_file.write_bytes(b"large-file-for-scan-smoke")
        subdirectory_allocated = large_file.stat().st_blocks * 512
        root_allocated = subdirectory_allocated + small_file.stat().st_blocks * 512

        result = subprocess.run(
            [
                "cargo",
                "run",
                "--locked",
                "--quiet",
                "--",
                "scan",
                "--path",
                str(root),
            ],
            capture_output=True,
            encoding="utf-8",
        )
        if result.returncode:
            print(result.stdout, end="", file=sys.stderr)
            print(result.stderr, end="", file=sys.stderr)
            raise SystemExit(f"Spacehound 扫描失败，退出码 {result.returncode}")

        output = result.stdout
        expected_lines = (
            "总占用 35 B · 2 个文件 · 2 个目录",
            f"  {'35 B':>10}  {root}",
            f"  {'25 B':>10}  {subdirectory}",
            f"  {format_bytes(root_allocated):>10}  {root}",
            f"  {format_bytes(subdirectory_allocated):>10}  {subdirectory}",
            f"  {'25 B':>10}  {large_file}",
            f"  {'10 B':>10}  {small_file}",
        )
        missing_lines = [line for line in expected_lines if line not in output.splitlines()]
        if missing_lines:
            print(output, end="", file=sys.stderr)
            raise SystemExit(f"扫描结果缺少预期行：{missing_lines}")

        print(output, end="")
        print("扫描冒烟核对通过：2 个文件共 35 B，目录与文件占用均匹配。")


if __name__ == "__main__":
    main()
