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
    binary="$repository_root/$binary"
  fi
fi

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-duplicate-review.XXXXXX")
server_pid=
cleanup() {
  if [[ -n $server_pid ]] && kill -0 "$server_pid" 2>/dev/null; then
    kill "$server_pid" 2>/dev/null || true
    wait "$server_pid" 2>/dev/null || true
  fi
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT

scan_root="$temporary_root/scan"
mkdir -p -- "$scan_root/target/docs" "$scan_root/target/archive" "$scan_root/outside"
duplicate_source="$scan_root/target/docs/原件.txt"
duplicate_copy="$scan_root/target/archive/副本.txt"
filtered_source="$scan_root/target/one.bin"
filtered_copy="$scan_root/target/two.bin"
below_minimum_source="$scan_root/target/small-one.bin"
below_minimum_copy="$scan_root/target/small-two.bin"
outside_source="$scan_root/outside/one.txt"
outside_copy="$scan_root/outside/two.txt"
unique_file="$scan_root/独立文件.txt"
printf 'duplicate\n' > "$duplicate_source"
cp -- "$duplicate_source" "$duplicate_copy"
printf 'target\n' > "$filtered_source"
cp -- "$filtered_source" "$filtered_copy"
printf 'tiny\n' > "$below_minimum_source"
cp -- "$below_minimum_source" "$below_minimum_copy"
printf 'outside\n' > "$outside_source"
cp -- "$outside_source" "$outside_copy"
printf 'different\n' > "$unique_file"
before=$(sha256sum -- \
  "$duplicate_source" "$duplicate_copy" "$filtered_source" "$filtered_copy" \
  "$below_minimum_source" "$below_minimum_copy" "$outside_source" "$outside_copy" \
  "$unique_file")

if [[ -z $binary ]]; then
  build_target=${CARGO_TARGET_DIR:-"$repository_root/target"}
  if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$build_target" cargo build --locked --bin spacehound) \
    > "$temporary_root/cargo-build.log" 2>&1; then
    cat "$temporary_root/cargo-build.log" >&2
    exit 1
  fi
  binary="$build_target/debug/spacehound"
fi
if [[ ! -x $binary ]]; then
  printf 'FAIL: 找不到可执行文件：%s\n' "$binary" >&2
  exit 1
fi

cli_csv="$temporary_root/cli-duplicates.csv"
if ! "$binary" duplicates "$scan_root" --output "$cli_csv" \
  > "$temporary_root/cli.stdout" 2> "$temporary_root/cli.stderr"; then
  printf 'FAIL: spacehound duplicates 执行失败\n' >&2
  cat "$temporary_root/cli.stderr" >&2
  exit 1
fi
cli_output=$(cat -- "$temporary_root/cli.stdout")
for expected in \
  "重复文件扫描：$scan_root · 4 组 · 重复文件占用 60 B · 可释放空间 30 B" \
  "$duplicate_source" "$duplicate_copy" "$filtered_source" "$filtered_copy" \
  "$below_minimum_source" "$below_minimum_copy" "$outside_source" "$outside_copy"; do
  if [[ $cli_output != *"$expected"* ]]; then
    printf 'FAIL: CLI 输出缺少预期内容：%s\n%s\n' "$expected" "$cli_output" >&2
    exit 1
  fi
done
if [[ $cli_output == *"$unique_file"* ]]; then
  printf 'FAIL: CLI 将非重复文件列入结果\n%s\n' "$cli_output" >&2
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

filtered_csv="$temporary_root/web-filtered.csv"
python3 - "$cli_csv" "$filtered_csv" "$base_url" "$scan_root" <<'PY'
import csv
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright


cli_path, web_path = map(Path, sys.argv[1:3])
base_url, root_path = sys.argv[3], Path(sys.argv[4])
root = str(root_path)
expected_header = [
    "重复组",
    "单个文件大小_字节",
    "文件数",
    "文件占用合计_字节",
    "可释放空间_字节",
    "硬链接关系",
    "文件路径",
]


def records(path):
    with path.open(encoding="utf-8-sig", newline="") as source:
        rows = list(csv.reader(source, strict=True))
    assert rows and rows[0] == expected_header, f"CSV 表头错误：{rows[:1]!r}"
    return rows[1:]


cli_rows = records(cli_path)
expected_paths = {
    f"{root}/target/docs/原件.txt",
    f"{root}/target/archive/副本.txt",
    f"{root}/target/one.bin",
    f"{root}/target/two.bin",
    f"{root}/target/small-one.bin",
    f"{root}/target/small-two.bin",
    f"{root}/outside/one.txt",
    f"{root}/outside/two.txt",
}
assert len(cli_rows) == 8, f"CLI CSV 应有 8 条文件记录：{cli_rows!r}"
assert {row[6] for row in cli_rows} == expected_paths, f"CLI CSV 路径不匹配：{cli_rows!r}"
expected_fields_by_size = {
    "10": ["2", "20", "10"],
    "7": ["2", "14", "7"],
    "5": ["2", "10", "5"],
    "8": ["2", "16", "8"],
}
expected_size_by_path = {
    f"{root}/target/docs/原件.txt": "10",
    f"{root}/target/archive/副本.txt": "10",
    f"{root}/target/one.bin": "7",
    f"{root}/target/two.bin": "7",
    f"{root}/target/small-one.bin": "5",
    f"{root}/target/small-two.bin": "5",
    f"{root}/outside/one.txt": "8",
    f"{root}/outside/two.txt": "8",
}
for row in cli_rows:
    assert len(row) == 7, f"CLI CSV 列数错误：{row!r}"
    assert row[1] == expected_size_by_path[row[6]], f"CLI 文件大小错误：{row!r}"
    assert row[2:5] == expected_fields_by_size[row[1]], f"CLI 组字段错误：{row!r}"

page_errors = []
console_errors = []
http_errors = []
with sync_playwright() as playwright:
    browser = playwright.chromium.launch(headless=True)
    page = browser.new_page(accept_downloads=True)
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    page.on(
        "response",
        lambda response: http_errors.append(f"{response.status} {response.url}")
        if response.status >= 500
        else None,
    )
    page.on(
        "console",
        lambda message: console_errors.append(message.text)
        if message.type == "error"
        else None,
    )
    response = page.goto(base_url, wait_until="domcontentloaded", timeout=10000)
    assert response and response.status == 200, "网页首页请求失败"
    groups = page.locator("#duplicate-groups .group")
    assert groups.count() == 4, f"网页应展示 4 个重复组，实际 {groups.count()} 组"
    for group in groups.all():
        group.evaluate("element => element.open = true")
    duplicate_text = page.locator("#duplicate-groups").inner_text()
    for expected_path in expected_paths:
        assert expected_path in duplicate_text, f"网页结果缺少路径：{expected_path}"
    assert f"{root}/独立文件.txt" not in duplicate_text, "网页将非重复文件列入重复组"
    expected_display = {
        "5": ("10 B", "5 B"),
        "7": ("14 B", "7 B"),
        "8": ("16 B", "8 B"),
        "10": ("20 B", "10 B"),
    }
    for group in groups.all():
        size = group.get_attribute("data-size")
        occupied, reclaimable = expected_display[size]
        summary = group.locator("summary").inner_text()
        assert f"文件占用合计 {occupied}" in summary, f"网页占用金额错误：{summary!r}"
        assert f"可释放 {reclaimable}" in summary, f"网页可释放金额错误：{summary!r}"
        file_rows = group.locator(".group-file").all_inner_texts()
        assert len(file_rows) == 2, f"网页组内文件数错误：{file_rows!r}"
        assert all(f"{size} B" in row for row in file_rows), f"网页文件大小错误：{file_rows!r}"

    page.locator("#dupe-filter").fill("scan/target/")
    page.locator("#min-size").fill("7")
    visible_groups = page.locator("#duplicate-groups .group:not([hidden])")
    assert visible_groups.count() == 2, f"筛选后应显示 2 组，实际 {visible_groups.count()} 组"
    page.locator("#dupe-sort").select_option("occupied")
    page.locator("#dupe-sort-direction").click()
    visible_order = visible_groups.evaluate_all(
        "groups => groups.map(group => [Number(group.dataset.size), Number(group.dataset.occupied)])"
    )
    assert visible_order == [[7, 14], [10, 20]], f"浏览器排序顺序错误：{visible_order!r}"

    export = page.locator("#duplicate-export")
    export_href = export.get_attribute("href")
    assert export_href == (
        "/duplicates.csv?path=scan%2Ftarget%2F&min_size=7&sort=occupied&order=asc"
    ), f"CSV 下载链接未保留筛选和排序：{export_href!r}"
    with page.expect_download(timeout=10000) as download_info:
        export.click()
    download = download_info.value
    assert download.suggested_filename == "spacehound-duplicates.csv"
    download.save_as(web_path)
    browser.close()

assert not page_errors, f"浏览器页面错误：{page_errors!r}"
assert not console_errors, f"浏览器控制台错误：{console_errors!r}"
assert not http_errors, f"网页出现 HTTP 5xx：{http_errors!r}"
web_rows = records(web_path)
assert len(web_rows) == 4, f"筛选后网页 CSV 应有 4 条记录：{web_rows!r}"
assert [row[1:5] for row in web_rows] == [
    ["7", "2", "14", "7"],
    ["7", "2", "14", "7"],
    ["10", "2", "20", "10"],
    ["10", "2", "20", "10"],
], f"网页 CSV 筛选或排序错误：{web_rows!r}"
assert {row[6] for row in web_rows} == {
    f"{root}/target/one.bin",
    f"{root}/target/two.bin",
    f"{root}/target/docs/原件.txt",
    f"{root}/target/archive/副本.txt",
}, f"网页 CSV 筛选路径不匹配：{web_rows!r}"
print("PASS: CLI 检出四组重复文件并排除内容不同的文件")
print("PASS: CLI CSV 包含路径、文件大小及可释放空间字段")
print("PASS: 网页展示每组占用、可释放空间与文件大小")
print("PASS: 浏览器筛选与排序正确，下载 CSV 保留当前结果且无页面错误或 HTTP 5xx")
PY

after=$(sha256sum -- \
  "$duplicate_source" "$duplicate_copy" "$filtered_source" "$filtered_copy" \
  "$below_minimum_source" "$below_minimum_copy" "$outside_source" "$outside_copy" \
  "$unique_file")
if [[ $before != "$after" ]]; then
  printf 'FAIL: 扫描修改了临时样例文件\n' >&2
  exit 1
fi

printf 'PASS: 扫描只读，临时网页服务已停止并清理夹具\n'
