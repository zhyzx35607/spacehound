#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C.UTF-8

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
: "${TMPDIR:?TMPDIR must be set}"
temporary_root=$(mktemp -d "$TMPDIR/spacehound-archive-candidates.XXXXXX")
cleanup() {
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT

scan_root="$temporary_root/scan"
mkdir -- "$scan_root"

old_file="$scan_root/old-archive.txt"
older_file="$scan_root/older-archive.txt"
recent_file="$scan_root/recent-not-archive.txt"
printf 'old archive fixture\n' > "$old_file"
printf 'older archive fixture with more bytes\n' > "$older_file"
printf 'recent fixture should be excluded\n' > "$recent_file"
touch -d '45 days ago' -- "$old_file"
touch -d '60 days ago' -- "$older_file"
touch -d '5 days ago' -- "$recent_file"

file_snapshot() {
  find "$scan_root" -type f -printf '%P\0' | LC_ALL=C sort -z |
    while IFS= read -r -d '' relative_path; do
      file="$scan_root/$relative_path"
      printf '%s|' "$relative_path"
      stat -c '%s|%y|' -- "$file"
      sha256sum -- "$file" | cut -d ' ' -f 1
    done
}

before_snapshot=$(file_snapshot)

csv_path="$temporary_root/archive-candidates.csv"
markdown_path="$temporary_root/archive-candidates.md"
if ! (cd -- "$repository_root" && cargo run --locked --quiet --bin spacehound -- \
  scan "$scan_root" --modified-before 30d --format csv --export "$csv_path") \
  > "$temporary_root/csv.stdout" 2> "$temporary_root/csv.stderr"; then
  printf 'FAIL: spacehound scan CSV export failed\n' >&2
  cat "$temporary_root/csv.stderr" >&2
  exit 1
fi
if ! (cd -- "$repository_root" && cargo run --locked --quiet --bin spacehound -- \
  scan "$scan_root" --modified-before 30d --format markdown --export "$markdown_path") \
  > "$temporary_root/markdown.stdout" 2> "$temporary_root/markdown.stderr"; then
  printf 'FAIL: spacehound scan Markdown export failed\n' >&2
  cat "$temporary_root/markdown.stderr" >&2
  exit 1
fi

for report in "$csv_path" "$markdown_path"; do
  if [[ ! -f "$report" ]]; then
    printf 'FAIL: expected report was not created: %s\n' "$report" >&2
    exit 1
  fi
  for header in '路径' '大小_字节' '最后修改时间'; do
    if ! grep -Fq -- "$header" "$report"; then
      printf 'FAIL: report is missing header %s: %s\n' "$header" "$report" >&2
      cat "$report" >&2
      exit 1
    fi
  done
  for expected_file in "$old_file" "$older_file"; do
    if ! grep -Fq -- "$expected_file" "$report"; then
      printf 'FAIL: expected old file is missing from %s: %s\n' "$report" "$expected_file" >&2
      cat "$report" >&2
      exit 1
    fi
  done
  if grep -Fq -- "$recent_file" "$report"; then
    printf 'FAIL: recent file was included in %s: %s\n' "$report" "$recent_file" >&2
    cat "$report" >&2
    exit 1
  fi
done

after_snapshot=$(file_snapshot)
if [[ "$before_snapshot" != "$after_snapshot" ]]; then
  printf 'FAIL: scan changed fixture files, contents, sizes, or modification times\n' >&2
  printf 'Before:\n%s\nAfter:\n%s\n' "$before_snapshot" "$after_snapshot" >&2
  exit 1
fi

printf 'PASS: old files are included and recent files excluded from CSV and Markdown exports\n'
printf 'PASS: reports include path, size, and modification-time headers\n'
printf 'PASS: scan leaves fixture files, contents, sizes, and modification times unchanged\n'
