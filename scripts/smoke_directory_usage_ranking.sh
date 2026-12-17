#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-directory-usage-ranking.XXXXXX")
trap 'rm -rf -- "$temporary_root"' EXIT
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
import io
import subprocess
import sys
from pathlib import Path


def fail(label, detail):
    raise SystemExit(f"FAIL: {label}\n{detail}")


binary = Path(sys.argv[1])
temporary_root = Path(sys.argv[2]).resolve()
scan_root = temporary_root / "fixture"
fixtures = {
    "alpha/large.bin": 80,
    "alpha/nested/deep.bin": 20,
    "beta/second.bin": 70,
    "tiny/small.bin": 2,
    "root.bin": 5,
}
for relative_path, size in fixtures.items():
    path = scan_root / relative_path
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"x" * size)


def run(*args):
    result = subprocess.run(
        [str(binary), *map(str, args)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    )
    return result.stdout.decode("utf-8")


directory_csv = temporary_root / "directory-ranking.csv"
run(
    "directory-usage",
    scan_root,
    "--limit",
    "5",
    "--format",
    "csv",
    "--output",
    directory_csv,
)
try:
    directory_rows = list(
        csv.reader(
            io.StringIO(directory_csv.read_text(encoding="utf-8-sig"), newline=""),
            strict=True,
        )
    )
except (OSError, UnicodeError, csv.Error) as error:
    fail("directory ranking CSV", f"Could not read exported CSV: {error}")

expected_directory_rows = [
    [str(scan_root), "0", "5", "177"],
    [str(scan_root / "alpha"), "1", "2", "100"],
    [str(scan_root / "beta"), "1", "1", "70"],
    [str(scan_root / "alpha" / "nested"), "2", "1", "20"],
    [str(scan_root / "tiny"), "1", "1", "2"],
]
if not directory_rows or directory_rows[0] != ["路径", "层级", "文件数", "总大小_字节"]:
    fail("directory ranking CSV header", f"Unexpected header: {directory_rows[:1]!r}")
if directory_rows[1:] != expected_directory_rows:
    fail(
        "largest-directory ranking",
        f"Expected: {expected_directory_rows!r}\nActual:   {directory_rows[1:]!r}",
    )

expected_file_paths = [
    str(scan_root / "alpha" / "large.bin"),
    str(scan_root / "beta" / "second.bin"),
    str(scan_root / "alpha" / "nested" / "deep.bin"),
]
file_output = run("large-files", scan_root, "--limit", "3")
ranked_paths = [
    line.rsplit("  ", 1)[1]
    for line in file_output.splitlines()
    if line.endswith(".bin")
]
if ranked_paths != expected_file_paths:
    fail(
        "largest-file CLI ranking",
        f"Expected: {expected_file_paths!r}\nActual:   {ranked_paths!r}\n{file_output}",
    )

cleanup_csv = temporary_root / "cleanup-list.csv"
cleanup_output = run("large-files", scan_root, "--limit", "3", "--output", cleanup_csv)
if "3 个文件" not in cleanup_output or "仅报告，不删除文件" not in cleanup_output:
    fail("cleanup-list feedback", f"Unexpected CLI output: {cleanup_output}")
try:
    cleanup_rows = list(
        csv.reader(
            io.StringIO(cleanup_csv.read_text(encoding="utf-8-sig"), newline=""),
            strict=True,
        )
    )
except (OSError, UnicodeError, csv.Error) as error:
    fail("cleanup-list CSV", f"Could not read exported CSV: {error}")

expected_cleanup_rows = [
    [path, str(fixtures[str(Path(path).relative_to(scan_root))]), ".bin"]
    for path in expected_file_paths
]
if not cleanup_rows or cleanup_rows[0] != ["文件路径", "大小_字节", "文件类型"]:
    fail("cleanup-list CSV header", f"Unexpected header: {cleanup_rows[:1]!r}")
if cleanup_rows[1:] != expected_cleanup_rows:
    fail(
        "cleanup-list contents and ranking",
        f"Expected: {expected_cleanup_rows!r}\nActual:   {cleanup_rows[1:]!r}",
    )

manifest_csv = temporary_root / "directory-cleaning-manifest.csv"
run(
    "directory-usage",
    scan_root,
    "--limit",
    "3",
    "--cleaning-manifest",
    manifest_csv,
)
try:
    manifest_rows = list(
        csv.reader(
            io.StringIO(manifest_csv.read_text(encoding="utf-8-sig"), newline=""),
            strict=True,
        )
    )
except (OSError, UnicodeError, csv.Error) as error:
    fail("directory cleaning-manifest CSV", f"Could not read exported CSV: {error}")

expected_manifest_rows = [
    ["目录（累计）", str(scan_root), "177"],
    ["目录（累计）", str(scan_root / "alpha"), "100"],
    ["目录（累计）", str(scan_root / "beta"), "70"],
    ["文件（逻辑大小）", str(scan_root / "alpha" / "large.bin"), "80"],
    ["文件（逻辑大小）", str(scan_root / "beta" / "second.bin"), "70"],
    ["文件（逻辑大小）", str(scan_root / "alpha" / "nested" / "deep.bin"), "20"],
]
if not manifest_rows or manifest_rows[0] != ["类型", "路径", "大小_字节"]:
    fail("directory cleaning-manifest CSV header", f"Unexpected header: {manifest_rows[:1]!r}")
if manifest_rows[1:] != expected_manifest_rows:
    fail(
        "directory cleaning-manifest contents and ranking",
        f"Expected: {expected_manifest_rows!r}\nActual:   {manifest_rows[1:]!r}",
    )

print("PASS: directory-usage ranks directories by cumulative size")
print("PASS: large-files ranks files by logical size")
print("PASS: exported cleanup CSV matches the ranked files without deleting them")
print("PASS: directory-usage cleaning manifest combines ranked directories and files")
PY
