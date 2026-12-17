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
    configured_binary=$binary
    binary=$PWD/$configured_binary
    if [[ ! -x "$binary" && "$configured_binary" == target/* ]]; then
      target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
      if [[ "$target_directory" != /* ]]; then
        target_directory=$repository_root/$target_directory
      fi
      binary=$target_directory/${configured_binary#target/}
    fi
  fi
  if [[ ! -x "$binary" ]]; then
    printf '错误：Spacehound 可执行文件不存在或不可执行：%s\n' "$binary" >&2
    exit 1
  fi
else
  target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
  if [[ "$target_directory" != /* ]]; then
    target_directory=$repository_root/$target_directory
  fi
  if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound); then
    printf '错误：Spacehound 构建失败。\n' >&2
    exit 1
  fi
  binary=$target_directory/debug/spacehound
fi

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-directory-snapshot-diff.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root=$temporary_root/扫描目录
mkdir -p -- "$scan_root/增长" "$scan_root/缩减" "$scan_root/待删除" "$scan_root/保持"
printf 'abc' > "$scan_root/增长/扩写.bin"
printf '01234567890' > "$scan_root/缩减/缩小.bin"
printf 'deleted' > "$scan_root/待删除/旧文件.bin"
printf 'same' > "$scan_root/保持/不变.bin"

"$binary" snapshot "$scan_root" --name before > /dev/null

printf '%0128d' 0 | tr '0' 'x' > "$scan_root/增长/扩写.bin"
printf '%0256d' 0 | tr '0' 'n' > "$scan_root/增长/新增.bin"
printf 'xy' > "$scan_root/缩减/缩小.bin"
rm -rf -- "$scan_root/待删除"
mkdir -p -- "$scan_root/新增目录"
printf '%032d' 0 | tr '0' 'z' > "$scan_root/新增目录/新文件.bin"

"$binary" snapshot "$scan_root" --name after > /dev/null

comparison_json=$temporary_root/comparison.json
"$binary" compare before after --root "$scan_root" --format json \
  --output "$comparison_json" > /dev/null

python3 - "$comparison_json" "$scan_root" <<'PY'
import json
import sys
from pathlib import Path

report_path, root_text = sys.argv[1:]
root = Path(root_text)
with open(report_path, encoding="utf-8") as comparison_file:
    report = json.load(comparison_file)

expected_totals = (25, 422, 397)
actual_totals = (
    report["old_total_bytes"],
    report["current_total_bytes"],
    report["total_delta"],
)
if actual_totals != expected_totals:
    raise SystemExit(f"FAIL: 总占用变化不匹配：{actual_totals!r}")
if Path(report["root"]) != root:
    raise SystemExit(f"FAIL: 比较根目录不匹配：{report['root']!r}")
if report["incomplete_directories"]:
    raise SystemExit(
        "FAIL: 临时目录未完整扫描："
        f"{report['incomplete_directories']!r}"
    )

file_changes = {
    Path(change["path"]).relative_to(root).as_posix(): (
        change["type"],
        change["previous_size"],
        change["current_size"],
        change["delta"],
    )
    for change in report["file_changes"]
}
expected_file_changes = {
    "增长/新增.bin": ("新增", None, 256, 256),
    "增长/扩写.bin": ("大小变化", 3, 128, 125),
    "新增目录/新文件.bin": ("新增", None, 32, 32),
    "缩减/缩小.bin": ("大小变化", 11, 2, -9),
    "待删除/旧文件.bin": ("删除", 7, None, -7),
}
if file_changes != expected_file_changes:
    raise SystemExit(f"FAIL: 文件变化不匹配：{file_changes!r}")

directory_changes = {
    Path(change["path"]).relative_to(root).as_posix(): (
        change["type"],
        change["previous_size"],
        change["current_size"],
        change["delta"],
    )
    for change in report["directories"]
}
expected_directory_changes = {
    ".": ("修改", 25, 422, 397),
    "增长": ("修改", 3, 384, 381),
    "新增目录": ("新增", 0, 32, 32),
    "缩减": ("修改", 11, 2, -9),
    "待删除": ("删除", 7, 0, -7),
}
if directory_changes != expected_directory_changes:
    raise SystemExit(f"FAIL: 目录变化不匹配：{directory_changes!r}")

print("PASS: JSON totals and added, removed, and resized file changes match")
print("PASS: JSON reports added, removed, and resized directory totals")
PY

unchanged_output=$temporary_root/unchanged.txt
"$binary" compare after after --root "$scan_root" > "$unchanged_output"
if ! rg -Fq '（没有文件新增、删除或大小变化）' "$unchanged_output"; then
  printf 'FAIL: 相同快照比较未显示无变化提示。\n' >&2
  cat "$unchanged_output" >&2
  exit 1
fi

missing_snapshot_output=$temporary_root/missing-snapshot.txt
if "$binary" compare before missing --root "$scan_root" > "$missing_snapshot_output" 2>&1; then
  printf 'FAIL: 不存在的具名快照意外比较成功。\n' >&2
  exit 1
fi
if ! rg -Fq '未找到扫描目录' "$missing_snapshot_output"; then
  printf 'FAIL: 缺失快照错误未说明扫描目录：\n' >&2
  cat "$missing_snapshot_output" >&2
  exit 1
fi

printf 'PASS: identical snapshots show the no-file-changes message\n'
printf 'PASS: missing named snapshots report the scan root clearly\n'
