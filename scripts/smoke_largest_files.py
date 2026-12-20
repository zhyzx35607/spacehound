#!/usr/bin/env python3
"""Verify largest-files CLI ranking and limit with real temporary files."""

import csv
import io
import subprocess
import sys
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
CSV_HEADER = ["文件路径", "大小_字节", "文件类型"]
LIMIT = 3
FIXTURES = {
    "目录一/最大,文件.bin": b"a" * 64,
    "目录一/中等文件.txt": b"b" * 32,
    "目录二/较小文件.csv": b"c" * 16,
    "目录二/最小文件.bin": b"d" * 8,
}


def run_cli(scan_root: Path, output_path: Path) -> str:
    command = [
        "cargo",
        "run",
        "--locked",
        "--quiet",
        "--bin",
        "spacehound",
        "--",
        "large-files",
        str(scan_root),
        "--limit",
        str(LIMIT),
        "--output",
        str(output_path),
    ]
    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if result.returncode:
        raise RuntimeError(
            f"CLI 命令失败（退出码 {result.returncode}）：{command!r}\n"
            f"标准输出：{result.stdout.strip()}\n标准错误：{result.stderr.strip()}"
        )
    return result.stdout


def expected_rows(scan_root: Path) -> list[list[str]]:
    paths = [(scan_root / relative_path, len(contents)) for relative_path, contents in FIXTURES.items()]
    paths.sort(key=lambda item: (-item[1], str(item[0])))
    return [[str(path), str(size), path.suffix] for path, size in paths[:LIMIT]]


def verify_report(csv_path: Path, expected: list[list[str]]) -> None:
    if not csv_path.is_file():
        raise AssertionError(f"CLI 未生成 CSV：{csv_path}")
    contents = csv_path.read_bytes()
    if not contents.startswith(b"\xef\xbb\xbf"):
        raise AssertionError("CSV 缺少 UTF-8 BOM")
    rows = list(csv.reader(io.StringIO(contents.decode("utf-8-sig"), newline=""), strict=True))
    if not rows or rows[0] != CSV_HEADER:
        raise AssertionError(f"CSV 表头不匹配：{rows[:1]!r}")

    actual = rows[1:]
    if len(actual) != LIMIT:
        raise AssertionError(f"--limit {LIMIT} 应生成 {LIMIT} 条记录，实际为 {len(actual)} 条")
    if actual != expected:
        raise AssertionError(f"CSV 未按大小降序导出完整路径：\n实际：{actual!r}\n预期：{expected!r}")
    sizes = [int(row[1]) for row in actual]
    if sizes != sorted(sizes, reverse=True):
        raise AssertionError(f"文件大小未按降序排列：{sizes!r}")


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="spacehound-largest-files-") as temporary_directory:
        scratch = Path(temporary_directory).resolve()
        scan_root = scratch / "扫描目录"
        scan_root.mkdir()
        for relative_path, contents in FIXTURES.items():
            path = scan_root / relative_path
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(contents)

        output_path = scratch / "largest-files.csv"
        cli_output = run_cli(scan_root, output_path)
        if f"（{LIMIT} 个文件；" not in cli_output:
            raise AssertionError(f"CLI 摘要未报告 --limit {LIMIT}：{cli_output.strip()}")
        verify_report(output_path, expected_rows(scan_root))

    print("[通过] large-files CLI 按文件大小降序导出 --limit 指定数量")
    print("[通过] CSV 保留临时目录下文件的完整路径")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError, csv.Error) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
