#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
binary=
if [[ $# -gt 0 ]]; then
  if [[ $# -ne 2 || "$1" != --binary ]]; then
    printf 'Usage: %s [--binary <spacehound>]\n' "$0" >&2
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

root_size=$(stat --format='%s' -- "$root_file")
nested_size=$(stat --format='%s' -- "$nested_file")
total_size=$((root_size + nested_size))
source_hashes_before=$(sha256sum -- "$root_file" "$nested_file")
source_metadata_before=$(stat --format='%n %s %y' -- "$root_file" "$nested_file")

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
  printf 'FAIL: Spacehound binary is not executable: %s\n' "$binary" >&2
  exit 1
fi

snapshot_file="$temporary_root/扫描快照.json"
scan_stderr="$temporary_root/scan.stderr"
scan_output=
if ! scan_output=$("$binary" scan --path "$scan_root" --output "$snapshot_file" 2> "$scan_stderr"); then
  printf 'FAIL: spacehound scan --path failed\n' >&2
  cat "$scan_stderr" >&2
  exit 1
fi

contains() {
  local expected=$1
  if [[ "$scan_output" != *"$expected"* ]]; then
    printf 'FAIL: expected CLI output to contain: %s\n' "$expected" >&2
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
  printf 'FAIL: scan emitted unexpected stderr\n' >&2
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
    raise SystemExit("FAIL: JSON snapshot is missing or stored inside the scan root")

snapshot = json.loads(snapshot_path.read_text(encoding="utf-8"))
if snapshot["root"] != scan_root:
    raise SystemExit(f"FAIL: unexpected JSON snapshot root: {snapshot['root']!r}")

expected_files = {root_file: int(root_size), nested_file: int(nested_size)}
files = snapshot["files"]
actual_files = {entry["path"]: entry["size"] for entry in files}
if actual_files != expected_files or len(files) != len(expected_files):
    raise SystemExit(f"FAIL: unexpected JSON snapshot files or sizes: {files!r}")

expected_directories = {scan_root, str(Path(nested_file).parent)}
directories = snapshot["directories"]
if set(directories) != expected_directories or len(directories) != len(expected_directories):
    raise SystemExit(f"FAIL: unexpected JSON snapshot directories: {directories!r}")
if snapshot["incomplete_directories"]:
    raise SystemExit("FAIL: JSON snapshot reports an incomplete fixture scan")

actual_paths = {str(path) for path in root.rglob("*")}
expected_paths = set(expected_files) | (expected_directories - {scan_root})
if actual_paths != expected_paths:
    raise SystemExit(f"FAIL: scan changed the fixture directory contents: {actual_paths!r}")
PY

source_hashes_after=$(sha256sum -- "$root_file" "$nested_file")
source_metadata_after=$(stat --format='%n %s %y' -- "$root_file" "$nested_file")
if [[ "$source_hashes_after" != "$source_hashes_before" || "$source_metadata_after" != "$source_metadata_before" ]]; then
  printf 'FAIL: scan modified one or more fixture files\n' >&2
  diff -u <(printf '%s\n' "$source_hashes_before" "$source_metadata_before") \
    <(printf '%s\n' "$source_hashes_after" "$source_metadata_after") >&2 || true
  exit 1
fi

printf '%s\n' "$scan_output"
printf 'PASS: scan --path reports the temporary fixture totals and directory ranking\n'
printf 'PASS: scan --path reports each fixture file path and size\n'
printf 'PASS: JSON snapshot is outside the scan root and contains the fixture paths and sizes\n'
printf 'PASS: scan --path leaves fixture contents and modification times unchanged\n'
