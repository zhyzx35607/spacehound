#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
TMPDIR=$(CDPATH='' cd -- "${TMPDIR:-/tmp}" && pwd -P)
export TMPDIR
temporary_root=$(mktemp -d "$TMPDIR/spacehound-file-type-usage-recovery.XXXXXX")
trap 'rm -rf -- "$temporary_root"' EXIT

binary=
if [[ $# -gt 0 ]]; then
  if [[ $# -ne 2 || "$1" != --binary ]]; then
    printf '用法：%s [--binary <spacehound>]\n' "$0" >&2
    exit 2
  fi
  binary=$2
  if [[ "$binary" != /* ]]; then
    binary="$PWD/$binary"
  fi
else
  export CARGO_TARGET_DIR="$temporary_root/cargo-target"
  (cd -- "$repository_root" && cargo build --quiet --locked --bin spacehound)
  binary="$CARGO_TARGET_DIR/debug/spacehound"
fi

if [[ ! -x "$binary" ]]; then
  printf '失败：Spacehound 可执行文件不存在或不可执行：%s\n' "$binary" >&2
  exit 1
fi

scan_root="$temporary_root/中文文件类型样例"
mkdir -p -- "$scan_root/媒体" "$scan_root/文档"
printf '%070d' 0 > "$scan_root/媒体/影片.MP4"
printf '%030d' 0 > "$scan_root/媒体/片段.mp4"
printf '%020d' 0 > "$scan_root/文档/说明.txt"
printf '%05d' 0 > "$scan_root/README"

"$binary" types "$scan_root" --format csv > "$temporary_root/types.csv"

python3 - "$scan_root" "$temporary_root/types.csv" <<'PY'
import csv
import io
import sys
from pathlib import Path

scan_root, csv_path = sys.argv[1:]
data = Path(csv_path).read_bytes()
if not data.startswith(b"\xef\xbb\xbf"):
    raise SystemExit("失败：文件类型汇总 CSV 缺少 UTF-8 BOM")

rows = list(csv.reader(io.StringIO(data.decode("utf-8-sig"), newline=""), strict=True))
expected = [
    ["扫描范围", "扩展名", "文件数", "占用字节", "占比"],
    [scan_root, ".mp4", "2", "100", "80.00%"],
    [scan_root, ".txt", "1", "20", "16.00%"],
    [scan_root, "[无扩展名]", "1", "5", "4.00%"],
]
if rows != expected:
    raise SystemExit(f"失败：真实扫描的文件类型用量与预期不符\n预期：{expected!r}\n实际：{rows!r}")

print("通过：真实临时目录扫描的扩展名、文件数、逻辑字节数和占比均符合预期")
PY
