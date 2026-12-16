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

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-scan-report.XXXXXX")
temporary_root=$(cd -- "$temporary_root" && pwd -P)
trap 'rm -rf -- "$temporary_root"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root="$temporary_root/扫描目录"
fixture_directory="$scan_root/資料"
mkdir -p -- "$fixture_directory"

small_file="$fixture_directory/便箋.txt"
medium_file="$fixture_directory/読書.md"
largest_file="$fixture_directory/最大.bin"
head -c 19 /dev/zero > "$small_file"
head -c 31 /dev/zero > "$medium_file"
head -c 47 /dev/zero > "$largest_file"

report_file="$temporary_root/report.json"
if [[ -z "$binary" ]]; then
  target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
  if [[ "$target_directory" != /* ]]; then
    target_directory="$repository_root/$target_directory"
  fi
  binary="$target_directory/debug/spacehound"
  if [[ ! -x "$binary" ]]; then
    build_log="$temporary_root/cargo-build.log"
    if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound) \
      > "$build_log" 2>&1; then
      cat "$build_log" >&2
      exit 1
    fi
  fi
fi
if [[ ! -f "$binary" || ! -x "$binary" ]]; then
  printf 'FAIL: Spacehound executable not found or not executable: %s\n' "$binary" >&2
  exit 1
fi

if ! "$binary" scan "$scan_root" --save-report "$report_file" \
  > "$temporary_root/scan.stdout" 2> "$temporary_root/scan.stderr"; then
  cat "$temporary_root/scan.stderr" >&2
  printf 'FAIL: spacehound scan --save-report failed\n' >&2
  exit 1
fi
if ! report_output=$("$binary" report "$report_file" 2> "$temporary_root/report.stderr"); then
  cat "$temporary_root/report.stderr" >&2
  printf 'FAIL: spacehound report failed\n' >&2
  exit 1
fi
if [[ -s "$temporary_root/report.stderr" ]]; then
  cat "$temporary_root/report.stderr" >&2
  printf 'FAIL: spacehound report wrote unexpected stderr\n' >&2
  exit 1
fi

assert_contains() {
  local expected=$1
  if [[ "$report_output" != *"$expected"* ]]; then
    printf 'FAIL: report output did not include: %s\n' "$expected" >&2
    printf '%s\n' "$report_output" >&2
    exit 1
  fi
}

assert_contains '目录占用排行：'
assert_contains "  $fixture_directory：97 B（97 字节）"
assert_contains '文件类型汇总（按占用从高到低）：'
assert_contains '.txt：1 个文件，19 B（19 字节）'
assert_contains '.md：1 个文件，31 B（31 字节）'
assert_contains '.bin：1 个文件，47 B（47 字节）'
assert_contains '大文件排行：'
assert_contains "  $largest_file：47 B（47 字节）"

printf '%s\n' "$report_output"
printf 'PASS: scan --save-report and report show directory, type, and largest-file summaries\n'
