#!/usr/bin/env python3
"""Exercise named snapshot growth comparison against real temporary files."""

import argparse
import hashlib
import json
import os
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def resolve_binary(configured):
    if configured is not None:
        binary = configured.expanduser().resolve()
    else:
        target_directory = Path(os.environ.get("CARGO_TARGET_DIR", "target")).expanduser()
        if not target_directory.is_absolute():
            target_directory = REPOSITORY_ROOT / target_directory
        executable = "spacehound.exe" if os.name == "nt" else "spacehound"
        binary = (target_directory / "release" / executable).resolve()

    if not binary.is_file() or (os.name != "nt" and not os.access(binary, os.X_OK)):
        raise RuntimeError(
            f"未找到可执行的 Spacehound：{binary}；"
            "请先构建 release 二进制，或通过 --binary 指定"
        )
    return binary


def source_manifest(root):
    manifest = {}
    for path in [root, *sorted(root.rglob("*"))]:
        relative = path.relative_to(root).as_posix() or "."
        if path.is_dir():
            manifest[relative] = ("directory",)
        else:
            contents = path.read_bytes()
            manifest[relative] = (
                "file",
                len(contents),
                hashlib.sha256(contents).digest(),
            )
    return manifest


def run_cli(binary, root, *arguments):
    command = [str(binary), *(str(argument) for argument in arguments)]
    before = source_manifest(root)
    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    after = source_manifest(root)
    if after != before:
        changed = sorted(
            path for path in before.keys() | after.keys()
            if before.get(path) != after.get(path)
        )
        raise AssertionError(f"CLI 改写或改变了扫描目标：{changed!r}")
    if result.returncode:
        raise RuntimeError(
            f"命令失败（退出码 {result.returncode}）：{command!r}\n"
            f"标准输出：\n{result.stdout}\n标准错误：\n{result.stderr}"
        )
    print(f"$ {shlex.join(command)}", flush=True)
    print(result.stdout, end="", flush=True)
    if result.stderr:
        print(result.stderr, end="", file=sys.stderr, flush=True)
    print("退出码：0", flush=True)
    return result.stdout


def saved_snapshot_path(output):
    prefix = "快照已保存："
    first_line = output.splitlines()[0] if output.splitlines() else ""
    if not first_line.startswith(prefix):
        raise AssertionError(f"快照保存输出不匹配：{output!r}")
    return Path(first_line.removeprefix(prefix)).resolve()


def verify_snapshot_list(output, expected):
    entries = [
        line for line in output.splitlines()
        if line.startswith("  ") and " · " in line
    ]
    names = {line.split(" · ", 1)[0].strip() for line in entries}
    if names != set(expected) or len(entries) != len(expected):
        raise AssertionError(f"具名快照列表不匹配：{output!r}")

    for name, (file_count, total_bytes, path) in expected.items():
        matches = [line for line in entries if line.startswith(f"  {name} · ")]
        expected_details = (
            f" · {file_count} 个文件 · 占用 {total_bytes} B · {path}"
        )
        if len(matches) != 1 or expected_details not in matches[0]:
            raise AssertionError(
                f"具名快照 {name!r} 的文件数、字节数或路径不匹配：{matches!r}"
            )


def relative_file_changes(root, changes):
    result = {}
    for change in changes:
        path = Path(change["path"]).relative_to(root).as_posix()
        if path in result:
            raise AssertionError(f"比较结果重复列出文件：{path}")
        result[path] = (
            change["type"],
            change["previous_size"],
            change["current_size"],
            change["delta"],
        )
    return result


def relative_directory_changes(root, changes):
    result = {}
    for change in changes:
        path = Path(change["path"]).relative_to(root).as_posix()
        if path in result:
            raise AssertionError(f"比较结果重复列出目录：{path}")
        result[path] = (
            change["type"],
            change["previous_size"],
            change["current_size"],
            change["delta"],
        )
    return result


def main():
    parser = argparse.ArgumentParser(
        description="实跑具名快照的新增、扩容、删除和无变化比较"
    )
    parser.add_argument(
        "--binary", "--bin", dest="binary", type=Path,
        help="已编译的 Spacehound 路径（默认使用 release 构建产物）",
    )
    binary = resolve_binary(parser.parse_args().binary)

    with tempfile.TemporaryDirectory(prefix="spacehound scan recovery ") as directory:
        scratch = Path(directory).resolve()
        root = scratch / "中文 扫描 根目录"
        expanded_file = root / "扩容 目录" / "扩容 文件.bin"
        deleted_file = root / "删除 目录" / "删除 文件.bin"
        unchanged_file = root / "无变化 目录" / "无变化 文件.bin"
        added_file = root / "新增 目录" / "新增 文件.bin"

        for path in (expanded_file, deleted_file, unchanged_file):
            path.parent.mkdir(parents=True, exist_ok=True)
        expanded_file.write_bytes(b"old")
        deleted_file.write_bytes(b"d" * 7)
        unchanged_file.write_bytes(b"u" * 17)
        if " " not in str(root) or "中文" not in str(root):
            raise AssertionError("临时扫描根路径必须同时包含中文和空格")

        before_manifest = source_manifest(root)
        before_output = run_cli(binary, root, "snapshot", root, "--name", "before")
        before_snapshot = saved_snapshot_path(before_output)
        if root in before_snapshot.parents or not before_snapshot.is_file():
            raise AssertionError("具名基线快照路径或文件不正确")
        if source_manifest(root) != before_manifest:
            raise AssertionError("保存基线快照改写了扫描目标")

        expanded_file.write_bytes(b"expanded")
        deleted_file.unlink()
        deleted_file.parent.rmdir()
        added_file.parent.mkdir(parents=True)
        added_file.write_bytes(b"a" * 11)
        current_manifest = source_manifest(root)

        current_output = run_cli(binary, root, "snapshot", root, "--name", "after")
        current_snapshot = saved_snapshot_path(current_output)
        if root in current_snapshot.parents or not current_snapshot.is_file():
            raise AssertionError("当前具名快照路径或文件不正确")
        if source_manifest(root) != current_manifest:
            raise AssertionError("保存当前快照改写了扫描目标")

        listing = run_cli(binary, root, "snapshots", root)
        verify_snapshot_list(
            listing,
            {
                "before": (3, 27, before_snapshot),
                "after": (3, 36, current_snapshot),
            },
        )

        comparison_output = run_cli(
            binary,
            root,
            "compare",
            "before",
            "after",
            "--root",
            root,
            "--format",
            "json",
        )
        comparison = json.loads(comparison_output)
        if Path(comparison["root"]) != root:
            raise AssertionError(f"比较报告扫描根目录不匹配：{comparison['root']!r}")
        if comparison["incomplete_directories"]:
            raise AssertionError(
                f"临时样例应完整扫描：{comparison['incomplete_directories']!r}"
            )
        totals = (
            comparison["old_total_bytes"],
            comparison["current_total_bytes"],
            comparison["total_delta"],
        )
        if totals != (27, 36, 9):
            raise AssertionError(f"总字节数不匹配，得到 {totals!r}")

        expected_changes = {
            "新增 目录/新增 文件.bin": ("新增", None, 11, 11),
            "删除 目录/删除 文件.bin": ("删除", 7, None, -7),
            "扩容 目录/扩容 文件.bin": ("大小变化", 3, 8, 5),
        }
        actual_changes = relative_file_changes(root, comparison["file_changes"])
        if actual_changes != expected_changes:
            raise AssertionError(f"文件变化分类或精确字节数不匹配：{actual_changes!r}")
        expected_directory_changes = {
            ".": ("修改", 27, 36, 9),
            "新增 目录": ("新增", 0, 11, 11),
            "删除 目录": ("删除", 7, 0, -7),
            "扩容 目录": ("修改", 3, 8, 5),
        }
        actual_directory_changes = relative_directory_changes(
            root, comparison["directories"]
        )
        if actual_directory_changes != expected_directory_changes:
            raise AssertionError(
                f"目录变化分类或精确字节数不匹配：{actual_directory_changes!r}"
            )
        if "无变化 目录" in actual_directory_changes:
            raise AssertionError("17 字节无变化目录不应出现在目录变化清单中")
        if unchanged_file.stat().st_size != 17 or (
            unchanged_file.relative_to(root).as_posix() in actual_changes
        ):
            raise AssertionError("17 字节无变化文件应保留且不出现在变化清单中")
        if sum(change[3] for change in actual_changes.values()) != 9:
            raise AssertionError("文件新增、扩容、删除的净变化应精确为 9 字节")

        table_output = run_cli(
            binary,
            root,
            "compare",
            "before",
            "after",
            "--root",
            root,
        )
        expected_summary = (
            "扫描目录净变化：+9 B · 当前总占用 36 B · 之前总占用 27 B"
        )
        if not any(line.startswith(expected_summary) for line in table_output.splitlines()):
            raise AssertionError(f"before → after 文本总量方向或净增长不匹配：{table_output!r}")
        growth_section = table_output.split("增长最多的目录：", 1)[1].split(
            "缩减最多的目录：", 1
        )[0]
        growth_rows = [
            line
            for line in growth_section.splitlines()
            if "新增 目录" in line or "扩容 目录" in line
        ]
        if len(growth_rows) != 2:
            raise AssertionError(f"增长目录排行缺少新增或扩容目录：{growth_rows!r}")
        expected_growth_rows = (
            ("+11 B", "当前 11 B", "之前 0 B", "新增 目录", "状态 新增"),
            ("+5 B", "当前 8 B", "之前 3 B", "扩容 目录", "状态 修改"),
        )
        for row, expected in zip(growth_rows, expected_growth_rows, strict=True):
            normalized_row = " ".join(row.split())
            if not all(value in normalized_row for value in expected):
                raise AssertionError(f"增长目录排序或前后大小不匹配：{row!r}")

        reverse = json.loads(run_cli(
            binary, root, "compare", "after", "before", "--root", root,
            "--format", "json",
        ))
        reverse_totals = (
            reverse["old_total_bytes"],
            reverse["current_total_bytes"],
            reverse["total_delta"],
        )
        if reverse_totals != (36, 27, -9):
            raise AssertionError(f"after → before 总量方向不匹配：{reverse_totals!r}")
        reverse_files = relative_file_changes(root, reverse["file_changes"])
        if reverse_files != {
            "新增 目录/新增 文件.bin": ("删除", 11, None, -11),
            "删除 目录/删除 文件.bin": ("新增", None, 7, 7),
            "扩容 目录/扩容 文件.bin": ("大小变化", 8, 3, -5),
        }:
            raise AssertionError(f"反向文件变化分类或符号不匹配：{reverse_files!r}")
        reverse_directories = relative_directory_changes(root, reverse["directories"])
        if reverse_directories != {
            ".": ("修改", 36, 27, -9),
            "新增 目录": ("删除", 11, 0, -11),
            "删除 目录": ("新增", 0, 7, 7),
            "扩容 目录": ("修改", 8, 3, -5),
        }:
            raise AssertionError(f"反向目录变化分类或符号不匹配：{reverse_directories!r}")

        unchanged = json.loads(run_cli(
            binary, root, "compare", "after", "after", "--root", root,
            "--format", "json",
        ))
        unchanged_totals = (
            unchanged["old_total_bytes"],
            unchanged["current_total_bytes"],
            unchanged["total_delta"],
        )
        if unchanged_totals != (36, 36, 0):
            raise AssertionError(f"相同具名快照的总量不匹配：{unchanged_totals!r}")
        if unchanged["file_changes"] or unchanged["directories"]:
            raise AssertionError("相同具名快照不应列出文件或目录变化")
        for report in (reverse, unchanged):
            if Path(report["root"]) != root or report["incomplete_directories"]:
                raise AssertionError("反向或无变化比较的根目录或完整性不匹配")
        if source_manifest(root) != current_manifest:
            raise AssertionError("快照列表或比较改写了扫描目标")

    print("通过：中文及空格临时路径完成 before/after 具名快照保存与列表")
    print("通过：新增 11 B、扩容 +5 B、删除 −7 B；净变化 +9 B")
    print("通过：目录新增、扩容、删除及根目录累计字节精确匹配")
    print("通过：before 27 B → after 36 B，增长排行按 +11 B、+5 B 降序")
    print("通过：反向 after 36 B → before 27 B，净变化 −9 B，分类和符号互换")
    print("通过：after → after 为 36 B → 36 B，净变化 0，文件及目录变化均为空")
    print("通过：17 B 无变化文件未列入变化，扫描目标内容未被 CLI 改写")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, KeyError, OSError, RuntimeError, TypeError, UnicodeError, ValueError) as error:
        print(f"失败：{error}", file=sys.stderr)
        raise SystemExit(1)
