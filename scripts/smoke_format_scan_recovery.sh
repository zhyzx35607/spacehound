#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C
: "${TMPDIR:?请先设置 TMPDIR 指向临时目录}"

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
run_directory=$(mktemp -d "$TMPDIR/spacehound-format-scan-recovery.XXXXXX")
work_directory="$run_directory/work"
log_directory="$run_directory/logs"
mkdir -p -- "$work_directory" "$log_directory"

cleanup() {
  rm -rf -- "$work_directory"
}
trap cleanup EXIT

run_logged() {
  local name=$1
  shift
  local stdout_file="$log_directory/$name.stdout"
  local stderr_file="$log_directory/$name.stderr"
  local status_file="$log_directory/$name.exit-code"
  local status

  printf '$'
  printf ' %q' "$@"
  printf '\n'
  if "$@" > "$stdout_file" 2> "$stderr_file"; then
    status=0
  else
    status=$?
  fi
  printf '%s\n' "$status" > "$status_file"
  cat -- "$stdout_file"
  if [[ -s "$stderr_file" ]]; then
    cat -- "$stderr_file" >&2
  fi
  printf '退出码：%s\n' "$status"
  return "$status"
}

install_root="$work_directory/install"
target_directory="$work_directory/cargo-target"
run_logged install env "CARGO_TARGET_DIR=$target_directory" cargo install \
  --path "$repository_root" --locked --root "$install_root" || exit $?

binary="$install_root/bin/spacehound"
scan_root="$work_directory/scan"
mkdir -p -- "$scan_root/资料"
printf 'small-file' > "$scan_root/readme.txt"
printf 'large-file-for-scan-smoke' > "$scan_root/资料/large.bin"

[[ $(wc -c < "$scan_root/readme.txt") -eq 10 ]]
[[ $(wc -c < "$scan_root/资料/large.bin") -eq 25 ]]

run_logged scan "$binary" scan --path "$scan_root" || exit $?
scan_output="$log_directory/scan.stdout"
grep -Fxq "Spacehound 扫描结果：$scan_root" "$scan_output"
grep -Fxq '总占用 35 B · 2 个文件 · 2 个目录' "$scan_output"
grep -Fxq "$(printf '  %10s  %s' '35 B' "$scan_root")" "$scan_output"
grep -Fxq "$(printf '  %10s  %s' '25 B' "$scan_root/资料")" "$scan_output"
grep -Fxq "$(printf '  %10s  %s' '25 B' "$scan_root/资料/large.bin")" "$scan_output"
grep -Fxq "$(printf '  %10s  %s' '10 B' "$scan_root/readme.txt")" "$scan_output"

printf 'PASS：安装后的正式 CLI 扫描并核对了 10 B、25 B 文件及路径。\n'
printf '实测日志：%s\n' "$log_directory"
