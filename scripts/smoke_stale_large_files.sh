#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C.UTF-8

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-stale-large-files.XXXXXX")
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
temporary_root=$(cd -- "$temporary_root" && pwd -P)

scan_root="$temporary_root/scan"
mkdir -- "$scan_root"

large_old="$scan_root/large-old.bin"
medium_old="$scan_root/medium-old.bin"
minimum_old="$scan_root/minimum-old.bin"
below_minimum_old="$scan_root/below-minimum-old.bin"
large_recent="$scan_root/large-recent.bin"

truncate -s 65536 -- "$large_old"
dd if=/dev/urandom of="$medium_old" bs=4096 count=8 status=none
dd if=/dev/urandom of="$minimum_old" bs=4096 count=4 status=none
dd if=/dev/urandom of="$below_minimum_old" bs=4096 count=3 status=none
dd if=/dev/urandom of="$large_recent" bs=4096 count=16 status=none

touch -d '90 days ago' -- "$large_old"
touch -d '45 days ago' -- "$medium_old"
touch -d '31 days ago' -- "$minimum_old"
touch -d '90 days ago' -- "$below_minimum_old"
touch -d '10 days ago' -- "$large_recent"

build_target="$temporary_root/cargo-target"
if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$build_target" cargo build --release --locked --bin spacehound) \
  > "$temporary_root/cargo-build.log" 2>&1; then
  cat "$temporary_root/cargo-build.log" >&2
  exit 1
fi
binary="$build_target/release/spacehound"

stale_output=
if ! stale_output=$("$binary" stale-large-files "$scan_root" --min-size 16384 --min-age-days 30 2> "$temporary_root/cli.stderr"); then
  printf 'FAIL: spacehound stale-large-files failed\n' >&2
  cat "$temporary_root/cli.stderr" >&2
  exit 1
fi

contains() {
  local expected=$1
  [[ "$stale_output" == *"$expected"* ]] || {
    printf 'FAIL: expected CLI output to contain: %s\n' "$expected" >&2
    printf '%s\n' "$stale_output" >&2
    exit 1
  }
}

contains '3 个符合条件的文件'
contains '按系统报告分配空间从大到小排序；该值仅作潜在回收空间参考；不会删除文件'
for fixture in "$large_old" "$medium_old" "$minimum_old"; do
  contains "$fixture"
done

for fixture in "$below_minimum_old" "$large_recent"; do
  if [[ "$stale_output" == *"$fixture"* ]]; then
    printf 'FAIL: ineligible file was reported: %s\n' "$fixture" >&2
    printf '%s\n' "$stale_output" >&2
    exit 1
  fi
done

line_for_path() {
  local fixture=$1 line_number
  line_number=$(printf '%s\n' "$stale_output" | grep -Fn -- "$fixture" | cut -d: -f1)
  printf '%s\n' "$line_number"
}

large_line=$(line_for_path "$large_old")
medium_line=$(line_for_path "$medium_old")
minimum_line=$(line_for_path "$minimum_old")
if ! ((medium_line < minimum_line && minimum_line < large_line)); then
  printf 'FAIL: eligible files are not ordered by allocated size descending\n' >&2
  printf '%s\n' "$stale_output" >&2
  exit 1
fi

printf '%s\n' "$stale_output"
printf 'PASS: minimum size and stale-age filters include only qualifying files\n'
printf 'PASS: eligible files are ordered by allocated size descending\n'
