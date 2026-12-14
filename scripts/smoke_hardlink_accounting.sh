#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-hardlink-accounting.XXXXXX")
web_pid=
cleanup() {
  if [[ -n "$web_pid" ]]; then
    kill "$web_pid" 2>/dev/null || true
    wait "$web_pid" 2>/dev/null || true
  fi
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
temporary_root=$(cd -- "$temporary_root" && pwd -P)

scan_root="$temporary_root/scan"
outside_root="$temporary_root/outside"
single_scan_root="$temporary_root/single-scan"
single_outside_root="$temporary_root/single-outside"
mkdir -- "$scan_root" "$outside_root" "$single_scan_root" "$single_outside_root"

original="$scan_root/original.bin"
inside_link="$scan_root/inside-link.bin"
independent_copy="$scan_root/independent-copy.bin"
outside_link="$outside_root/outside-link.bin"
expected_source="$temporary_root/expected-source.bin"
single_scan_file="$single_scan_root/only-in-scope.bin"
single_outside_link="$single_outside_root/outside-link.bin"

printf 'spacehound hard-link accounting smoke fixture\n' > "$original"
cp -- "$original" "$expected_source"
ln -- "$original" "$inside_link"
ln -- "$original" "$outside_link"
cp -- "$original" "$independent_copy"
printf 'single in-scope path with an external hard link\n' > "$single_scan_file"
ln -- "$single_scan_file" "$single_outside_link"

source_identity=$(stat --format='%d:%i' -- "$original")
inside_identity=$(stat --format='%d:%i' -- "$inside_link")
copy_identity=$(stat --format='%d:%i' -- "$independent_copy")
outside_link_count=$(stat --format='%h' -- "$outside_link")
[[ "$source_identity" == "$inside_identity" ]] || {
  printf 'FAIL: in-scope link does not share the source identity\n' >&2
  exit 1
}
[[ "$source_identity" != "$copy_identity" ]] || {
  printf 'FAIL: independent copy unexpectedly shares the source identity\n' >&2
  exit 1
}
[[ "$outside_link_count" == 3 ]] || {
  printf 'FAIL: expected three system links, found %s\n' "$outside_link_count" >&2
  exit 1
}
[[ "$(stat --format='%h' -- "$single_scan_file")" == 2 ]] || {
  printf 'FAIL: expected the single-path fixture to have two system links\n' >&2
  exit 1
}

allocated_bytes() {
  local block_count block_size
  read -r block_count block_size < <(stat --format='%b %B' -- "$1")
  printf '%s\n' "$((block_count * block_size))"
}

format_bytes() {
  awk -v bytes="$1" 'BEGIN {
    units[0] = "B"
    units[1] = "KiB"
    units[2] = "MiB"
    units[3] = "GiB"
    units[4] = "TiB"
    value = bytes
    unit = 0
    while (value >= 1024 && unit < 4) {
      value /= 1024
      unit++
    }
    if (unit == 0) {
      printf "%d %s", bytes, units[unit]
    } else {
      printf "%.1f %s", value, units[unit]
    }
  }'
}

contains() {
  local text=$1 expected=$2
  [[ "$text" == *"$expected"* ]] || {
    printf 'FAIL: expected CLI output to contain: %s\n' "$expected" >&2
    printf '%s\n' "$text" >&2
    return 1
  }
}

run_cli() {
  if ! "$binary" "$@" 2> "$temporary_root/cli.stderr"; then
    printf 'FAIL: spacehound %s failed\n' "$*" >&2
    cat "$temporary_root/cli.stderr" >&2
    return 1
  fi
}

build_target="$temporary_root/cargo-target"
if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$build_target" cargo build --release --locked --bin spacehound) \
  > "$temporary_root/cargo-build.log" 2>&1; then
  cat "$temporary_root/cargo-build.log" >&2
  exit 1
fi
binary="$build_target/release/spacehound"

logical_size=$(stat --format='%s' -- "$original")
source_allocated=$(allocated_bytes "$original")
copy_allocated=$(allocated_bytes "$independent_copy")
expected_scan_allocated=$((source_allocated + copy_allocated))
expected_scan_logical=$((logical_size * 3))

scan_output=$(run_cli scan "$scan_root")
contains "$scan_output" "总占用 $(format_bytes "$expected_scan_logical") · 3 个文件"
contains "$scan_output" '目录实际分配空间排行（子树内按文件身份去重；不代表删除后可释放空间）：'
contains "$scan_output" "  $(format_bytes "$expected_scan_allocated")  $scan_root"
contains "$scan_output" '硬链接共享占用（按文件身份识别）：'
contains "$scan_output" '本次扫描范围内发现 1 组'
contains "$scan_output" "共享数据实际占用（同一文件对象只计一次）：$(format_bytes "$source_allocated")（$source_allocated 字节） · 扫描内找到 2 个路径 · 系统报告链接数：3"
contains "$scan_output" '至少 1 个系统链接未在本次扫描中定位；它们可能位于扫描范围外或未完整读取的位置。'
contains "$scan_output" "$original"
contains "$scan_output" "$inside_link"

duplicates_output=$(run_cli duplicates "$scan_root")
contains "$duplicates_output" "· 1 组 · 重复文件占用 $(format_bytes "$expected_scan_logical")"
contains "$duplicates_output" '3 个文件'
contains "$duplicates_output" '硬链接：本组内 2 个路径指向同一文件'
for path in "$original" "$inside_link" "$independent_copy"; do
  contains "$duplicates_output" "$path"
done

links_output=$(run_cli links "$original" --root "$scan_root")
contains "$links_output" '文件系统报告的硬链接总数：3'
contains "$links_output" "共享数据实际占用（同一文件对象只计一次）：$(format_bytes "$source_allocated")（$source_allocated 字节）"
contains "$links_output" '查找目录内找到 2 个同一文件路径：'
contains "$links_output" '文件系统报告有 1 个硬链接未在查找目录内找到。'
contains "$links_output" "$original"
contains "$links_output" "$inside_link"
if [[ "$links_output" == *"$outside_link"* || "$links_output" == *"$independent_copy"* ]]; then
  printf 'FAIL: links command reported an out-of-scope or independent path\n' >&2
  printf '%s\n' "$links_output" >&2
  exit 1
fi

single_path_links_output=$(run_cli links "$single_scan_file" --root "$single_scan_root")
contains "$single_path_links_output" '文件系统报告的硬链接总数：2'
contains "$single_path_links_output" '查找目录内找到 1 个同一文件路径：'
contains "$single_path_links_output" '文件系统报告有 1 个硬链接未在查找目录内找到。'
contains "$single_path_links_output" "$single_scan_file"
if [[ "$single_path_links_output" == *"$single_outside_link"* ]]; then
  printf 'FAIL: links command reported the out-of-scope hard-link path\n' >&2
  printf '%s\n' "$single_path_links_output" >&2
  exit 1
fi

web_port=$(python3 -c 'import socket; listener = socket.socket(); listener.bind(("127.0.0.1", 0)); print(listener.getsockname()[1]); listener.close()')
web_address="127.0.0.1:$web_port"
encoded_original=$(python3 -c 'import sys, urllib.parse; print(urllib.parse.quote(sys.argv[1], safe=""))' "$original")
"$binary" web "$scan_root" --bind "$web_address" > "$temporary_root/web.log" 2>&1 &
web_pid=$!

web_output=
for _ in {1..60}; do
  if web_output=$(
    {
      exec 3<>"/dev/tcp/127.0.0.1/$web_port"
      printf 'GET /hardlinks?path=%s HTTP/1.1\r\nHost: %s\r\nConnection: close\r\n\r\n' \
        "$encoded_original" "$web_address" >&3
      cat <&3
    } 2>/dev/null
  ); then
    break
  fi
  if ! kill -0 "$web_pid" 2>/dev/null; then
    printf 'FAIL: web server exited before returning the hard-link detail page\n' >&2
    cat "$temporary_root/web.log" >&2
    exit 1
  fi
  sleep 0.1
done
contains "$web_output" 'HTTP/1.1 200 OK'
contains "$web_output" '共享数据实际占用（同一文件对象只计一次）：'
contains "$web_output" "$(format_bytes "$source_allocated")（$source_allocated 字节）"
contains "$web_output" '系统链接数（可能包含扫描目录外的路径）：3'
contains "$web_output" '确认路径数：2'
contains "$web_output" "$original"
contains "$web_output" "$inside_link"
if [[ "$web_output" == *"$outside_link"* || "$web_output" == *"$independent_copy"* ]]; then
  printf 'FAIL: hard-link detail page reported an out-of-scope or independent path\n' >&2
  printf '%s\n' "$web_output" >&2
  exit 1
fi
allocation_line="共享数据实际占用（同一文件对象只计一次）：$(format_bytes "$source_allocated")（$source_allocated 字节）"
allocation_count=$(printf '%s\n' "$web_output" | grep -Fo -- "$allocation_line" | wc -l | tr -d ' ')
[[ "$allocation_count" == 1 ]] || {
  printf 'FAIL: expected shared allocation to appear once, found %s occurrences\n' "$allocation_count" >&2
  printf '%s\n' "$web_output" >&2
  exit 1
}

cmp -s -- "$original" "$expected_source" || {
  printf 'FAIL: original source changed during CLI inspection\n' >&2
  exit 1
}

printf 'PASS: scan deduplicates allocated bytes by file identity (%s bytes)\n' "$expected_scan_allocated"
printf 'PASS: duplicates groups the two hard links and independent copy together\n'
printf 'PASS: links scopes paths and reports one out-of-scope system link\n'
printf 'PASS: links explicitly reports one unlocated link for a one-path scan scope\n'
printf 'PASS: web reports shared allocation once (%s bytes) and in-scope paths only\n' "$source_allocated"
printf 'PASS: original source remains unchanged\n'
