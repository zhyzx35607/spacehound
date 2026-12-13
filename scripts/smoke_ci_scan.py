#!/usr/bin/env python3
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def display_bytes(size):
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
        nested = root / "资料"
        nested.mkdir()
        files = {
            root / "readme.txt": b"small-file",
            nested / "large.bin": b"large-file-for-scan-smoke",
        }
        for path, contents in files.items():
            path.write_bytes(contents)
        nested_allocated = (nested / "large.bin").stat().st_blocks * 512
        root_allocated = sum(path.stat().st_blocks * 512 for path in files)

        result = subprocess.run(
            ["cargo", "run", "--locked", "--quiet", "--", "scan", str(root)],
            capture_output=True,
            encoding="utf-8",
        )
        if result.returncode:
            print(result.stdout, end="", file=sys.stderr)
            print(result.stderr, end="", file=sys.stderr)
            raise SystemExit(f"Spacehound 扫描失败，退出码 {result.returncode}")

        total = sum(map(len, files.values()))
        expected_lines = [
            f"总占用 {total} B · {len(files)} 个文件 · 2 个目录",
            f"  {display_bytes(total):>10}  {root}",
            f"  {display_bytes(len(files[nested / 'large.bin'])):>10}  {nested}",
            f"  {display_bytes(root_allocated):>10}  {root}",
            f"  {display_bytes(nested_allocated):>10}  {nested}",
            *(
                f"  {display_bytes(len(contents)):>10}  {path}"
                for path, contents in files.items()
            ),
        ]
        output_lines = result.stdout.splitlines()
        missing = [line for line in expected_lines if line not in output_lines]
        if missing:
            print(result.stdout, end="", file=sys.stderr)
            raise SystemExit(f"扫描结果缺少预期行：{missing}")

        print(result.stdout, end="")
        print(f"扫描冒烟核对通过：{len(files)} 个文件共 {total} B，目录、文件及分配占用均匹配。")


if __name__ == "__main__":
    main()
