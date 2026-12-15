#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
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

scan_stderr="$temporary_root/scan.stderr"
scan_output=
if ! scan_output=$("$binary" scan --path "$scan_root" 2> "$scan_stderr"); then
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
if [[ -s "$scan_stderr" ]]; then
  printf 'FAIL: scan emitted unexpected stderr\n' >&2
  cat "$scan_stderr" >&2
  exit 1
fi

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
printf 'PASS: scan --path leaves fixture contents and modification times unchanged\n'
