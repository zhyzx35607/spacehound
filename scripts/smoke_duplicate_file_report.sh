#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-duplicate-report.XXXXXX")
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
temporary_root=$(cd -- "$temporary_root" && pwd -P)

scan_root="$temporary_root/scan"
mkdir -- "$scan_root"

duplicate_source="$scan_root/duplicate-source.bin"
duplicate_copy="$scan_root/duplicate-copy.bin"
unique_file="$scan_root/unique-large.bin"
duplicate_size=$((2 * 1024 * 1024))

dd if=/dev/zero of="$duplicate_source" bs="$duplicate_size" count=1 status=none
cp -- "$duplicate_source" "$duplicate_copy"
dd if=/dev/zero of="$unique_file" bs="$duplicate_size" count=1 status=none
printf 'U' | dd of="$unique_file" bs=1 conv=notrunc status=none

for fixture in "$duplicate_source" "$duplicate_copy" "$unique_file"; do
  fixture_size=$(stat --format='%s' -- "$fixture")
  [[ "$fixture_size" == "$duplicate_size" ]] || {
    printf 'FAIL: fixture %s is %s bytes, expected %s\n' \
      "$fixture" "$fixture_size" "$duplicate_size" >&2
    exit 1
  }
done
cmp -- "$duplicate_source" "$duplicate_copy" || {
  printf 'FAIL: duplicate fixture files do not have identical content\n' >&2
  exit 1
}
if cmp -s -- "$duplicate_source" "$unique_file"; then
  printf 'FAIL: unique fixture unexpectedly has duplicate content\n' >&2
  exit 1
fi

build_target="$temporary_root/cargo-target"
if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$build_target" cargo build --release --locked --bin spacehound) \
  > "$temporary_root/cargo-build.log" 2>&1; then
  cat "$temporary_root/cargo-build.log" >&2
  exit 1
fi
binary="$build_target/release/spacehound"

duplicates_output=
if ! duplicates_output=$("$binary" duplicates "$scan_root" 2> "$temporary_root/cli.stderr"); then
  printf 'FAIL: spacehound duplicates failed\n' >&2
  cat "$temporary_root/cli.stderr" >&2
  exit 1
fi

contains() {
  local expected=$1
  [[ "$duplicates_output" == *"$expected"* ]] || {
    printf 'FAIL: expected CLI output to contain: %s\n' "$expected" >&2
    printf '%s\n' "$duplicates_output" >&2
    exit 1
  }
}

contains "重复文件扫描：$scan_root · 1 组 · 重复文件占用 4.0 MiB · 可释放空间 2.0 MiB"
contains "第 1 组：2 个文件 · 单个 2.0 MiB · 文件占用合计 4.0 MiB · 可释放 2.0 MiB"
contains "$duplicate_source"
contains "$duplicate_copy"

if [[ "$duplicates_output" == *"$unique_file"* ]]; then
  printf 'FAIL: unique large file was reported as a duplicate\n' >&2
  printf '%s\n' "$duplicates_output" >&2
  exit 1
fi

printf 'PASS: duplicate group reports two 2 MiB files and 2.0 MiB reclaimable\n'
printf 'PASS: non-duplicate 2 MiB file is excluded from duplicate groups\n'
