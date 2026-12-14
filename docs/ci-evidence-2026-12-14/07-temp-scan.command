bash -c 
set -euo pipefail
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/资料"
printf 'small-file' > "$tmp/readme.txt"
printf 'large-file-for-scan-smoke' > "$tmp/资料/large.bin"
output="$(cargo run --locked --quiet -- scan --path "$tmp")"
printf '%s\n' "$output"
grep -Fxq '总占用 35 B · 2 个文件 · 2 个目录' <<<"$output"
grep -Fxq "$(printf '  %10s  %s' '25 B' "$tmp/资料")" <<<"$output"
grep -Fxq "$(printf '  %10s  %s' '25 B' "$tmp/资料/large.bin")" <<<"$output"

