#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-directory-usage.XXXXXX")
trap 'rm -rf -- "$temporary_root"' EXIT

target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
if [[ "$target_directory" != /* ]]; then
  target_directory=$repository_root/$target_directory
fi
(cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound)

python3 - "$target_directory/debug/spacehound" "$temporary_root" <<'PY'
import csv
import io
import re
import subprocess
import sys
from pathlib import Path


def fail(label, detail):
    raise SystemExit(f"FAIL: {label}\n{detail}")


def expect(label, actual, expected):
    if actual != expected:
        fail(label, f"Expected: {expected!r}\nActual:   {actual!r}")


def read_csv(label, path):
    try:
        text = path.read_text(encoding="utf-8-sig")
        rows = list(csv.reader(io.StringIO(text, newline=""), strict=True))
    except (UnicodeError, csv.Error) as error:
        fail(label, f"Could not read UTF-8 CSV: {error}")
    if len(rows) < 2 or not rows[0]:
        fail(label, f"Expected a header and data rows, got: {rows!r}")
    header = rows[0]
    path_column = next(
        (index for index, value in enumerate(header) if "目录" in value or "路径" in value),
        None,
    )
    count_column = next(
        (index for index, value in enumerate(header) if "文件" in value and ("数" in value or "量" in value)),
        None,
    )
    size_column = next(
        (index for index, value in enumerate(header) if any(term in value for term in ("字节", "大小", "占用", "空间"))),
        None,
    )
    if path_column is None or count_column is None or size_column is None:
        fail(label, f"Could not identify path/count/size columns in header: {header!r}")
    return header, [row for row in rows[1:] if row], path_column, count_column, size_column


def number_from(value):
    found = re.search(r"\d[\d,]*", value)
    if not found:
        fail("numeric CSV field", f"Expected a number in {value!r}")
    return int(found.group(0).replace(",", ""))


def path_row(rows, path_column, name):
    matches = []
    for row in rows:
        if path_column >= len(row):
            continue
        value = row[path_column].replace("\\", "/").rstrip("/")
        if value == name or value.endswith("/" + name):
            matches.append(row)
    if len(matches) != 1:
        fail(f"directory row {name}", f"Expected one matching row, found {matches!r}")
    return matches[0]


def expect_directory_row(label, rows, path_column, count_column, size_column, name, count, size):
    row = path_row(rows, path_column, name)
    actual = (number_from(row[count_column]), number_from(row[size_column]))
    expect(label, actual, (count, size))


def ordered_directory_names(rows, path_column, names):
    found = []
    for row in rows:
        path = row[path_column].replace("\\", "/").rstrip("/")
        for name in names:
            if path == name or path.endswith("/" + name):
                found.append(name)
                break
    return found


binary = Path(sys.argv[1])
temporary_root = Path(sys.argv[2]).resolve()
scan_root = temporary_root / "扫描 数据"
exports = temporary_root / "exports"
exports.mkdir()

fixtures = {
    "根目录文件.txt": 7,
    "zeta/大文件.bin": 43,
    "zeta/nested/深层.bin": 12,
    "alpha/小文件.bin": 23,
}
for relative, size in fixtures.items():
    path = scan_root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"x" * size)


def run(*args):
    return subprocess.run(
        [binary, "directory-usage", scan_root, *map(str, args)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    ).stdout.decode("utf-8")


summary = run()
if str(scan_root) not in summary and scan_root.name not in summary:
    fail("CLI summary path", f"Expected {scan_root} in output:\n{summary}")
for label, value in (("CLI total files", 4), ("CLI total bytes", 85)):
    if not re.search(rf"(?<!\d){value}(?!\d)", summary):
        fail(label, f"Expected {value} in output:\n{summary}")

size_csv = exports / "size-depth-one.csv"
run("--depth", "1", "--sort-by", "size", "--format", "csv", "--output", size_csv)
size_header, size_rows, size_path, size_count, size_bytes = read_csv("size-sorted CSV", size_csv)
if not any("目录" in value or "路径" in value for value in size_header):
    fail("CSV Chinese directory header", f"Expected Chinese directory header: {size_header!r}")
expect_directory_row("depth-one alpha totals", size_rows, size_path, size_count, size_bytes, "alpha", 1, 23)
expect_directory_row("depth-one zeta totals", size_rows, size_path, size_count, size_bytes, "zeta", 2, 55)
if any("nested" in row[size_path] or "深层" in row[size_path] for row in size_rows):
    fail("depth one hides descendants", f"Unexpected nested directory row: {size_rows!r}")
expect(
    "size sort order",
    ordered_directory_names(size_rows, size_path, ["zeta", "alpha"]),
    ["zeta", "alpha"],
)

path_csv = exports / "path-depth-two.csv"
run("--depth", "2", "--sort-by", "path", "--format", "csv", "--output", path_csv)
_, path_rows, path_column, count_column, size_column = read_csv("path-sorted CSV", path_csv)
expect_directory_row("depth-two nested totals", path_rows, path_column, count_column, size_column, "zeta/nested", 1, 12)
expect(
    "path sort order",
    ordered_directory_names(path_rows, path_column, ["alpha", "zeta"]),
    ["alpha", "zeta"],
)

markdown_path = exports / "directory-usage.md"
run("--depth", "2", "--sort-by", "size", "--format", "markdown", "--output", markdown_path)
markdown = markdown_path.read_text(encoding="utf-8")
for label, content in (
    ("Markdown Chinese header", "目录"),
    ("Markdown file-count header", "文件数"),
    ("Markdown Chinese root path", "扫描 数据"),
    ("Markdown nested directory", "zeta/nested"),
    ("Markdown sibling directory", "alpha"),
):
    if content not in markdown:
        fail(label, f"Expected {content!r} in Markdown export:\n{markdown}")

print("PASS: directory-usage scans nested files and reports path/count/size")
print("PASS: depth and size/path sorting match the fixture")
print("PASS: CSV and Markdown exports preserve Chinese content")
PY
