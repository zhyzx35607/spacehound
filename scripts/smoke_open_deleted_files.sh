#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C.UTF-8

if [[ "$(uname -s)" != Linux ]]; then
  printf '跳过：open-deleted 冒烟测试仅支持 Linux。\n'
  exit 0
fi

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-open-deleted.XXXXXX")
child_pid=
release_file="$temporary_root/release-child"
cleanup() {
  if [[ -n "$child_pid" ]]; then
    : > "$release_file"
    wait "$child_pid" 2>/dev/null || true
  fi
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT

deleted_file="$temporary_root/held-open.bin"
ready_file="$temporary_root/child-ready"

build_target=${CARGO_TARGET_DIR:-"$temporary_root/cargo-target"}
printf '$ CARGO_TARGET_DIR=%q cargo build --locked --bin spacehound\n' "$build_target"
if (cd -- "$repository_root" && CARGO_TARGET_DIR="$build_target" cargo build --locked --bin spacehound) \
  > "$temporary_root/cargo-build.log" 2>&1; then
  build_status=0
else
  build_status=$?
fi
cat "$temporary_root/cargo-build.log"
printf '退出码：%d\n' "$build_status"
if [[ "$build_status" -ne 0 ]]; then
  exit "$build_status"
fi
binary="$build_target/debug/spacehound"

bash -c '
  set -euo pipefail
  deleted_file=$1
  ready_file=$2
  release_file=$3
  dd if=/dev/zero of="$deleted_file" bs=4096 count=256 conv=fsync status=none
  exec 3<>"$deleted_file"
  exec 4<>"$deleted_file"
  rm -- "$deleted_file"
  : > "$ready_file"
  while [[ ! -e "$release_file" ]]; do
    sleep 0.05
  done
' _ "$deleted_file" "$ready_file" "$release_file" &
child_pid=$!

for _ in {1..100}; do
  [[ -e "$ready_file" ]] && break
  if ! kill -0 "$child_pid" 2>/dev/null; then
    printf 'FAIL：持有文件的测试子进程提前退出。\n' >&2
    exit 1
  fi
  sleep 0.05
done
if [[ ! -e "$ready_file" ]]; then
  printf 'FAIL：等待测试子进程删除文件目录项超时。\n' >&2
  exit 1
fi

read -r logical_size allocated_blocks block_size < <(stat --dereference --format='%s %b %B' "/proc/$child_pid/fd/3")
allocated_size=$((allocated_blocks * block_size))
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
print_smoke_report() {
  local report_file=$1
  awk -v target="$deleted_file" '
    index($0, "原路径：" target) {
      in_target = 1
      print
      next
    }
    in_target {
      if ($0 == "") {
        in_target = 0
      }
      print
      next
    }
    NR == 1 || /只读扫描 Linux 进程文件描述符/ || /范围限制：/ || /读取受限：/ || /发现 [0-9]+ 个已删除普通文件对象/ || /当前可观察范围内未发现/ || /排查建议：/ {
      print
    }
  ' "$report_file"
}
logical_display="$(format_bytes "$logical_size")（$logical_size 字节）"
allocated_display="$(format_bytes "$allocated_size")（$allocated_size 字节）"

printf '$ %q open-deleted --path %q\n' "$binary" "$temporary_root"
open_output_file="$temporary_root/open-deleted.stdout"
if "$binary" open-deleted --path "$temporary_root" > "$open_output_file" 2> "$temporary_root/cli.stderr"; then
  open_status=0
else
  open_status=$?
fi
print_smoke_report "$open_output_file"
if [[ -s "$temporary_root/cli.stderr" ]]; then
  cat "$temporary_root/cli.stderr" >&2
fi
printf '退出码：%d\n' "$open_status"
if [[ "$open_status" -ne 0 ]]; then
  exit "$open_status"
fi

contains() {
  local text=$1 expected=$2
  [[ "$text" == *"$expected"* ]] || {
    printf 'FAIL：输出缺少预期内容：%s\n' "$expected" >&2
    return 1
  }
}
contains "$(cat "$open_output_file")" "原路径：$deleted_file"
contains "$(cat "$open_output_file")" "PID $child_pid（"
contains "$(cat "$open_output_file")" "逻辑大小：$logical_display"
contains "$(cat "$open_output_file")" "实际分配空间：$allocated_display"
contains "$(cat "$open_output_file")" '文件描述符：3, 4'
path_occurrences=$(grep -Fc "原路径：$deleted_file" "$open_output_file")
[[ "$path_occurrences" -eq 1 ]] || {
  printf 'FAIL：同一文件对象应只列出一次，实际找到 %s 条路径记录。\n' "$path_occurrences" >&2
  exit 1
}

: > "$release_file"
wait "$child_pid"
child_pid=

printf '$ %q open-deleted --path %q\n' "$binary" "$temporary_root"
closed_output_file="$temporary_root/open-deleted-closed.stdout"
if "$binary" open-deleted --path "$temporary_root" > "$closed_output_file" 2> "$temporary_root/closed.stderr"; then
  closed_status=0
else
  closed_status=$?
fi
print_smoke_report "$closed_output_file"
if [[ -s "$temporary_root/closed.stderr" ]]; then
  cat "$temporary_root/closed.stderr" >&2
fi
printf '退出码：%d\n' "$closed_status"
if [[ "$closed_status" -ne 0 ]]; then
  exit "$closed_status"
fi
if grep -Fq -- "$deleted_file" "$closed_output_file"; then
  printf 'FAIL：子进程关闭后仍报告已删除文件。\n' >&2
  exit 1
fi

printf 'PASS：真实子进程的两个文件描述符合并为一个文件对象，逻辑大小与分配空间匹配；进程退出后目标文件不再出现。\n'
