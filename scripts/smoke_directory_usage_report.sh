#!/usr/bin/env bash
set -euo pipefail

script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
repository_root=$(CDPATH='' cd -- "$script_dir/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-directory-usage-report.XXXXXX")
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
if [[ "$target_directory" != /* ]]; then
  target_directory=$repository_root/$target_directory
fi
build_log="$temporary_root/cargo-build.log"
if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound) \
  >"$build_log" 2>&1; then
  cat "$build_log" >&2
  exit 1
fi
binary="$target_directory/debug/spacehound"
if [[ ! -x "$binary" ]]; then
  printf 'FAIL: Spacehound executable is missing or not executable: %s\n' "$binary" >&2
  exit 1
fi

python3 - "$binary" "$temporary_root" <<'PY'
import csv
import hashlib
import io
import subprocess
import sys
from pathlib import Path


def fail(label, detail):
    raise SystemExit(f"FAIL: {label}\n{detail}")


def run(binary, *args):
    result = subprocess.run(
        [str(binary), *map(str, args)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    )
    return result.stdout.decode("utf-8")


def manifest(paths):
    result = []
    for path in sorted(paths):
        metadata = path.stat()
        result.append(
            (
                str(path),
                metadata.st_size,
                metadata.st_mtime_ns,
                hashlib.sha256(path.read_bytes()).hexdigest(),
            )
        )
    return result


binary = Path(sys.argv[1])
temporary_root = Path(sys.argv[2]).resolve()
scan_root = temporary_root / "扫描 数据"
empty_directory = scan_root / "空目录"
csv_path = temporary_root / "directory-usage.csv"

fixtures = {
    "根文件.txt": b"R" * 3,
    "较大目录/大文件.bin": b"L" * 24,
    "较大目录/深层/深层文件.bin": b"D" * 16,
    "较小目录/小文件.bin": b"S" * 7,
}
for relative, content in fixtures.items():
    path = scan_root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content)
empty_directory.mkdir()
source_paths = [scan_root / relative for relative in fixtures]
before = manifest(source_paths)

run(
    binary,
    "directory-usage",
    scan_root,
    "--depth",
    "1",
    "--sort-by",
    "size",
    "--format",
    "csv",
    "--output",
    csv_path,
)

try:
    csv_text = csv_path.read_text(encoding="utf-8-sig")
    rows = list(csv.reader(io.StringIO(csv_text, newline=""), strict=True))
except (FileNotFoundError, UnicodeError, csv.Error) as error:
    fail("CSV export", f"Could not read the exported CSV: {error}")

expected_rows = [
    [str(scan_root), "0", "4", "50"],
    [str(scan_root / "较大目录"), "1", "2", "40"],
    [str(scan_root / "较小目录"), "1", "1", "7"],
    [str(empty_directory), "1", "0", "0"],
]
if not rows or rows[0] != ["路径", "层级", "文件数", "总大小_字节"]:
    fail("CSV header", f"Unexpected header: {rows[:1]!r}")
if rows[1:] != expected_rows:
    fail(
        "directory ranking and totals",
        f"Expected rows: {expected_rows!r}\nActual rows:   {rows[1:]!r}",
    )

ranked_csv_path = temporary_root / "directory-usage-ranked.csv"
run(
    binary,
    "directory-usage",
    scan_root,
    "--depth",
    "1",
    "--limit",
    "3",
    "--format",
    "csv",
    "--output",
    ranked_csv_path,
)
ranked_rows = list(
    csv.reader(
        io.StringIO(ranked_csv_path.read_text(encoding="utf-8-sig"), newline=""),
        strict=True,
    )
)
expected_ranked_rows = [
    [str(scan_root), "0", "4", "50"],
    [str(scan_root / "较大目录"), "1", "2", "40"],
    [str(scan_root / "较大目录" / "深层"), "2", "1", "16"],
]
if ranked_rows[1:] != expected_ranked_rows:
    fail(
        "global directory ranking and limit",
        f"Expected rows: {expected_ranked_rows!r}\nActual rows:   {ranked_rows[1:]!r}",
    )

empty_rank_csv_path = temporary_root / "directory-usage-empty-rank.csv"
run(
    binary,
    "directory-usage",
    scan_root,
    "--limit",
    "0",
    "--format",
    "csv",
    "--output",
    empty_rank_csv_path,
)
empty_rank_rows = list(
    csv.reader(
        io.StringIO(empty_rank_csv_path.read_text(encoding="utf-8-sig"), newline=""),
        strict=True,
    )
)
if empty_rank_rows != [["路径", "层级", "文件数", "总大小_字节"]]:
    fail(
        "zero directory rank limit",
        f"Expected only the CSV header, got: {empty_rank_rows!r}",
    )

empty_feedback = run(binary, "empty-folders", empty_directory)
if "空目录：" not in empty_feedback or "（没有找到空目录）" not in empty_feedback:
    fail("empty-directory feedback", f"Unexpected output:\n{empty_feedback}")

after = manifest(source_paths)
if before != after:
    fail("source files changed", f"Before: {before!r}\nAfter:  {after!r}")

print("PASS: directory tree and global ranked reports include cumulative totals")
print("PASS: empty-directory feedback reports no empty directories")
print("PASS: source-file paths, sizes, mtimes, and SHA-256 digests are unchanged")
PY
