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

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-current-head-ci-recovery.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root=$temporary_root/扫描目录
removed_directory=$scan_root/删除的空目录
added_directory=$scan_root/新增的空目录
resized_file=$scan_root/文件变化/扩写.bin
removed_file=$scan_root/文件变化/删除.bin
added_file=$scan_root/文件变化/新增.bin
mkdir -p -- "$removed_directory" "${resized_file%/*}"
printf 'abc' > "$resized_file"
printf 'removed' > "$removed_file"

"$binary" snapshot "$scan_root" --name before

rm -- "$removed_file"
printf 'abcdefgh' > "$resized_file"
printf 'added!' > "$added_file"
rmdir -- "$removed_directory"
mkdir -- "$added_directory"

"$binary" snapshot "$scan_root" --name after

snapshots_output=$temporary_root/snapshots.txt
"$binary" snapshots "$scan_root" | tee "$snapshots_output"

comparison_output=$temporary_root/comparison.txt
"$binary" compare before after --root "$scan_root" | tee "$comparison_output"

python3 - "$snapshots_output" "$comparison_output" "$scan_root" <<'PY'
import sys
from pathlib import Path

snapshots_path, comparison_path, root_text = sys.argv[1:]
root = Path(root_text)
snapshots = Path(snapshots_path).read_text(encoding="utf-8").splitlines()
comparison = Path(comparison_path).read_text(encoding="utf-8").splitlines()

for name, total in (("before", "10 B"), ("after", "14 B")):
    matches = [line for line in snapshots if f"  {name} · " in line]
    if len(matches) != 1 or "2 个文件" not in matches[0] or f"占用 {total}" not in matches[0]:
        raise SystemExit(f"失败：快照列表缺少预期条目 {name!r}：{snapshots!r}")

expected_summary = "扫描目录净变化：+4 B · 当前总占用 14 B · 之前总占用 10 B"
if not any(line.startswith(expected_summary) for line in comparison):
    raise SystemExit(f"失败：总占用变化不匹配：{comparison!r}")

for path, status in ((root / "新增的空目录", "新增"), (root / "删除的空目录", "删除")):
    if not any(str(path) in line and f"状态 {status}" in line for line in comparison):
        raise SystemExit(f"失败：比较结果未报告{status}空目录 {path}：{comparison!r}")

expected_changes = (
    (root / "文件变化/新增.bin", ["新增", "—", "6", "+6"]),
    (root / "文件变化/删除.bin", ["删除", "7", "—", "-7"]),
    (root / "文件变化/扩写.bin", ["大小变化", "3", "8", "+5"]),
)
for path, expected_prefix in expected_changes:
    rows = [line.strip().split(maxsplit=4) for line in comparison if line.strip().endswith(str(path))]
    if rows != [expected_prefix + [str(path)]]:
        raise SystemExit(f"失败：文件变化不匹配 {path}：{rows!r}")

print("通过：两次真实目录扫描生成并列出 before/after 具名快照")
print("通过：中文差异结果包含空目录新增/删除及文件新增/删除/大小变化")
PY
