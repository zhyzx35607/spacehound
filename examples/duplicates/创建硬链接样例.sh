#!/bin/sh
set -eu

sample_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
runtime_dir="$sample_dir/.runtime"
mkdir -p "$runtime_dir"
ln -f "$sample_dir/备份/2026年发票.txt" "$runtime_dir/2026年发票-硬链接.txt"
printf '已创建硬链接样例：%s\n' "$runtime_dir/2026年发票-硬链接.txt"
