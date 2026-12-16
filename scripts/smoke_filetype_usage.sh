#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export TMPDIR="${TMPDIR:-/tmp}"

exec python3 "$script_dir/smoke_filetype_usage.py" "$@"
