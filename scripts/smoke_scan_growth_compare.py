#!/usr/bin/env python3
import argparse
import hashlib
import json
import os
import shlex
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


def source_manifest(roots):
    manifest = []
    for root in roots:
        if not root.is_dir():
            continue
        for path in sorted(path for path in root.rglob("*") if path.is_file()):
            content = path.read_bytes()
            manifest.append(
                (
                    root.name,
                    path.relative_to(root).as_posix(),
                    len(content),
                    hashlib.sha256(content).hexdigest(),
                )
            )
    return tuple(manifest)


def clean_text(text, scratch):
    return text.replace(str(scratch), "<临时目录>")


def run_cli(binary, scratch, args, roots, expect_success=True):
    command = [str(binary), *(str(argument) for argument in args)]
    before = source_manifest(roots)
    result = subprocess.run(
        command,
        capture_output=True,
        encoding="utf-8",
    )
    after = source_manifest(roots)

    stdout = clean_text(result.stdout, scratch)
    stderr = clean_text(result.stderr, scratch)
    print(f"命令：{shlex.join(command)}")
    print(f"退出码：{result.returncode}")
    print(f"stdout：\n{stdout if stdout else '<空>'}")
    print(f"stderr：\n{stderr if stderr else '<空>'}")

    if (result.returncode == 0) != expect_success:
        expectation = "成功" if expect_success else "失败"
        raise AssertionError(
            f"CLI 命令预期{expectation}，实际退出码 {result.returncode}"
        )
    if after != before:
        raise AssertionError("CLI 执行前后扫描源文件清单、字节数或 SHA-256 发生变化")
    return result


def saved_snapshot_path(result):
    prefix = "快照已保存："
    first_line = result.stdout.splitlines()[0]
    if not first_line.startswith(prefix):
        raise AssertionError(f"快照保存输出不匹配：{result.stdout}")
    return Path(first_line.removeprefix(prefix))


def relative_changes(root, changes):
    return [
        (
            Path(change["path"]).relative_to(root).as_posix() or ".",
            change["type"],
            change["previous_size"],
            change["current_size"],
            change["delta"],
        )
        for change in changes
    ]


def main():
    parser = argparse.ArgumentParser(description="实跑 Spacehound 快照磁盘增长比较")
    parser.add_argument(
        "--binary",
        type=Path,
        help="指定 Spacehound 可执行文件；默认使用 Cargo 调试构建产物",
    )
    args = parser.parse_args()
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    binary = (args.binary or target_dir / "debug" / "spacehound").resolve()
    if not binary.is_file():
        parser.error(f"未找到 Spacehound 可执行文件：{binary}")

    with TemporaryDirectory(prefix="spacehound growth compare ") as directory:
        scratch = Path(directory).resolve()
        root = scratch / "扫描 根目录 空间"
        other_root = scratch / "另一个 扫描根目录"
        growth_file = root / "扩写" / "可变 文件.txt"
        shrink_file = root / "缩小" / "缩小 文件.bin"
        removed_file = root / "删除" / "旧 文件.dat"
        unchanged_file = root / "保持" / "不变 文件.dat"
        added_file = root / "新增" / "新 文件.bin"

        for path in (growth_file, shrink_file, removed_file, unchanged_file):
            path.parent.mkdir(parents=True, exist_ok=True)
        growth_file.write_bytes(b"old")
        shrink_file.write_bytes(b"s" * 11)
        removed_file.write_bytes(b"r" * 7)
        unchanged_file.write_bytes(b"u" * 17)

        old_snapshot = scratch / "旧 快照.snapshot"
        current_snapshot = scratch / "当前 快照.snapshot"
        unchanged_snapshot = scratch / "未变化 快照.snapshot"
        other_snapshot = scratch / "其他根目录 快照.snapshot"
        roots = (root, other_root)

        saved_old = run_cli(
            binary,
            scratch,
            ("snapshot", root, "--output", old_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_old) != old_snapshot:
            raise AssertionError("基线快照未保存到扫描根目录之外的预期路径")

        growth_file.write_bytes(b"expanded")
        shrink_file.write_bytes(b"small")
        removed_file.unlink()
        removed_file.parent.rmdir()
        added_file.parent.mkdir(parents=True)
        added_file.write_bytes(b"n" * 257)

        saved_current = run_cli(
            binary,
            scratch,
            ("snapshot", root, "--output", current_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_current) != current_snapshot:
            raise AssertionError("当前快照未保存到扫描根目录之外的预期路径")

        baseline_contents = old_snapshot.read_bytes()
        existing_snapshot = run_cli(
            binary,
            scratch,
            ("snapshot", root, "--output", old_snapshot),
            roots,
            expect_success=False,
        )
        if "快照文件已存在" not in existing_snapshot.stderr:
            raise AssertionError(
                f"已有快照错误提示不正确：{existing_snapshot.stderr}"
            )
        if old_snapshot.read_bytes() != baseline_contents:
            raise AssertionError("CLI 覆盖了已有快照文件")

        if root in old_snapshot.parents:
            raise AssertionError("基线快照必须保存在扫描根目录之外")
        baseline_contents = old_snapshot.read_bytes()
        growth_result = run_cli(
            binary,
            scratch,
            ("compare", old_snapshot, root, "--format", "json"),
            roots,
        )
        if old_snapshot.read_bytes() != baseline_contents:
            raise AssertionError("当前目录比较修改了扫描根目录之外的基线快照")
        growth_report = json.loads(growth_result.stdout)
        if Path(growth_report["root"]) != root:
            raise AssertionError("增长比较报告中的扫描根目录不匹配")
        if growth_report["incomplete_directories"]:
            raise AssertionError(
                f"临时样例应完整扫描：{growth_report['incomplete_directories']}"
            )
        totals = (
            growth_report["old_total_bytes"],
            growth_report["current_total_bytes"],
            growth_report["total_delta"],
        )
        if totals != (38, 287, 249):
            raise AssertionError(f"总量不匹配，得到 {totals}")

        directories = relative_changes(root, growth_report["directories"])
        expected_directories = [
            ("新增", "新增", 0, 257, 257),
            (".", "修改", 38, 287, 249),
            ("扩写", "修改", 3, 8, 5),
            ("删除", "删除", 7, 0, -7),
            ("缩小", "修改", 11, 5, -6),
            ("保持", "未变化", 17, 17, 0),
        ]
        if directories != expected_directories:
            raise AssertionError(f"目录变化或增长排行不匹配，得到 {directories}")

        table_result = run_cli(
            binary,
            scratch,
            ("compare", old_snapshot, root),
            roots,
        )
        table = table_result.stdout
        if "按文件逻辑大小统计" not in table or "父目录和子目录不可相加" not in table:
            raise AssertionError("终端表格未说明目录统计口径和父子目录不可相加")
        if "之前 38 字节 · 当前 287 字节 · 净变化 +249 字节" not in table:
            raise AssertionError("终端表格未展示精确总量和净变化")
        growth_start = table.index("增长最多的目录：")
        shrink_start = table.index("缩减最多的目录：")
        growth_rows = []
        for line in table[growth_start:shrink_start].splitlines():
            columns = line.split(maxsplit=4)
            if len(columns) == 5 and columns[3] in {"新增", "修改", "删除", "未变化"}:
                growth_rows.append(tuple(columns))
        if growth_rows != [
            ("+257", "0", "257", "新增", "新增"),
            ("+5", "3", "8", "修改", "扩写"),
        ]:
            raise AssertionError(f"终端表格增长目录排序、相对路径或字节数不匹配：{growth_rows}")
        if "删除" not in table[shrink_start:table.index("未变化的目录：")]:
            raise AssertionError("终端表格未显示已消失目录")
        unchanged_start = table.index("未变化的目录：")
        file_changes_start = table.index("文件变化：", unchanged_start)
        unchanged_rows = []
        for line in table[unchanged_start:file_changes_start].splitlines():
            columns = line.split(maxsplit=4)
            if len(columns) == 5 and columns[3] in {"新增", "修改", "删除", "未变化"}:
                unchanged_rows.append(tuple(columns))
        if unchanged_rows != [("+0", "17", "17", "未变化", "保持")]:
            raise AssertionError(f"终端表格未正确显示未变化目录：{unchanged_rows}")

        files = relative_changes(root, growth_report["file_changes"])
        expected_files = [
            ("新增/新 文件.bin", "新增", None, 257, 257),
            ("删除/旧 文件.dat", "删除", 7, None, -7),
            ("缩小/缩小 文件.bin", "大小变化", 11, 5, -6),
            ("扩写/可变 文件.txt", "大小变化", 3, 8, 5),
        ]
        if files != expected_files:
            raise AssertionError(f"文件变化分类或大小不匹配，得到 {files}")
        if sum(change[-1] for change in files) != growth_report["total_delta"]:
            raise AssertionError("文件变化合计与扫描根目录净变化不一致")

        saved_unchanged = run_cli(
            binary,
            scratch,
            ("snapshot", root, "--output", unchanged_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_unchanged) != unchanged_snapshot:
            raise AssertionError("未变化快照未保存到扫描根目录之外的预期路径")
        unchanged_result = run_cli(
            binary,
            scratch,
            ("compare", current_snapshot, unchanged_snapshot, "--format", "json"),
            roots,
        )
        unchanged_report = json.loads(unchanged_result.stdout)
        unchanged_totals = (
            unchanged_report["old_total_bytes"],
            unchanged_report["current_total_bytes"],
            unchanged_report["total_delta"],
        )
        if unchanged_totals != (287, 287, 0):
            raise AssertionError(f"未变化快照总量或净差不匹配，得到 {unchanged_totals}")
        if unchanged_report["file_changes"]:
            raise AssertionError("未变化快照比较不应包含文件变化")
        unchanged_directories = relative_changes(root, unchanged_report["directories"])
        expected_unchanged_directories = [
            (".", "未变化", 287, 287, 0),
            ("保持", "未变化", 17, 17, 0),
            ("扩写", "未变化", 8, 8, 0),
            ("新增", "未变化", 257, 257, 0),
            ("缩小", "未变化", 5, 5, 0),
        ]
        if sorted(unchanged_directories) != sorted(expected_unchanged_directories):
            raise AssertionError(
                f"未变化快照应保留未变化目录记录，得到 {unchanged_directories}"
            )

        other_root.mkdir()
        (other_root / "另一个 文件.txt").write_bytes(b"other")
        saved_other = run_cli(
            binary,
            scratch,
            ("snapshot", other_root, "--output", other_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_other) != other_snapshot:
            raise AssertionError("另一根目录快照未保存到扫描目录之外的预期路径")
        mismatched = run_cli(
            binary,
            scratch,
            ("compare", old_snapshot, other_snapshot, "--format", "json"),
            roots,
            expect_success=False,
        )
        if "两个快照对应的扫描根目录范围不同" not in mismatched.stderr:
            raise AssertionError(f"根目录不匹配错误提示不正确：{mismatched.stderr}")

        existing_output = scratch / "已有目标 文件.json"
        original_output = b"keep this existing output unchanged\n"
        existing_output.write_bytes(original_output)
        overwrite = run_cli(
            binary,
            scratch,
            ("scan", root, "--output", existing_output),
            roots,
            expect_success=False,
        )
        if "快照文件已存在" not in overwrite.stderr:
            raise AssertionError(f"已有输出文件错误提示不正确：{overwrite.stderr}")
        if existing_output.read_bytes() != original_output:
            raise AssertionError("CLI 覆盖了已有输出文件")

        checked_files = len(source_manifest(roots))
        print(
            f"通过：增长 +249 字节，目录与文件变化符合预期；未变化比较为 0；"
            f"根目录不匹配和已有输出覆盖均被拒绝。"
        )
        print(f"扫描源文件字节清单与 SHA-256 在 CLI 调用前后保持不变（{checked_files} 个文件）。")


if __name__ == "__main__":
    main()
