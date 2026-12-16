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

temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-scan-exclusions.XXXXXX")
trap 'rm -rf -- "$temporary_root"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_root="$temporary_root/scan"
excluded_directory="$scan_root/ignored"
nested_directory="$excluded_directory/nested"
mkdir -p -- "$nested_directory"

included_file="$scan_root/keep.txt"
excluded_file="$excluded_directory/hidden.txt"
nested_excluded_file="$nested_directory/also-hidden.bin"
printf 'included content' > "$included_file"
printf 'excluded content' > "$excluded_file"
printf 'nested excluded content' > "$nested_excluded_file"

write_excluded_manifest() {
  python3 - "$1" "$excluded_file" "$nested_excluded_file" <<'PY'
import hashlib
import json
import sys
from pathlib import Path

manifest_file, *paths = sys.argv[1:]
manifest = []
for raw_path in paths:
    path = Path(raw_path)
    if not path.is_file():
        raise SystemExit(f"FAIL: excluded file disappeared: {path}")
    manifest.append({"path": raw_path, "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
Path(manifest_file).write_text(json.dumps(manifest, sort_keys=True), encoding="utf-8")
PY
}

excluded_manifest_before="$temporary_root/excluded-before.json"
write_excluded_manifest "$excluded_manifest_before"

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

preview_output=$("$binary" scan "$scan_root" --exclude-dir ignored --preview-scope)
if [[ "$preview_output" != *"扫描范围根目录：$scan_root"* ||
      "$preview_output" != *"实际规范化排除目录："* ||
      "$preview_output" != *"  $excluded_directory"* ]]; then
  printf 'FAIL: scope preview did not show the normalized root and exclusion\n%s\n' "$preview_output" >&2
  exit 1
fi

scan_output=$("$binary" scan "$scan_root" --exclude-dir ignored)
if [[ "$scan_output" != *"已应用排除目录："* ||
      "$scan_output" != *"  $excluded_directory"* ]]; then
  printf 'FAIL: scan output did not show the normalized applied exclusion\n%s\n' "$scan_output" >&2
  exit 1
fi

report_output=$("$binary" scan "$scan_root" --exclude-dir ignored --group-by directory)
python3 -c 'import json, sys; report = json.load(sys.stdin); expected = sys.argv[1]; actual = report.get("excluded_directories"); assert actual == [expected], f"unexpected report exclusions: {actual!r}"' \
  "$excluded_directory" <<< "$report_output"

default_snapshot="$temporary_root/default.json"
excluded_snapshot="$temporary_root/excluded.json"
"$binary" scan "$scan_root" --output "$default_snapshot" > "$temporary_root/default.stdout"
"$binary" scan "$scan_root" --exclude-dir ignored --output "$excluded_snapshot" \
  > "$temporary_root/excluded.stdout"

python3 - "$default_snapshot" "$excluded_snapshot" "$scan_root" "$included_file" "$excluded_file" "$nested_excluded_file" "$excluded_directory" "$nested_directory" <<'PY'
import json
import sys
from pathlib import Path

default_path, excluded_path, root, included, hidden, nested_hidden, ignored, nested = sys.argv[1:]
default = json.loads(Path(default_path).read_text(encoding="utf-8"))
excluded = json.loads(Path(excluded_path).read_text(encoding="utf-8"))

def file_paths(snapshot):
    return {entry["path"] for entry in snapshot["files"]}

expected_default = {included, hidden, nested_hidden}
if file_paths(default) != expected_default:
    raise SystemExit(f"FAIL: default scan did not include all fixture files: {default['files']!r}")
expected_excluded = {included}
if file_paths(excluded) != expected_excluded:
    raise SystemExit(f"FAIL: excluded scan included excluded files: {excluded['files']!r}")
if set(default["directories"]) != {root, ignored, nested}:
    raise SystemExit(f"FAIL: default scan directories were unexpected: {default['directories']!r}")
if set(excluded["directories"]) != {root}:
    raise SystemExit(f"FAIL: excluded scan retained excluded directories: {excluded['directories']!r}")
PY

excluded_manifest_after="$temporary_root/excluded-after.json"
write_excluded_manifest "$excluded_manifest_after"
if ! cmp -s "$excluded_manifest_before" "$excluded_manifest_after"; then
  printf 'FAIL: scanning changed the content of excluded files\n' >&2
  diff -u "$excluded_manifest_before" "$excluded_manifest_after" >&2 || true
  exit 1
fi

printf '%s\n' "$preview_output"
printf 'PASS: default scan includes excluded-tree files and directories\n'
printf 'PASS: excluded scan omits the excluded tree from its snapshot\n'
printf 'PASS: scope preview shows the normalized exclusion\n'
printf 'PASS: ordinary scan stdout shows the normalized applied exclusion\n'
printf 'PASS: report stdout lists the normalized exclusion in JSON\n'
printf 'PASS: excluded files still exist with unchanged SHA-256 hashes\n'
