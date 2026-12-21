#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-scan-comparison.XXXXXX")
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
if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound); then
  printf 'FAIL: could not build spacehound\n' >&2
  exit 1
fi
binary=$target_directory/debug/spacehound

scan_root=$temporary_root/scan
mkdir -p -- "$scan_root/growth" "$scan_root/shrink" "$scan_root/stable"
growth_file=$scan_root/growth/resize-up.bin
added_file=$scan_root/growth/added.bin
shrink_file=$scan_root/shrink/resize-down.bin
removed_file=$scan_root/shrink/removed.bin
printf 'abc' > "$growth_file"
printf '12345678901' > "$shrink_file"
printf '1234567890123' > "$removed_file"
printf '12345678901234567' > "$scan_root/stable/unchanged.bin"

old_snapshot=$temporary_root/before.snapshot
new_snapshot=$temporary_root/after.snapshot
"$binary" snapshot "$scan_root" --output "$old_snapshot" > /dev/null

dd if=/dev/zero of="$added_file" bs=257 count=1 status=none
printf 'abcdefgh' > "$growth_file"
printf 'wxyz' > "$shrink_file"
rm -- "$removed_file"
"$binary" snapshot "$scan_root" --output "$new_snapshot" > /dev/null

cli_output=$temporary_root/compare.txt
changes_csv=$temporary_root/changes.csv
"$binary" compare "$old_snapshot" "$new_snapshot" --output "$changes_csv" > "$cli_output"
for expected in '增长最多的目录：' "$scan_root/growth" '缩减最多的目录：' "$scan_root/shrink"; do
  if ! grep -Fq -- "$expected" "$cli_output"; then
    printf 'FAIL: CLI comparison omitted %s\n' "$expected" >&2
    cat "$cli_output" >&2
    exit 1
  fi
done

python3 - "$changes_csv" "$added_file" "$removed_file" "$shrink_file" "$growth_file" <<'PY'
import csv
import sys

with open(sys.argv[1], encoding="utf-8", newline="") as changes_file:
    rows = list(csv.DictReader(changes_file))
expected = {
    ("新增", sys.argv[2], "", "257", "257"),
    ("消失", sys.argv[3], "13", "", "-13"),
    ("大小变化", sys.argv[4], "11", "4", "-7"),
    ("大小变化", sys.argv[5], "3", "8", "5"),
}
actual = {
    (row["变化类型"], row["路径"], row["之前大小字节"], row["当前大小字节"], row["变化字节"])
    for row in rows
}
if actual != expected or len(rows) != len(expected):
    raise SystemExit(f"FAIL: unexpected CLI CSV changes: {rows!r}")
PY

port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
address=127.0.0.1:$port
"$binary" web "$scan_root" --compare "$old_snapshot" --bind "$address" \
  > "$temporary_root/server.stdout" 2> "$temporary_root/server.stderr" &
server_pid=$!
if ! python3 - "$address" "$added_file" "$removed_file" "$growth_file" "$shrink_file" <<'PY'
import html
import sys
import time
import urllib.error
import urllib.request
from html.parser import HTMLParser


class FileChangeTableParser(HTMLParser):
    def __init__(self):
        super().__init__()
        self.tables = []
        self.current_table = None

    def handle_starttag(self, tag, attributes):
        attributes = dict(attributes)
        if tag == "table" and "file-change-table" in attributes.get("class", "").split():
            self.current_table = []
        elif tag == "tr" and self.current_table is not None:
            delta = attributes.get("data-delta")
            if delta is not None:
                self.current_table.append(int(delta))

    def handle_endtag(self, tag):
        if tag == "table" and self.current_table is not None:
            self.tables.append(self.current_table)
            self.current_table = None

address, *expected_content = sys.argv[1:]
last_error = None
for _ in range(100):
    try:
        with urllib.request.urlopen(f"http://{address}/", timeout=1) as response:
            page = response.read().decode("utf-8")
            if response.status != 200:
                raise SystemExit(f"FAIL: web server returned HTTP {response.status}")
        break
    except (urllib.error.URLError, TimeoutError) as error:
        last_error = error
        time.sleep(0.1)
else:
    raise SystemExit(f"FAIL: web server did not respond: {last_error}")

page = html.unescape(page)
for expected in [
    "<h2>增长与缩减</h2>",
    "新增大文件",
    "消失文件（相对基线当前未发现）",
    "不代表物理空间已释放",
    "大小发生变化的文件",
    *expected_content,
]:
    if expected not in page:
        raise SystemExit(f"FAIL: web comparison omitted {expected!r}")

file_change_tables = FileChangeTableParser()
file_change_tables.feed(page)
if file_change_tables.tables != [[257], [-13], [-7, 5]]:
    raise SystemExit(
        "FAIL: file-change tables are not sorted by descending change magnitude: "
        f"{file_change_tables.tables!r}"
    )
PY
then
  cat "$temporary_root/server.stderr" >&2
  exit 1
fi

printf 'PASS: two saved scans report added, removed, growing, and shrinking files/directories\n'
printf 'PASS: live web server returns comparison HTML over HTTP\n'
