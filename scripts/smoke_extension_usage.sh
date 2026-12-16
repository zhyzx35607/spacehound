#!/usr/bin/env bash
set -euo pipefail

script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
repository_root=$(CDPATH='' cd -- "$script_dir/.." && pwd -P)
export TMPDIR="${TMPDIR:-/tmp}"
temporary_root=$(mktemp -d "$TMPDIR/spacehound-extension-usage.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

export CARGO_TARGET_DIR="$temporary_root/cargo-target"
build_log="$temporary_root/cargo-build.log"
if ! (cd -- "$repository_root" && cargo build --quiet --locked --bin spacehound) > "$build_log" 2>&1; then
  cat "$build_log" >&2
  exit 1
fi
binary="$CARGO_TARGET_DIR/debug/spacehound"
if [[ ! -x "$binary" ]]; then
  printf '失败：Spacehound 可执行文件不存在或不可执行：%s\n' "$binary" >&2
  exit 1
fi

scan_root="$temporary_root/中文扫描 样例"
mkdir -p -- "$scan_root/媒体/甲" "$scan_root/媒体/乙" "$scan_root/图片" "$scan_root/文档"
fixture_paths=(
  "$scan_root/媒体/最大.MP4"
  "$scan_root/媒体/甲/同尺寸.mp4"
  "$scan_root/媒体/乙/同尺寸.mp4"
  "$scan_root/图片/旅行.png"
  "$scan_root/文档/说明.txt"
  "$scan_root/文档/压缩包.bin"
  "$scan_root/无扩展名"
)
fixture_sizes=(30 20 20 15 10 26 5)
for index in "${!fixture_paths[@]}"; do
  head -c "${fixture_sizes[$index]}" /dev/zero > "${fixture_paths[$index]}"
done

write_source_manifest() {
  python3 - "$1" "${fixture_paths[@]}" <<'PY'
import hashlib
import json
import os
import sys

manifest_path, *source_paths = sys.argv[1:]
manifest = []
for source_path in source_paths:
    metadata = os.stat(source_path)
    with open(source_path, "rb") as source:
        digest = hashlib.sha256(source.read()).hexdigest()
    manifest.append(
        {
            "path": source_path,
            "size": metadata.st_size,
            "mtime_ns": metadata.st_mtime_ns,
            "sha256": digest,
        }
    )
with open(manifest_path, "w", encoding="utf-8") as output:
    json.dump(manifest, output, ensure_ascii=False, sort_keys=True)
PY
}

source_manifest_before="$temporary_root/source-files-before.json"
write_source_manifest "$source_manifest_before"
filtered_csv="$temporary_root/mp4-files.csv"
filtered_output="$temporary_root/mp4-output.txt"
sorted_csv="$temporary_root/extensions-sorted.csv"
"$binary" types "$scan_root" --extension .MP4 --files-export "$filtered_csv" > "$filtered_output"
"$binary" types "$scan_root" --format csv --sort extension > "$sorted_csv"

python3 - "$scan_root" "$filtered_csv" "$filtered_output" "$sorted_csv" <<'PY'
import csv
import io
import sys
from pathlib import Path

scan_root, filtered_csv, filtered_output, sorted_csv = sys.argv[1:]
scan_root = Path(scan_root)
headers = ["统计行", "扫描范围", "扩展名", "文件数", "占用字节", "占比", "文件路径"]
filtered_data = Path(filtered_csv).read_bytes()
if not filtered_data.startswith(b"\xef\xbb\xbf"):
    raise SystemExit("失败：扩展名筛选 CSV 缺少 UTF-8 BOM")
filtered_rows = list(
    csv.DictReader(io.StringIO(filtered_data.decode("utf-8-sig"), newline=""))
)
if (list(filtered_rows[0].keys()) if filtered_rows else []) != headers:
    raise SystemExit("失败：扩展名筛选 CSV 列名不符合预期")
expected_paths = {
    str(scan_root / "媒体" / "最大.MP4"),
    str(scan_root / "媒体" / "甲" / "同尺寸.mp4"),
    str(scan_root / "媒体" / "乙" / "同尺寸.mp4"),
}
summary_rows = [row for row in filtered_rows if row["统计行"] == "汇总"]
file_rows = [row for row in filtered_rows if row["统计行"] == "文件"]
if len(filtered_rows) != 4 or len(summary_rows) != 1 or len(file_rows) != 3:
    raise SystemExit(f"失败：筛选 CSV 行数不符合预期：{filtered_rows!r}")
summary = summary_rows[0]
if (
    summary["扫描范围"],
    summary["扩展名"],
    summary["文件数"],
    summary["占用字节"],
) != (str(scan_root), ".mp4", "3", "70"):
    raise SystemExit(f"失败：扩展名汇总 CSV 不符合预期：{summary!r}")
if {row["文件路径"] for row in file_rows} != expected_paths:
    raise SystemExit(f"失败：扩展名 CSV 文件路径不符合预期：{file_rows!r}")
if any(row["扩展名"] != ".mp4" for row in filtered_rows):
    raise SystemExit(f"失败：扩展名筛选包含其他类型：{filtered_rows!r}")
filtered_text = Path(filtered_output).read_text(encoding="utf-8")
if ".mp4" not in filtered_text or ".png" in filtered_text or "说明.txt" in filtered_text:
    raise SystemExit(f"失败：CLI 扩展名筛选输出不正确：{filtered_text}")

sorted_data = Path(sorted_csv).read_bytes()
if not sorted_data.startswith(b"\xef\xbb\xbf"):
    raise SystemExit("失败：排序 CSV 缺少 UTF-8 BOM")
sorted_rows = list(
    csv.DictReader(io.StringIO(sorted_data.decode("utf-8-sig"), newline=""))
)
if [row["扩展名"] for row in sorted_rows] != [
    ".bin",
    ".mp4",
    ".png",
    ".txt",
    "[无扩展名]",
]:
    raise SystemExit(f"失败：扩展名升序结果不符合预期：{sorted_rows!r}")
print("通过：CLI 大小写无关扩展名筛选、扩展名排序及完整文件 CSV 导出")
PY

python3 "$script_dir/smoke_filetype_usage.py"

source_manifest_after="$temporary_root/source-files-after.json"
write_source_manifest "$source_manifest_after"
if ! cmp -s "$source_manifest_before" "$source_manifest_after"; then
  printf '失败：冒烟检查修改了一个或多个源文件\n' >&2
  diff -u "$source_manifest_before" "$source_manifest_after" >&2 || true
  exit 1
fi
printf '通过：源文件 SHA-256、大小和修改时间保持不变\n'
