#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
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
fi

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-scan.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root="$temporary_root/scan"
nested_directory="$scan_root/资料"
mkdir -p -- "$nested_directory"

root_file="$scan_root/说明.txt"
nested_file="$nested_directory/已知大小.bin"
printf 'small-file' > "$root_file"
printf 'large-file-for-scan-smoke' > "$nested_file"

root_size=$(python3 -c 'import os, sys; print(os.stat(sys.argv[1]).st_size)' "$root_file")
nested_size=$(python3 -c 'import os, sys; print(os.stat(sys.argv[1]).st_size)' "$nested_file")
total_size=$((root_size + nested_size))
write_source_manifest() {
  python3 - "$1" "$root_file" "$nested_file" <<'PY'
import hashlib
import json
import os
import sys

manifest_file, *source_files = sys.argv[1:]
manifest = []
for source_file in source_files:
    metadata = os.stat(source_file)
    with open(source_file, "rb") as source:
        digest = hashlib.sha256(source.read()).hexdigest()
    manifest.append(
        {
            "path": source_file,
            "size": metadata.st_size,
            "mtime_ns": metadata.st_mtime_ns,
            "sha256": digest,
        }
    )
with open(manifest_file, "w", encoding="utf-8") as output:
    json.dump(manifest, output, ensure_ascii=False, sort_keys=True)
PY
}

source_manifest_before="$temporary_root/source-files-before.json"
write_source_manifest "$source_manifest_before"

if [[ -z "$binary" ]]; then
  target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
  if [[ "$target_directory" != /* ]]; then
    target_directory="$repository_root/$target_directory"
  fi
  build_log="$temporary_root/cargo-build.log"
  if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound) \
    > "$build_log" 2>&1; then
    cat "$build_log" >&2
    exit 1
  fi
  binary="$target_directory/debug/spacehound"
fi
if [[ ! -f "$binary" || ! -x "$binary" ]]; then
  printf '失败：Spacehound 可执行文件不存在或不可执行：%s\n' "$binary" >&2
  exit 1
fi

snapshot_file="$temporary_root/扫描快照.json"
scan_stderr="$temporary_root/scan.stderr"
scan_output=
if ! scan_output=$("$binary" scan --path "$scan_root" --output "$snapshot_file" 2> "$scan_stderr"); then
  printf '失败：spacehound scan --path 执行失败\n' >&2
  cat "$scan_stderr" >&2
  exit 1
fi

contains() {
  local expected=$1
  if [[ "$scan_output" != *"$expected"* ]]; then
    printf '失败：命令行输出中未包含预期内容：%s\n' "$expected" >&2
    printf '%s\n' "$scan_output" >&2
    exit 1
  fi
}

contains "Spacehound 扫描结果：$scan_root"
contains "总占用 ${total_size} B · 2 个文件 · 2 个目录"
contains "$(printf '  %10s  %s' "${nested_size} B" "$nested_directory")"
contains "$(printf '  %10s  %s' "${nested_size} B" "$nested_file")"
contains "$(printf '  %10s  %s' "${root_size} B" "$root_file")"
contains "快照已保存：$snapshot_file"
if [[ -s "$scan_stderr" ]]; then
  printf '失败：扫描命令输出了非预期的标准错误内容\n' >&2
  cat "$scan_stderr" >&2
  exit 1
fi

python3 - "$snapshot_file" "$scan_root" "$root_file" "$root_size" "$nested_file" "$nested_size" <<'PY'
import json
import sys
from pathlib import Path

snapshot_file, scan_root, root_file, root_size, nested_file, nested_size = sys.argv[1:]
snapshot_path = Path(snapshot_file)
root = Path(scan_root)
if not snapshot_path.is_file() or root in snapshot_path.resolve().parents:
    raise SystemExit("失败：JSON 快照文件不存在或位于扫描目录内")

snapshot = json.loads(snapshot_path.read_text(encoding="utf-8"))
if snapshot["root"] != scan_root:
    raise SystemExit(f"失败：JSON 快照根路径不符合预期：{snapshot['root']!r}")

expected_files = {root_file: int(root_size), nested_file: int(nested_size)}
files = snapshot["files"]
actual_files = {entry["path"]: entry["size"] for entry in files}
if actual_files != expected_files or len(files) != len(expected_files):
    raise SystemExit(f"失败：JSON 快照中的文件路径或大小与预期不符：{files!r}")

expected_directories = {scan_root, str(Path(nested_file).parent)}
directories = snapshot["directories"]
if set(directories) != expected_directories or len(directories) != len(expected_directories):
    raise SystemExit(f"失败：JSON 快照中的目录路径与预期不符：{directories!r}")
if snapshot["incomplete_directories"]:
    raise SystemExit("失败：JSON 快照报告样例目录扫描未完成")

actual_paths = {str(path) for path in root.rglob("*")}
expected_paths = set(expected_files) | (expected_directories - {scan_root})
if actual_paths != expected_paths:
    raise SystemExit(f"失败：扫描改变了样例目录内容：{actual_paths!r}")
PY

source_manifest_after="$temporary_root/source-files-after.json"
write_source_manifest "$source_manifest_after"
if ! cmp -s "$source_manifest_before" "$source_manifest_after"; then
  printf '失败：扫描修改了一个或多个样例文件\n' >&2
  diff -u "$source_manifest_before" "$source_manifest_after" >&2 || true
  exit 1
fi

python3 - "$source_manifest_before" "$source_manifest_after" <<'PY'
import json
import sys

before_file, after_file = sys.argv[1:]
with open(before_file, encoding="utf-8") as source:
    before = json.load(source)
with open(after_file, encoding="utf-8") as source:
    after = json.load(source)
if len(before) != len(after):
    raise SystemExit("失败：扫描前后源文件清单长度不一致")
for before_entry, after_entry in zip(before, after):
    print(
        "通过：源文件内容与修改时间未变："
        f"{before_entry['path']} | SHA-256 {before_entry['sha256']} -> "
        f"{after_entry['sha256']} | mtime_ns {before_entry['mtime_ns']} -> "
        f"{after_entry['mtime_ns']}"
    )
PY

printf '%s\n' "$scan_output"
printf '通过：scan --path 正确报告临时样例的总量和目录排行\n'
printf '通过：scan --path 正确报告每个样例文件的路径和大小\n'
printf '通过：JSON 快照已校验，保存于扫描目录之外且包含样例路径和大小\n'
