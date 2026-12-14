#!/usr/bin/env python3
"""Run the large-files CLI against real temporary files and exports."""

import csv
import io
import subprocess
import sys
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
MINIMUM_SIZE = 8
FIXTURES = {
    "a-small.bin": b"s" * 7,
    "z-minimum.txt": b"m" * MINIMUM_SIZE,
    "b-medium.csv": b"d" * 13,
    "c-large.bin": b"l" * 24,
}
CSV_HEADER = ["文件路径", "大小_字节", "文件类型"]


def run_cli(scan_root: Path, output_path: Path) -> str:
    command = [
        "cargo",
        "run",
        "--locked",
        "--quiet",
        "--",
        "large-files",
        str(scan_root),
        "--min-size",
        str(MINIMUM_SIZE),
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


def expected_rows(scan_root: Path) -> list[tuple[str, str, str]]:
    files = [
        (scan_root / name, contents)
        for name, contents in FIXTURES.items()
        if len(contents) >= MINIMUM_SIZE
    ]
    files.sort(key=lambda item: (-len(item[1]), str(item[0])))
    return [(str(path), str(len(contents)), path.suffix) for path, contents in files]


def verify_cli_summary(output: str, export_path: Path, file_format: str) -> None:
    expected = (
        f"大文件报告已写入：{export_path}（3 个文件；格式：{file_format}；"
        "按大小从大到小"
    )
    if expected not in output:
        raise AssertionError(f"CLI 摘要不匹配，缺少 {expected!r}\n{output}")


def verify_csv(path: Path, rows: list[tuple[str, str, str]]) -> None:
    if not path.is_file():
        raise AssertionError(f"CLI 未生成 CSV：{path}")
    data = path.read_bytes()
    if not data.startswith(b"\xef\xbb\xbf"):
        raise AssertionError("CSV 缺少 UTF-8 BOM")
    parsed = list(csv.reader(io.StringIO(data.decode("utf-8-sig"), newline=""), strict=True))
    if not parsed or parsed[0] != CSV_HEADER:
        raise AssertionError(f"CSV 表头不匹配：{parsed[:1]!r}")
    if parsed[1:] != [list(row) for row in rows]:
        raise AssertionError(f"CSV 路径、字节大小或降序不匹配：{parsed[1:]!r}")


def verify_markdown(path: Path, rows: list[tuple[str, str, str]]) -> None:
    if not path.is_file():
        raise AssertionError(f"CLI 未生成 Markdown：{path}")
    lines = path.read_text(encoding="utf-8").splitlines()
    expected_lines = [
        "| 文件路径 | 大小_字节 | 文件类型 |",
        "| --- | ---: | --- |",
        *(f"| {file_path} | {size} | {file_type} |" for file_path, size, file_type in rows),
    ]
    if lines != expected_lines:
        raise AssertionError(f"Markdown 格式、路径、字节大小或降序不匹配：{lines!r}")


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="spacehound-large-files-") as directory:
        scratch = Path(directory).resolve()
        scan_root = scratch / "scan"
        scan_root.mkdir()
        for name, contents in FIXTURES.items():
            (scan_root / name).write_bytes(contents)

        csv_path = scratch / "large-files.csv"
        csv_output = run_cli(scan_root, csv_path)
        verify_cli_summary(csv_output, csv_path, "CSV")

        markdown_path = scratch / "large-files.md"
        markdown_output = run_cli(scan_root, markdown_path)
        verify_cli_summary(markdown_output, markdown_path, "Markdown")

        rows = expected_rows(scan_root)
        verify_csv(csv_path, rows)
        verify_markdown(markdown_path, rows)

        expected_files = {scan_root / name for name in FIXTURES}
        actual_files = {path for path in scan_root.rglob("*") if path.is_file()}
        if actual_files != expected_files:
            raise AssertionError(
                f"CLI 改变了夹具文件集合：实际 {actual_files!r}，预期 {expected_files!r}"
            )
        for name, contents in FIXTURES.items():
            if (scan_root / name).read_bytes() != contents:
                raise AssertionError(f"CLI 改变了原文件内容：{scan_root / name}")

    print("[通过] 真实大文件 CLI 按最小字节阈值筛选并导出 CSV 与 Markdown")
    print("[通过] 两种清单的格式、路径、字节大小、降序及小文件排除均正确")
    print("[通过] CLI 未删除或修改任何原文件")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError, csv.Error) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
