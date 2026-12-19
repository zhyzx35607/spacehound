#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C.UTF-8

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-largest-files.XXXXXX")
temporary_root=$(CDPATH='' cd -- "$temporary_root" && pwd -P)
server_pid=

stop_server() {
  if [[ -n "$server_pid" ]]; then
    kill -TERM "$server_pid" 2>/dev/null || true
    wait "$server_pid" 2>/dev/null || true
    server_pid=
  fi
}

cleanup() {
  stop_server
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root="$temporary_root/扫描 目录"
mkdir -p -- "$scan_root"
fixture_paths=()

create_fixture() {
  local directory=$1 name=$2 size=$3 path
  mkdir -p -- "$scan_root/$directory"
  path="$scan_root/$directory/$name"
  head -c "$size" /dev/zero > "$path"
  fixture_paths+=("$path")
}

create_fixture 'alpha 目录' 'a,最大 文件.bin' 128
create_fixture 'alpha 目录' 'm 中间 文件.bin' 32
create_fixture 'alpha 目录' 'z 较小 文件.bin' 96
create_fixture 'beta 目录' 'a 最大 文件.bin' 128
create_fixture 'beta 目录' 'm 中间 文件.bin' 64
create_fixture 'beta 目录' 'z 较小 文件.bin' 80
create_fixture 'gamma 目录' 'a 最大 文件.bin' 96
create_fixture 'gamma 目录' 'm 中间 文件.bin' 48
create_fixture 'gamma 目录' 'z 较小 文件.bin' 16
create_fixture 'zeta 目录' 'a 最大 文件.bin' 64
create_fixture 'zeta 目录' 'm 中间 文件.bin' 8
create_fixture 'zeta 目录' 'z 较小 文件.bin' 40

write_source_manifest() {
  python3 - "$1" "${fixture_paths[@]}" <<'PY'
import hashlib
import json
import os
import sys

manifest_path, *paths = sys.argv[1:]
manifest = []
for path in paths:
    metadata = os.stat(path)
    with open(path, "rb") as source:
        digest = hashlib.sha256(source.read()).hexdigest()
    manifest.append({"path": path, "size": metadata.st_size, "mtime_ns": metadata.st_mtime_ns, "sha256": digest})
with open(manifest_path, "w", encoding="utf-8") as output:
    json.dump(manifest, output, ensure_ascii=False, sort_keys=True)
PY
}

source_manifest_before="$temporary_root/source-files-before.json"
write_source_manifest "$source_manifest_before"

binary="$repository_root/target/debug/spacehound"
if [[ ! -x "$binary" ]]; then
  build_target="$temporary_root/cargo-target"
  if ! (cd -- "$repository_root" && CARGO_TARGET_DIR="$build_target" cargo build --quiet --locked --bin spacehound) \
    > "$temporary_root/cargo-build.log" 2>&1; then
    cat "$temporary_root/cargo-build.log" >&2
    exit 1
  fi
  binary="$build_target/debug/spacehound"
fi

fail() {
  printf 'FAIL: %s\n' "$1" >&2
  exit 1
}

if ! cli_output=$("$binary" large-files "$scan_root" --limit 2 2> "$temporary_root/cli-limit.stderr"); then
  cat "$temporary_root/cli-limit.stderr" >&2
  fail 'large-files explicit terminal limit failed'
fi
[[ "$cli_output" == *'2 个符合条件的文件'* ]] || fail "explicit terminal limit was not applied: $cli_output"
[[ "$cli_output" == *'按大小从大到小'* ]] || fail "terminal size ordering was not reported: $cli_output"
expected_first_line=$(printf '%12s  %-14s  %s' '128 B' '.bin' "$scan_root/alpha 目录/a,最大 文件.bin")
expected_second_line=$(printf '%12s  %-14s  %s' '128 B' '.bin' "$scan_root/beta 目录/a 最大 文件.bin")
[[ "$cli_output" == *"$expected_first_line"* ]] || fail "terminal output lost exact size or Unicode/spaced path: $cli_output"
[[ "$cli_output" == *"$expected_second_line"* ]] || fail "terminal output lost exact size or Unicode/spaced path: $cli_output"
[[ $(grep -cF '.bin' <<<"$cli_output") -eq 2 ]] || fail "explicit terminal limit returned an unexpected number of files: $cli_output"
[[ ! -s "$temporary_root/cli-limit.stderr" ]] || {
  cat "$temporary_root/cli-limit.stderr" >&2
  fail 'limit-sorted large-files wrote unexpected stderr'
}

default_csv="$temporary_root/默认 排行 清单.csv"
if ! cli_output=$("$binary" large-files "$scan_root" --output "$default_csv" 2> "$temporary_root/cli.stderr"); then
  cat "$temporary_root/cli.stderr" >&2
  fail 'large-files default ranking failed'
fi
[[ "$cli_output" == *'10 个文件'* ]] || fail "default limit was not 10: $cli_output"
[[ "$cli_output" == *'按大小从大到小排序'* ]] || fail "default size ordering was not reported: $cli_output"
[[ ! -s "$temporary_root/cli.stderr" ]] || {
  cat "$temporary_root/cli.stderr" >&2
  fail 'large-files wrote unexpected stderr'
}

directory_csv="$temporary_root/目录 排序 清单.csv"
if ! cli_output=$("$binary" large-files "$scan_root" --sort-by directory --limit 4 --output "$directory_csv" 2> "$temporary_root/cli-directory.stderr"); then
  cat "$temporary_root/cli-directory.stderr" >&2
  fail 'large-files directory ranking failed'
fi
[[ "$cli_output" == *'4 个文件'* ]] || fail "explicit limit was not applied: $cli_output"
[[ "$cli_output" == *'按父目录和完整路径升序排序'* ]] || fail "directory ordering was not reported: $cli_output"
[[ ! -s "$temporary_root/cli-directory.stderr" ]] || {
  cat "$temporary_root/cli-directory.stderr" >&2
  fail 'directory-sorted large-files wrote unexpected stderr'
}

python3 - "$default_csv" "$directory_csv" "${fixture_paths[@]}" <<'PY'
import csv
import os
import sys

default_path, directory_path, *paths = sys.argv[1:]
metadata = {path: os.stat(path).st_size for path in paths}
size_order = sorted(paths, key=lambda path: (-metadata[path], path))
directory_order = sorted(paths, key=lambda path: (os.path.dirname(path), path))

def read_manifest(path):
    with open(path, encoding="utf-8-sig", newline="") as source:
        rows = list(csv.reader(source))
    if not rows or rows[0] != ["文件路径", "大小_字节", "文件类型"]:
        raise SystemExit(f"FAIL: unexpected CSV header in {path}: {rows[:1]!r}")
    return rows[1:]

default_rows = read_manifest(default_path)
expected_default = [[path, str(metadata[path]), ".bin"] for path in size_order[:10]]
if default_rows != expected_default:
    raise SystemExit(f"FAIL: default CSV rank/limit/byte sizes differ: {default_rows!r}")

directory_rows = read_manifest(directory_path)
expected_directory = [[path, str(metadata[path]), ".bin"] for path in directory_order[:4]]
if directory_rows != expected_directory:
    raise SystemExit(f"FAIL: directory CSV rank/limit/byte sizes differ: {directory_rows!r}")
PY

port=$(python3 -c 'import socket; sock = socket.socket(); sock.bind(("127.0.0.1", 0)); print(sock.getsockname()[1]); sock.close()')
web_address="127.0.0.1:$port"
"$binary" web "$scan_root" --bind "$web_address" \
  > "$temporary_root/web.stdout" 2> "$temporary_root/web.stderr" &
server_pid=$!

python3 - "$web_address" "$scan_root" "${fixture_paths[@]}" <<'PY'
import csv
import html.parser
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

address, scan_root, *paths = sys.argv[1:]
metadata = {path: os.stat(path).st_size for path in paths}
expected_order = sorted(paths, key=lambda path: (-metadata[path], path))

class LargeFilesParser(html.parser.HTMLParser):
    def __init__(self):
        super().__init__()
        self.rows = []
        self.current = None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "tr" and "large-row" in attrs.get("class", "").split():
            self.current = {
                "order": attrs.get("data-order"),
                "size": attrs.get("data-logical-size"),
            }
        elif tag == "input" and self.current is not None and "large-select" in attrs.get("class", "").split():
            self.current["path"] = attrs.get("value")

    def handle_endtag(self, tag):
        if tag == "tr" and self.current is not None:
            self.rows.append(self.current)
            self.current = None

page = None
for _ in range(80):
    try:
        with urllib.request.urlopen(f"http://{address}/", timeout=2) as response:
            if response.status != 200:
                raise SystemExit(f"FAIL: web page returned HTTP {response.status}")
            page = response.read().decode("utf-8")
        break
    except (urllib.error.URLError, TimeoutError, ConnectionError):
        time.sleep(0.1)
if page is None:
    raise SystemExit("FAIL: web server did not start")

for marker in (
    'id="large-limit"',
    'id="large-sort"',
    'option value="directory"',
    'id="large-result-count"',
    'id="large-export"',
):
    if marker not in page:
        raise SystemExit(f"FAIL: web page is missing large-file control {marker!r}")

parser = LargeFilesParser()
parser.feed(page)
actual_paths = [row.get("path") for row in parser.rows]
actual_sizes = [row.get("size") for row in parser.rows]
if actual_paths != expected_order:
    raise SystemExit(f"FAIL: embedded web rows are not size-ranked: {actual_paths!r}")
if actual_sizes != [str(metadata[path]) for path in expected_order]:
    raise SystemExit(f"FAIL: embedded web rows have incorrect byte sizes: {actual_sizes!r}")
if [row.get("order") for row in parser.rows] != [str(index) for index in range(len(paths))]:
    raise SystemExit("FAIL: embedded web row order metadata is inconsistent")

selected = expected_order[:3]
body = urllib.parse.urlencode([("path", path) for path in selected]).encode("utf-8")
request = urllib.request.Request(
    f"http://{address}/large-files.csv",
    data=body,
    headers={"Content-Type": "application/x-www-form-urlencoded; charset=UTF-8"},
    method="POST",
)
with urllib.request.urlopen(request, timeout=5) as response:
    if response.status != 200:
        raise SystemExit(f"FAIL: CSV export returned HTTP {response.status}")
    if "spacehound-large-files.csv" not in response.headers.get("Content-Disposition", ""):
        raise SystemExit("FAIL: CSV export is missing its download filename")
    if "text/csv" not in response.headers.get("Content-Type", ""):
        raise SystemExit("FAIL: CSV export has an unexpected content type")
    csv_text = response.read().decode("utf-8-sig")
rows = list(csv.reader(csv_text.splitlines()))
expected_rows = [[path, str(metadata[path]), ".bin"] for path in selected]
if not rows or rows[0] != ["文件路径", "大小_字节", "文件类型"]:
    raise SystemExit(f"FAIL: unexpected web CSV header: {rows[:1]!r}")
if rows[1:] != expected_rows:
    raise SystemExit(f"FAIL: web CSV rows/byte sizes/order differ: {rows[1:]!r}")
PY

stop_server

source_manifest_after="$temporary_root/source-files-after.json"
write_source_manifest "$source_manifest_after"
if ! cmp -s "$source_manifest_before" "$source_manifest_after"; then
  diff -u "$source_manifest_before" "$source_manifest_after" >&2 || true
  fail 'CLI or web scan changed a fixture file'
fi

printf 'PASS: CLI prints exact human-readable capacities and Chinese/spaced paths with --limit\n'
printf 'PASS: CLI ranks by size, applies the default limit, and exports exact CSV rows\n'
printf 'PASS: CLI sorts by directory and applies an explicit limit\n'
printf 'PASS: real web page embeds ranked files and exposes limit/sort controls\n'
printf 'PASS: real web CSV endpoint exports selected paths, byte sizes, and order\n'
printf 'PASS: scanned fixture files remain unchanged; web server stopped cleanly\n'
