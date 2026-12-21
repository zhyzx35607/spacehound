#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C

usage() {
  cat <<'EOF'
用法：smoke_scan_growth.sh --output <artifacts目录> [--cold-start]

构建并运行扫描增长比较 smoke，保留 CLI 日志、JSON 报告、断言结果和网页截图。
--cold-start 使用独立临时 Cargo target 目录进行 release 构建。
EOF
}

cold_start=0
output_directory=
while (($#)); do
  case "$1" in
    --cold-start)
      cold_start=1
      shift
      ;;
    --output)
      if (($# < 2)); then
        printf '错误：--output 需要目录参数。\n' >&2
        usage >&2
        exit 2
      fi
      output_directory=$2
      shift 2
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      printf '错误：未知参数：%s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -z "$output_directory" ]]; then
  printf '错误：必须指定 --output <artifacts目录>。\n' >&2
  usage >&2
  exit 2
fi

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
mkdir -p -- "$output_directory"
output_directory=$(CDPATH='' cd -- "$output_directory" && pwd -P)
mkdir -p -- "$output_directory/cli"

fixture_temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-growth-fixture.XXXXXX")
temporary_target_directory=
cleanup() {
  rm -rf -- "$fixture_temporary_root"
  if [[ -n "$temporary_target_directory" ]]; then
    rm -rf -- "$temporary_target_directory"
  fi
}
trap cleanup EXIT

if ((cold_start)); then
  temporary_target_directory=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-growth-target.XXXXXX")
  target_directory=$temporary_target_directory
elif [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
  target_directory=$CARGO_TARGET_DIR
  if [[ "$target_directory" != /* ]]; then
    target_directory=$repository_root/$target_directory
  fi
else
  target_directory=$repository_root/target
fi

sanitize_build_log() {
  local log_contents
  log_contents=$(<"$output_directory/cargo-build.log")
  log_contents=${log_contents//"$target_directory"/"<TARGET_ROOT>"}
  log_contents=${log_contents//"$fixture_temporary_root"/"<FIXTURE_ROOT>"}
  log_contents=${log_contents//"$output_directory"/"<EVIDENCE_ROOT>"}
  log_contents=${log_contents//"$repository_root"/"<REPOSITORY_ROOT>"}
  if [[ -n "${TMPDIR:-}" ]]; then
    log_contents=${log_contents//"$TMPDIR"/"<TEMP_ROOT>"}
  fi
  log_contents=${log_contents//"${TMPDIR:-/tmp}"/"<TEMP_ROOT>"}
  printf '%s\n' "$log_contents" > "$output_directory/cargo-build.log"
}

if ! (
  cd -- "$repository_root"
  CARGO_TARGET_DIR="$target_directory" cargo build --release --locked --bin spacehound
) > "$output_directory/cargo-build.log" 2>&1; then
  sanitize_build_log
  cat "$output_directory/cargo-build.log" >&2
  exit 1
fi

binary=$target_directory/release/spacehound
python3 "$repository_root/scripts/smoke_scan_growth.py" \
  --binary "$binary" \
  --fixture-root "$fixture_temporary_root/扫描目录" \
  --output "$output_directory"
