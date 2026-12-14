bash -c 
set -euo pipefail
sample_dir="$(pwd)/examples/duplicates"
trap 'rm -rf "$sample_dir/.runtime"' EXIT
./examples/duplicates/创建硬链接样例.sh
before="$(sha256sum "$sample_dir/备份/2026年发票.txt" "$sample_dir/下载/发票-副本.txt" "$sample_dir/备份/旅行计划.txt" "$sample_dir/照片/旅行计划.txt")"
output="$(cargo run --quiet -- duplicates "$sample_dir")"
printf '%s\n' "$output"
grep -Fq '1 组' <<<"$output"
grep -Fq '重复文件占用 234 B' <<<"$output"
grep -Fq '可释放空间 78 B' <<<"$output"
grep -Fq "$sample_dir/备份/2026年发票.txt" <<<"$output"
grep -Fq "$sample_dir/下载/发票-副本.txt" <<<"$output"
grep -Fq "$sample_dir/.runtime/2026年发票-硬链接.txt" <<<"$output"
! grep -Fq "$sample_dir/备份/旅行计划.txt" <<<"$output"
! grep -Fq "$sample_dir/照片/旅行计划.txt" <<<"$output"
after="$(sha256sum "$sample_dir/备份/2026年发票.txt" "$sample_dir/下载/发票-副本.txt" "$sample_dir/备份/旅行计划.txt" "$sample_dir/照片/旅行计划.txt")"
test "$before" = "$after"

