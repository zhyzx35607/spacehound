#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C

usage() {
  cat <<'EOF'
用法：smoke_growth_file_drilldown.sh --screenshot <文件>

构建 spacehound，在临时目录中执行两次真实扫描和快照比较，并验证文件变化、目录下钻、网页目录详情及扫描只读性。网页详情截图保存到指定文件。
EOF
}

if (($# == 1)) && [[ "$1" == --help || "$1" == -h ]]; then
  usage
  exit 0
fi
if (($# != 2)) || [[ "$1" != --screenshot ]] || [[ -z "$2" ]]; then
  printf '错误：必须提供 --screenshot <文件>。\n' >&2
  usage >&2
  exit 2
fi
screenshot_path=$2

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-growth-file-drilldown.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
server_pid=

cleanup() {
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null || true
    wait "$server_pid" 2>/dev/null || true
  fi
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
if [[ "$target_directory" != /* ]]; then
  target_directory=$repository_root/$target_directory
fi
if ! (
  cd -- "$repository_root"
  CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound
) > "$temporary_root/cargo-build.log" 2>&1; then
  cat "$temporary_root/cargo-build.log" >&2
  exit 1
fi
binary=$target_directory/debug/spacehound

scan_root=$temporary_root/fixture
mkdir -p -- "$scan_root"
python3 - "$scan_root" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
growth_directory = root / "增长" / "一级" / "二级"
shrink_directory = root / "缩小" / "一级"
stable_directory = root / "保持"
for directory in (growth_directory, shrink_directory, stable_directory):
    directory.mkdir(parents=True, exist_ok=True)

(growth_directory / "扩容.bin").write_bytes(b"G" * 3)
(shrink_directory / "缩小.bin").write_bytes(b"S" * 11)
(stable_directory / "未变化.bin").write_bytes(b"U" * 13)
PY

fixture_state() {
  python3 - "$scan_root" <<'PY'
import hashlib
import json
import os
import sys
from pathlib import Path

root = Path(sys.argv[1])
entries = []
for current, directories, files in os.walk(root):
    current_path = Path(current)
    directories.sort()
    files.sort()
    for name in [*directories, *files]:
        path = current_path / name
        metadata = path.stat()
        entry = {
            "path": path.relative_to(root).as_posix(),
            "mode": metadata.st_mode,
            "device": metadata.st_dev,
            "inode": metadata.st_ino,
            "size": metadata.st_size,
            "mtime_ns": metadata.st_mtime_ns,
            "directory": path.is_dir(),
        }
        if path.is_file():
            entry["sha256"] = hashlib.sha256(path.read_bytes()).hexdigest()
        entries.append(entry)
print(json.dumps(entries, ensure_ascii=False, sort_keys=True, separators=(",", ":")))
PY
}

assert_fixture_unchanged() {
  local expected_state=$1
  local phase=$2
  local actual_state
  actual_state=$(fixture_state)
  if [[ "$actual_state" != "$expected_state" ]]; then
    printf 'FAIL: %s modified fixture metadata or file contents\n' "$phase" >&2
    exit 1
  fi
}

old_snapshot=$temporary_root/before.snapshot
new_snapshot=$temporary_root/after.snapshot
before_scan_state=$(fixture_state)
"$binary" scan "$scan_root" --output "$old_snapshot" \
  > "$temporary_root/scan-before.stdout" 2> "$temporary_root/scan-before.stderr"
assert_fixture_unchanged "$before_scan_state" 'first scan'

python3 - "$scan_root" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
(root / "增长" / "一级" / "二级" / "扩容.bin").write_bytes(b"G" * 8)
(root / "增长" / "一级" / "二级" / "新增.bin").write_bytes(b"N" * 4)
(root / "缩小" / "一级" / "缩小.bin").write_bytes(b"S" * 4)
PY

before_second_scan_state=$(fixture_state)
"$binary" scan "$scan_root" --output "$new_snapshot" \
  > "$temporary_root/scan-after.stdout" 2> "$temporary_root/scan-after.stderr"
assert_fixture_unchanged "$before_second_scan_state" 'second scan'

changes_csv=$temporary_root/changes.csv
"$binary" compare "$old_snapshot" "$new_snapshot" --format csv --output "$changes_csv" \
  > "$temporary_root/compare.stdout" 2> "$temporary_root/compare.stderr"

python3 - "$changes_csv" "$scan_root" <<'PY'
import csv
import sys
from pathlib import Path

csv_path = Path(sys.argv[1])
root = Path(sys.argv[2]).resolve()
with csv_path.open(encoding="utf-8", newline="") as source:
    rows = list(csv.DictReader(source))

actual = set()
for row in rows:
    path = Path(row["路径"]).resolve().relative_to(root).as_posix()
    actual.add((
        row["变化类型"],
        path,
        row["之前大小字节"],
        row["当前大小字节"],
        row["变化字节"],
    ))

expected = {
    ("新增", "增长/一级/二级/新增.bin", "", "4", "4"),
    ("大小变化", "增长/一级/二级/扩容.bin", "3", "8", "5"),
    ("大小变化", "缩小/一级/缩小.bin", "11", "4", "-7"),
}
if actual != expected or len(rows) != len(expected):
    raise SystemExit(f"FAIL: unexpected file changes in CSV: {actual!r}")
if any("未变化.bin" in row["路径"] for row in rows):
    raise SystemExit("FAIL: unchanged file appeared in the CSV")
PY

python3 - "$binary" "$old_snapshot" "$new_snapshot" <<'PY'
import subprocess
import sys

binary, old_snapshot, new_snapshot = sys.argv[1:]
expected_details = {
    "增长": {
        ("目录", "修改", "3", "12", "+9", "增长/一级"),
    },
    "增长/一级": {
        ("目录", "修改", "3", "12", "+9", "增长/一级/二级"),
    },
    "增长/一级/二级": {
        ("文件", "修改", "3", "8", "+5", "增长/一级/二级/扩容.bin"),
        ("文件", "新增", "—", "4", "+4", "增长/一级/二级/新增.bin"),
    },
    "缩小/一级": {
        ("文件", "修改", "11", "4", "-7", "缩小/一级/缩小.bin"),
    },
}

for directory, expected_rows in expected_details.items():
    result = subprocess.run(
        [binary, "compare", old_snapshot, new_snapshot, "--directory", directory],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode:
        raise SystemExit(
            f"FAIL: compare --directory {directory!r} failed: {result.stderr.strip()}"
        )
    if f"目录变化详情：{directory}" not in result.stdout:
        raise SystemExit(f"FAIL: drilldown title omitted {directory!r}: {result.stdout!r}")

    actual_rows = set()
    for line in result.stdout.splitlines():
        fields = line.split()
        if len(fields) == 6 and fields[0] in {"目录", "文件"}:
            actual_rows.add(tuple(fields))
    if actual_rows != expected_rows:
        raise SystemExit(
            f"FAIL: unexpected direct entries for {directory!r}: {actual_rows!r}"
        )

for directory, expected_error in (
    ("../outside", "下钻目录必须位于比较结果的扫描根目录内"),
    ("缺失/目录", "比较快照中不存在该目录"),
):
    result = subprocess.run(
        [binary, "compare", old_snapshot, new_snapshot, "--directory", directory],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode == 0 or expected_error not in result.stderr:
        raise SystemExit(
            f"FAIL: invalid drilldown path {directory!r} was not rejected as expected: "
            f"stdout={result.stdout!r}, stderr={result.stderr!r}"
        )
PY

before_web_state=$(fixture_state)
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
address=127.0.0.1:$port
"$binary" web "$scan_root" --compare "$old_snapshot" --bind "$address" \
  > "$temporary_root/web.stdout" 2> "$temporary_root/web.stderr" &
server_pid=$!

if ! python3 - "$address" "$scan_root" "$screenshot_path" <<'PY'
import sys
import time
from pathlib import Path
from playwright.sync_api import Error, sync_playwright


address, fixture_root, screenshot_arg = sys.argv[1:]
root = Path(fixture_root).resolve()
screenshot_path = Path(screenshot_arg).resolve()
screenshot_path.parent.mkdir(parents=True, exist_ok=True)
detail_path = root / "增长" / "一级" / "二级"

with sync_playwright() as playwright:
    browser = playwright.chromium.launch()
    page = browser.new_page()
    last_error = None
    for _ in range(100):
        try:
            response = page.goto(f"http://{address}/", wait_until="domcontentloaded", timeout=1000)
            if response is None or response.status != 200:
                status = response.status if response is not None else "no response"
                raise RuntimeError(f"web server returned {status}")
            break
        except (Error, RuntimeError) as error:
            last_error = error
            time.sleep(0.1)
    else:
        browser.close()
        raise SystemExit(f"FAIL: web server did not respond: {last_error}")

    growth_section = page.locator("#growth-results")
    if not growth_section.is_visible():
        browser.close()
        raise SystemExit("FAIL: web comparison page omitted the growth comparison")

    rows = growth_section.locator(".growth-directory-table tbody tr").all()
    matching_rows = [
        row
        for row in rows
        if row.locator("td.path > a.location-link").count() == 1
        and row.locator("td.path > a.location-link").inner_text().strip() == str(detail_path)
    ]
    if len(matching_rows) != 1:
        browser.close()
        raise SystemExit(f"FAIL: nested directory change row was not unique for {detail_path}")

    with page.expect_navigation(wait_until="domcontentloaded"):
        matching_rows[0].get_by_role("link", name="变化详情").click()

    contribution = page.locator(".contribution-detail")
    if not contribution.is_visible() or str(detail_path.relative_to(root)) not in contribution.inner_text():
        browser.close()
        raise SystemExit(f"FAIL: web drilldown omitted the nested directory {detail_path}")

    detail_rows = contribution.locator("tbody tr").all()
    actual = {}
    for row in detail_rows:
        cells = [cell.inner_text().strip() for cell in row.locator("td").all()]
        if len(cells) == 6:
            actual[cells[5]] = tuple(cells[:5])
    expected = {
        "增长/一级/二级/新增.bin": ("文件", "新增", "—", "4 B（4 字节）", "+4 字节（+4 B）"),
        "增长/一级/二级/扩容.bin": ("文件", "修改", "3 B（3 字节）", "8 B（8 字节）", "+5 字节（+5 B）"),
    }
    for path, expected_cells in expected.items():
        if actual.get(path) != expected_cells:
            browser.close()
            raise SystemExit(
                f"FAIL: unexpected web drilldown row for {path!r}: {actual.get(path)!r}"
            )

    contribution.screenshot(path=str(screenshot_path), animations="disabled")
    browser.close()
print(f"PASS: browser screenshot saved to {screenshot_path}")
PY
then
  cat "$temporary_root/web.stderr" >&2
  exit 1
fi

kill "$server_pid" 2>/dev/null || true
wait "$server_pid" 2>/dev/null || true
server_pid=
assert_fixture_unchanged "$before_web_state" 'web comparison and drilldown'

printf 'PASS: two real scans and snapshot comparison report added, grown, shrunk, and unchanged files with exact byte deltas\n'
printf 'PASS: relative CLI directory drilldown validates nested entries and rejects invalid paths\n'
printf 'PASS: Playwright clicks the nested directory drilldown and verifies exact file rows and byte deltas\n'
printf 'PASS: scan, compare, and web operations leave fixture metadata and contents unchanged\n'
