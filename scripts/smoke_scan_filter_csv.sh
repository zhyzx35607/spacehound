#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-scan-filter-csv.XXXXXX")
trap 'rm -rf -- "$temporary_root"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
if [[ "$target_directory" != /* ]]; then
  target_directory="$repository_root/$target_directory"
fi
build_log="$temporary_root/cargo-build.log"
if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --locked --bin spacehound) \
  > "$build_log" 2>&1; then
  cat "$build_log" >&2
  exit 1
fi
binary="$target_directory/debug/spacehound"
if [[ ! -x "$binary" ]]; then
  printf 'FAIL: Spacehound executable not found or not executable: %s\n' "$binary" >&2
  exit 1
fi

scan_root="$temporary_root/scan"
exports="$temporary_root/exports"
mkdir -p -- "$exports"
python3 - "$scan_root" <<'PY'
import os
import sys
from pathlib import Path

root = Path(sys.argv[1])
fixtures = {
    "media/photos/keep.PNG": 32,
    "media/photos/small.png": 8,
    "media/photos/cover.jpg": 20,
    "media/outside/outside.png": 24,
    "media/videos/clip.MP4": 25,
    "backups/archive.ZIP": 28,
    "docs/readme.txt": 30,
    "build/output.o": 31,
}
fixed_mtime = 1_760_000_000
for relative, size in fixtures.items():
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"x" * size)
    os.utime(path, (fixed_mtime, fixed_mtime))
PY

run_export() {
  local label=$1
  shift
  local output="$exports/$label.csv"
  if ! "$binary" scan "$scan_root" "$@" --export-filtered-csv "$output" \
    > "$exports/$label.stdout" 2> "$exports/$label.stderr"; then
    printf 'FAIL: filtered scan failed for %s\n' "$label" >&2
    cat "$exports/$label.stderr" >&2
    exit 1
  fi
  if [[ -s "$exports/$label.stderr" ]]; then
    printf 'FAIL: filtered scan wrote unexpected stderr for %s\n' "$label" >&2
    cat "$exports/$label.stderr" >&2
    exit 1
  fi
}

run_export image '--file-type' image '--extension' .PNG '--directory' media/photos '--min-size' 16
run_export video '--file-type' video
run_export archive '--file-type' archive
run_export other '--file-type' other

no_match_output="$exports/no-match.stdout"
no_match_stderr="$exports/no-match.stderr"
if ! "$binary" scan "$scan_root" --file-type image --extension .gif \
  > "$no_match_output" 2> "$no_match_stderr"; then
  printf 'FAIL: no-match scan returned an error\n' >&2
  cat "$no_match_stderr" >&2
  exit 1
fi

python3 - "$scan_root" "$exports" "$no_match_output" "$no_match_stderr" <<'PY'
import csv
import datetime as dt
import sys
from pathlib import Path

scan_root = Path(sys.argv[1]).resolve()
exports = Path(sys.argv[2])
no_match_output = Path(sys.argv[3]).read_text(encoding="utf-8")
no_match_stderr = Path(sys.argv[4]).read_text(encoding="utf-8")
fixed_mtime = 1_760_000_000
expected_time = dt.datetime.fromtimestamp(fixed_mtime, dt.timezone.utc).strftime(
    "%Y-%m-%dT%H:%M:%SZ"
)
expected = {
    "image": {
        "media/photos/keep.PNG": (32, ".png", ("image", "图片")),
    },
    "video": {
        "media/videos/clip.MP4": (25, ".mp4", ("video", "视频")),
    },
    "archive": {
        "backups/archive.ZIP": (28, ".zip", ("archive", "压缩包")),
    },
    "other": {
        "docs/readme.txt": (30, ".txt", ("other", "其他")),
        "build/output.o": (31, ".o", ("other", "其他")),
    },
}

def fail(message):
    raise SystemExit(f"FAIL: {message}")

def column_index(header, *names):
    for name in names:
        if name in header:
            return header.index(name)
    fail(f"CSV is missing expected column ({' / '.join(names)}): {header!r}")

for label, expected_files in expected.items():
    csv_path = exports / f"{label}.csv"
    if not csv_path.is_file():
        fail(f"{label} CSV was not created")
    with csv_path.open(encoding="utf-8-sig", newline="") as source:
        rows = list(csv.reader(source, strict=True))
    if not rows:
        fail(f"{label} CSV is empty")
    header = rows[0]
    path_index = column_index(header, "路径", "文件路径")
    size_index = column_index(header, "大小_字节", "大小")
    time_index = column_index(header, "最后修改时间", "修改时间")
    type_index = column_index(header, "文件类型", "类型", "分类", "类别")
    actual = {}
    for row in rows[1:]:
        if len(row) != len(header):
            fail(f"{label} CSV row has the wrong number of columns: {row!r}")
        path = row[path_index]
        if path in actual:
            fail(f"{label} CSV repeats a path: {path}")
        actual[path] = row

    expected_paths = {str(scan_root / relative) for relative in expected_files}
    if set(actual) != expected_paths:
        fail(f"{label} CSV paths differ; expected {expected_paths!r}, got {set(actual)!r}")
    for relative, (size, extension, categories) in expected_files.items():
        path = str(scan_root / relative)
        row = actual[path]
        if row[size_index] != str(size):
            fail(f"{label} CSV has wrong size for {path}: {row[size_index]!r}")
        if row[time_index] != expected_time:
            fail(f"{label} CSV has wrong modified time for {path}: {row[time_index]!r}")
        csv_type = row[type_index].strip().lower()
        allowed_types = {extension, *(category.lower() for category in categories)}
        if csv_type not in allowed_types:
            fail(f"{label} CSV has wrong file type for {path}: {row[type_index]!r}")

combined_output = (no_match_output + "\n" + no_match_stderr).lower()
clear_no_match = any(
    phrase in combined_output
    for phrase in (
        "没有匹配的文件",
        "没有符合条件的文件",
        "没有符合筛选条件的文件",
        "无匹配文件",
        "no files matched",
    )
)
if not clear_no_match:
    fail(f"no-match output did not clearly explain that no files matched: {combined_output!r}")
PY

printf 'PASS: scan filters by file type, extension, directory, and minimum bytes\n'
printf 'PASS: filtered CSV exports preserve paths, sizes, modification times, and types\n'
printf 'PASS: a no-match scan prints a clear message\n'
