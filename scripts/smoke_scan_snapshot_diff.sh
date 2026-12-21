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

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-snapshot-diff.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root=$temporary_root/扫描目录
mkdir -p -- "$scan_root/增长" "$scan_root/缩减" "$scan_root/保持"
printf 'abc' > "$scan_root/增长/扩写.bin"
printf '01234567890' > "$scan_root/缩减/缩小.bin"
printf '0123456789012' > "$scan_root/缩减/删除.bin"
printf '01234567890123456' > "$scan_root/保持/不变.bin"

"$binary" snapshot "$scan_root" --name before

printf 'abcdefgh' > "$scan_root/增长/扩写.bin"
printf 'newfile' > "$scan_root/增长/新增.bin"
printf 'wxyz' > "$scan_root/缩减/缩小.bin"
rm -- "$scan_root/缩减/删除.bin"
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

for name, total in (("before", "44 B"), ("after", "36 B")):
    matches = [line for line in snapshots if f"  {name} · " in line]
    if len(matches) != 1 or "4 个文件" not in matches[0] or f"占用 {total}" not in matches[0]:
        raise SystemExit(f"FAIL: 快照列表缺少预期条目 {name!r}：{snapshots!r}")

expected_summary = "扫描目录净变化：−8 B · 当前总占用 36 B · 之前总占用 44 B"
if not any(line.startswith(expected_summary) for line in comparison):
    raise SystemExit(f"FAIL: 总占用变化不匹配：{comparison!r}")

missing_path = root / "缩减" / "删除.bin"
missing_rows = [line for line in comparison if line.endswith(str(missing_path))]
if len(missing_rows) != 1 or missing_rows[0].split()[0] != "消失":
    raise SystemExit(f"FAIL: 缺失文件应标记为相对基线消失：{comparison!r}")

for directory, delta, current, previous in (
    (root / "增长", "+12 B", "15 B", "3 B"),
    (root / "缩减", "−20 B", "4 B", "24 B"),
):
    rows = [
        line
        for line in comparison
        if line.split("  之前", 1)[0].endswith(str(directory))
    ]
    if len(rows) != 1:
        raise SystemExit(f"FAIL: 比较结果缺少目录 {directory}：{comparison!r}")
    row = rows[0]
    if not all(value in row for value in (delta, "当前", current, "之前", previous)):
        raise SystemExit(f"FAIL: 目录变化不匹配：{row!r}")

print("PASS: 真实扫描保存并列出 before/after 两份具名快照")
print("PASS: CLI 显示增长目录 +12 B、缩减目录 −20 B 和净变化 −8 B")
PY
