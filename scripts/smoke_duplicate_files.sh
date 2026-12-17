#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C.UTF-8

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
binary=
if [[ $# -gt 0 ]]; then
  if [[ $# != 2 || $1 != --binary ]]; then
    printf '用法：%s [--binary 可执行文件]\n' "$0" >&2
    exit 2
  fi
  binary=$2
  if [[ $binary != /* ]]; then
    binary="$PWD/$binary"
  fi
fi

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-duplicates.XXXXXX")
server_pid=
cleanup() {
  if [[ -n $server_pid ]] && kill -0 "$server_pid" 2>/dev/null; then
    kill "$server_pid" 2>/dev/null || true
    wait "$server_pid" 2>/dev/null || true
  fi
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root="$temporary_root/scan"
mkdir -- "$scan_root"
duplicate_source="$scan_root/duplicate-source.txt"
duplicate_copy="$scan_root/duplicate-copy.txt"
unique_file="$scan_root/unique.txt"
printf 'same bytes!\n' > "$duplicate_source"
cp -- "$duplicate_source" "$duplicate_copy"
printf 'other text!\n' > "$unique_file"

fixture_state() {
  for fixture in "$duplicate_source" "$duplicate_copy" "$unique_file"; do
    stat --format='%n|%s|%y|%z|%a|%i|%h' -- "$fixture"
    sha256sum -- "$fixture"
  done
}
before_state=$(fixture_state)

if [[ -z $binary ]]; then
  target_directory=${CARGO_TARGET_DIR:-"$repository_root/target"}
  if [[ $target_directory != /* ]]; then
    target_directory="$repository_root/$target_directory"
  fi
  if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound) \
    > "$temporary_root/cargo-build.log" 2>&1; then
    cat "$temporary_root/cargo-build.log" >&2
    exit 1
  fi
  binary="$target_directory/debug/spacehound"
fi
if [[ ! -x $binary ]]; then
  printf 'FAIL: 找不到可执行文件：%s\n' "$binary" >&2
  exit 1
fi

cli_csv="$temporary_root/duplicates.csv"
if ! "$binary" duplicates "$scan_root" --output "$cli_csv" \
  > "$temporary_root/cli.stdout" 2> "$temporary_root/cli.stderr"; then
  printf 'FAIL: spacehound duplicates 执行失败\n' >&2
  cat "$temporary_root/cli.stderr" >&2
  exit 1
fi
cli_output=$(cat -- "$temporary_root/cli.stdout")
contains_cli_output() {
  local expected=$1
  if [[ $cli_output != *"$expected"* ]]; then
    printf 'FAIL: CLI 输出缺少预期内容：%s\n%s\n' "$expected" "$cli_output" >&2
    exit 1
  fi
}
contains_cli_output "重复文件扫描：$scan_root · 1 组 · 重复文件占用 24 B · 可释放空间 12 B"
contains_cli_output '第 1 组：2 个文件 · 单个 12 B · 文件占用合计 24 B · 可释放 12 B'
contains_cli_output "$duplicate_source"
contains_cli_output "$duplicate_copy"
contains_cli_output "重复文件清单已导出：$cli_csv"
if [[ $cli_output == *"$unique_file"* ]]; then
  printf 'FAIL: 不同内容的文件被列入重复结果\n%s\n' "$cli_output" >&2
  exit 1
fi

web_port=$(python3 -c 'import socket; sock = socket.socket(); sock.bind(("127.0.0.1", 0)); print(sock.getsockname()[1]); sock.close()')
base_url="http://127.0.0.1:$web_port"
"$binary" web "$scan_root" --bind "127.0.0.1:$web_port" \
  > "$temporary_root/web.stdout" 2> "$temporary_root/web.stderr" &
server_pid=$!
page="$temporary_root/page.html"
ready=false
for _ in {1..50}; do
  if ! kill -0 "$server_pid" 2>/dev/null; then
    printf 'FAIL: 网页服务意外退出\n' >&2
    cat "$temporary_root/web.stderr" >&2
    exit 1
  fi
  if curl --silent --fail --max-time 2 "$base_url/" -o "$page" 2>/dev/null; then
    ready=true
    break
  fi
  sleep 0.1
done
if [[ $ready != true ]]; then
  printf 'FAIL: 网页服务未能启动\n' >&2
  cat "$temporary_root/web.stderr" >&2
  exit 1
fi
web_csv="$temporary_root/web-duplicates.csv"
if ! curl --silent --show-error --fail --max-time 5 "$base_url/duplicates.csv" -o "$web_csv"; then
  printf 'FAIL: 网页重复文件 CSV 入口请求失败\n' >&2
  cat "$temporary_root/web.stderr" >&2
  exit 1
fi
web_markdown="$temporary_root/web-duplicates.md"
if ! curl --silent --show-error --fail --max-time 5 "$base_url/duplicates.md" -o "$web_markdown"; then
  printf 'FAIL: 网页重复文件 Markdown 入口请求失败\n' >&2
  cat "$temporary_root/web.stderr" >&2
  exit 1
fi

python3 - "$page" "$cli_csv" "$web_csv" "$web_markdown" "$duplicate_source" "$duplicate_copy" "$unique_file" <<'PY'
import csv
import sys
from pathlib import Path

page_path, cli_csv_path, web_csv_path, markdown_path = map(Path, sys.argv[1:5])
duplicate_paths = set(sys.argv[5:7])
unique_path = sys.argv[7]
page = page_path.read_text(encoding="utf-8")
section = page.split('<section id="duplicate-groups">', 1)[1].split("</section>", 1)[0]
assert section.count('<details class="group"') == 1, section
assert 'data-size="12" data-occupied="24" data-reclaimable="12"' in section, section
assert 'href="/duplicates.csv"' in section, "网页缺少重复文件 CSV 入口"
assert 'href="/duplicates.md"' in section, "网页缺少重复文件 Markdown 入口"
for path in duplicate_paths:
    assert path in section, f"网页重复结果缺少路径：{path}"
assert unique_path not in section, f"网页将不同内容的文件列入重复结果：{unique_path}"

expected_header = [
    "重复组",
    "单个文件大小_字节",
    "文件数",
    "文件占用合计_字节",
    "可释放空间_字节",
    "硬链接关系",
    "文件路径",
]
for csv_path in (cli_csv_path, web_csv_path):
    with csv_path.open(encoding="utf-8-sig", newline="") as source:
        rows = list(csv.reader(source, strict=True))
    assert rows[0] == expected_header, f"CSV 表头不匹配：{rows[:1]!r}"
    records = rows[1:]
    assert len(records) == 2, f"CSV 应有 2 条重复文件记录：{records!r}"
    assert {record[6] for record in records} == duplicate_paths, records
    for record in records:
        assert record[:5] == ["1", "12", "2", "24", "12"], record
        assert record[5] == "独立文件（本组内未发现其他硬链接路径）", record
        assert unique_path not in record[6], record

markdown = markdown_path.read_text(encoding="utf-8")
assert markdown.startswith("# Spacehound 重复文件清单\n"), markdown
assert "| 重复组 | 单个文件大小（字节） | 文件数 | 文件占用合计（字节） | 可释放空间（字节） | 硬链接关系 | 文件路径 |" in markdown
markdown_records = [
    line.split(" | ")
    for line in markdown.splitlines()
    if line.startswith("| 1 | ")
]
assert len(markdown_records) == 2, markdown_records
assert {record[-1].removesuffix(" |") for record in markdown_records} == duplicate_paths, markdown_records
for record in markdown_records:
    assert record[:6] == [
        "| 1",
        "12",
        "2",
        "24",
        "12",
        "独立文件（本组内未发现其他硬链接路径）",
    ], record
    assert unique_path not in record[-1], record
PY

after_state=$(fixture_state)
if [[ $after_state != "$before_state" ]]; then
  printf 'FAIL: 扫描改变了夹具文件内容或元数据\n' >&2
  diff -u <(printf '%s\n' "$before_state") <(printf '%s\n' "$after_state") >&2 || true
  exit 1
fi

printf 'PASS: CLI 与网页均将相同内容文件列为 1 组，并排除不同内容文件\n'
printf 'PASS: CLI 和网页 CSV 报告均包含正确的文件数、大小与可释放空间\n'
printf 'PASS: 网页 Markdown 报告包含重复文件路径和空间统计\n'
printf 'PASS: 扫描前后夹具文件内容和元数据一致\n'
