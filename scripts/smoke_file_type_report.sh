#!/usr/bin/env bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
temporary_root=$(mktemp -d "${TMPDIR:-/tmp}/spacehound-file-type-report.XXXXXX")
trap 'rm -rf -- "$temporary_root"' EXIT

target_directory=${CARGO_TARGET_DIR:-$repository_root/target}
if [[ "$target_directory" != /* ]]; then
  target_directory=$repository_root/$target_directory
fi
(cd -- "$repository_root" && CARGO_TARGET_DIR="$target_directory" cargo build --quiet --locked --bin spacehound)

python3 - "$target_directory/debug/spacehound" "$temporary_root" <<'PY'
import codecs
import csv
import io
import re
import subprocess
import sys
from pathlib import Path


def expect(label, actual, expected):
    if actual != expected:
        raise SystemExit(f"FAIL: {label}\nExpected: {expected!r}\nActual:   {actual!r}")


def read_csv(label, data, header):
    expect(f"{label} UTF-8 BOM", data[:3], codecs.BOM_UTF8)
    rows = csv.reader(io.StringIO(data.decode("utf-8-sig"), newline=""), strict=True)
    expect(f"{label} columns", next(rows, []), header.split(","))
    return list(rows)


def add_file(totals, key, size):
    count, byte_count = totals.get(key, (0, 0))
    totals[key] = count + 1, byte_count + size


def percent(size, total):
    return f"{100 * size / total:.2f}%"


def cli_path(path):
    return str(path).replace("\\", "\\\\").replace('"', '\\"')


binary = Path(sys.argv[1])
temporary_root = Path(sys.argv[2]).resolve()
scan_root = temporary_root / "data"
exports = temporary_root / "exports"
exports.mkdir()

fixtures = [
    ('media/clips/片段, "一" & two.MP4', "视频", ".mp4", 31),
    ("media/more/clip.mp4", "视频", ".mp4", 19),
    ("media/covers/cover.JpG", "图片", ".jpg", 16),
    ("sound.MP3", "音频", ".mp3", 14),
    ("backups/archive.TAR.GZ", "压缩包", ".tar.gz", 11),
    ("notes.TXT", "其他", ".txt", 6),
    ("README", "其他", "[无扩展名]", 3),
]
category_totals = {}
categories_by_row = {}
files_by_extension = {}
for relative, category, extension, size in fixtures:
    path = scan_root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"x" * size)
    files_by_extension.setdefault(extension, []).append((path, size))
    directory = relative.split("/", 1)[0] if "/" in relative else "根目录直属文件"
    add_file(category_totals, category, size)
    add_file(categories_by_row, ("类型总计", category, "", ""), size)
    add_file(categories_by_row, ("扩展名", category, extension, ""), size)
    add_file(categories_by_row, ("目录分布", category, "", directory), size)

total_bytes = sum(size for _, _, _, size in fixtures)
extension_bytes = {
    extension: sum(size for _, size in files)
    for extension, files in files_by_extension.items()
}
extensions_by_size = sorted(extension_bytes, key=lambda ext: (-extension_bytes[ext], ext))


def run(command, *args):
    return subprocess.run(
        [binary, command, scan_root, *args], stdout=subprocess.PIPE, check=True
    ).stdout


scan = run("scan").decode("utf-8")
expect(
    "scan totals",
    re.findall(r"^总占用 (\d+) B · (\d+) 个文件 ·", scan, re.MULTILINE),
    [(str(total_bytes), str(len(fixtures)))],
)
category_lines = re.findall(r"^  (\S+) +([0-9]+) 个文件 +(\d+) B ", scan, re.MULTILINE)
expect(
    "scan category totals",
    sorted((category, int(count), int(size)) for category, count, size in category_lines),
    sorted((category, count, size) for category, (count, size) in category_totals.items()),
)

category_export = exports / "categories.csv"
run("types", "--export", category_export)
expect(
    "category CSV rows",
    sorted(read_csv(
        "category CSV",
        category_export.read_bytes(),
        "统计行,类型,扩展名,目录,文件数,占用字节,占全部空间比例,占类型空间比例",
    )),
    sorted(
        [*key, str(count), str(size), percent(size, total_bytes),
         percent(size, category_totals[key[1]][1])]
        for key, (count, size) in categories_by_row.items()
    ),
)
expect(
    "extension summary CSV rows",
    read_csv("extension summary CSV", run("types", "--format", "csv"),
             "扫描范围,扩展名,文件数,占用字节,占比"),
    [
        [str(scan_root), extension, str(len(files_by_extension[extension])),
         str(extension_bytes[extension]), percent(extension_bytes[extension], total_bytes)]
        for extension in extensions_by_size
    ],
)


def expect_file_list(label, data, extensions):
    heading = "按扩展名文件清单："
    _, found, listing = data.decode("utf-8").partition(heading)
    expect(f"{label} heading", found, heading)
    expected_paths = [
        cli_path(path)
        for extension in extensions
        for path, _ in files_by_extension[extension]
    ]
    paths = sorted(
        cli_path(path)
        for extension_files in files_by_extension.values()
        for path, _ in extension_files
        if cli_path(path) in listing
    )
    expect(f"{label} paths", paths, sorted(expected_paths))


def expect_file_csv(label, data, extensions):
    expected_rows = []
    for extension in extensions:
        files = files_by_extension[extension]
        size = extension_bytes[extension]
        expected_rows.append(
            ["汇总", str(scan_root), extension, str(len(files)), str(size),
             percent(size, total_bytes), ""]
        )
        for path, size in files:
            expected_rows.append(
                ["文件", str(scan_root), extension, "1", str(size),
                 percent(size, total_bytes), str(path)]
            )
    expect(
        f"{label} rows",
        read_csv(label, data, "统计行,扫描范围,扩展名,文件数,占用字节,占比,文件路径"),
        expected_rows,
    )


expect_file_list("scan file list", run("scan", "--files"), extensions_by_size)
expect_file_list("types file list", run("types", "--files"), extensions_by_size)

full_export = exports / "all-files.csv"
run("types", "--files-export", full_export)
expect_file_csv("all files CSV", full_export.read_bytes(), extensions_by_size)

filtered_export = exports / "video-files.csv"
expect_file_list(
    "MP4 file list",
    run("types", "--extension", ".MP4", "--files", "--files-export", filtered_export),
    [".mp4"],
)
expect_file_csv("MP4 files CSV", filtered_export.read_bytes(), [".mp4"])
filtered_table = run("types", "--extension", ".MP4").decode("utf-8")
expect(
    "filtered table summary rows",
    re.findall(r"^(\S+)\s+(\d+)\s+.*\(\s*(\d+) B\)", filtered_table, re.MULTILINE),
    [(".mp4", "2", "50")],
)
expect_file_list("filtered table file list", filtered_table.encode("utf-8"), [".mp4"])
expect("filtered table omits unfiltered category totals", "类型汇总" in filtered_table, False)
expect_file_csv(
    "extensionless files CSV",
    run("types", "--extension", "[无扩展名]", "--format", "csv"),
    ["[无扩展名]"],
)

print(f"PASS: scan and types report {len(fixtures)} files and {total_bytes} bytes")
print("PASS: types exports reconcile category, extension, directory, and file rows")
PY
