#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
binary=

usage() {
  printf '用法：%s [--binary <spacehound>]\n' "$0"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --binary)
      if [[ $# -lt 2 || -n "$binary" ]]; then
        usage >&2
        exit 2
      fi
      binary=$2
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -n "$binary" ]]; then
  if [[ "$binary" != /* ]]; then
    binary=$PWD/$binary
  fi
  if [[ ! -x "$binary" ]]; then
    printf 'FAIL: Spacehound binary is missing or not executable: %s\n' "$binary" >&2
    exit 1
  fi
else
  target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
  if [[ "$target_directory" != /* ]]; then
    target_directory=$repository_root/$target_directory
  fi
  if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound); then
    printf 'FAIL: could not build spacehound\n' >&2
    exit 1
  fi
  binary=$target_directory/debug/spacehound
fi

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-scan-diff.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root=$temporary_root/扫描目录
mkdir -p -- "$scan_root/日志" "$scan_root/归档" "$scan_root/保持"
changed_file=$scan_root/日志/应用.log
removed_file=$scan_root/归档/旧文件.bin
unchanged_file=$scan_root/保持/不变.txt
added_file=$scan_root/缓存/新文件.bin
printf '0123456789' > "$changed_file"
printf 'removed' > "$removed_file"
printf 'same' > "$unchanged_file"

"$binary" snapshot "$scan_root" --name before > /dev/null

printf 'expanded-content' > "$changed_file"
rm -- "$removed_file"
mkdir -p -- "${added_file%/*}"
printf 'new-content!' > "$added_file"
"$binary" snapshot "$scan_root" --name after > /dev/null

comparison_json=$temporary_root/comparison.json
"$binary" compare before after --root "$scan_root" --format json --json-sort-by absolute-change \
  --output "$comparison_json" > /dev/null

python3 - "$comparison_json" "$scan_root" <<'PY'
import json
import sys
from pathlib import Path

report_path, root_text = sys.argv[1:]
root = Path(root_text)
with open(report_path, encoding="utf-8") as comparison_file:
    report = json.load(comparison_file)

expected_totals = (21, 32, 11)
actual_totals = (
    report["old_total_bytes"],
    report["current_total_bytes"],
    report["total_delta"],
)
if actual_totals != expected_totals:
    raise SystemExit(f"FAIL: unexpected scan totals {actual_totals!r}")
if Path(report["root"]) != root:
    raise SystemExit(f"FAIL: comparison root mismatch: {report['root']!r}")
if report["incomplete_directories"]:
    raise SystemExit(
        "FAIL: temporary fixture was not completely scanned: "
        f"{report['incomplete_directories']!r}"
    )

changes = [
    (
        Path(change["path"]).relative_to(root).as_posix(),
        change["type"],
        change["previous_size"],
        change["current_size"],
        change["delta"],
    )
    for change in report["file_changes"]
]
expected_changes = [
    ("缓存/新文件.bin", "新增", None, 12, 12),
    ("归档/旧文件.bin", "删除", 7, None, -7),
    ("日志/应用.log", "大小变化", 10, 16, 6),
]
if changes != expected_changes:
    raise SystemExit(f"FAIL: unexpected or unsorted file changes: {report['file_changes']!r}")

print("PASS: two real scans report added, removed, and resized files")
print(
    "PASS: comparison JSON readback confirms "
    f"{actual_totals[0]} → {actual_totals[1]} bytes ({actual_totals[2]:+} bytes)"
)
PY
