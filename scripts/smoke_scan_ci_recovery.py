#!/usr/bin/env python3
"""使用已构建的 release 二进制回放真实目录扫描。"""

import json
import os
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def run(command):
    command = [str(argument) for argument in command]
    print("执行：" + shlex.join(command), flush=True)
    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"命令退出码为 {result.returncode}：{shlex.join(command)}"
            f"\n标准输出：\n{result.stdout}\n标准错误：\n{result.stderr}"
        )
    return result.stdout


def resolve_binary():
    metadata = json.loads(
        run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"])
    )
    executable = "spacehound.exe" if os.name == "nt" else "spacehound"
    binary = Path(metadata["target_directory"]) / "release" / executable
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(
            f"release 可执行文件不存在或不可执行：{binary}；"
            "请先运行 cargo build --release --locked"
        )
    return binary


def source_manifest(root):
    manifest = {}
    for path in [root, *root.rglob("*")]:
        metadata = path.stat()
        if path.is_dir():
            value = ("目录", metadata.st_mtime_ns)
        else:
            value = ("文件", path.read_bytes(), metadata.st_size, metadata.st_mtime_ns)
        manifest[str(path.relative_to(root))] = value
    return manifest


def main():
    binary = resolve_binary()
    with tempfile.TemporaryDirectory(
        prefix="spacehound-scan-ci-recovery-", dir=os.environ.get("TMPDIR")
    ) as temporary_directory:
        temporary_root = Path(temporary_directory).resolve()
        root = temporary_root / "扫描 样例"
        nested = root / "中文 资料"
        deep = nested / "二级 子目录"
        empty = root / "空 目录"
        deep.mkdir(parents=True)
        empty.mkdir()
        contents = {
            root / "根 文件.txt": b"root-ok",
            nested / "中文 数据.bin": bytes(range(31)),
            deep / "深层 文件.bin": b"d" * 257,
        }
        for path, content in contents.items():
            path.write_bytes(content)
        directory_sizes = {str(root): 295, str(nested): 288, str(deep): 257, str(empty): 0}
        expected_files = {
            str(path): (str(path.parent), len(content))
            for path, content in contents.items()
        }
        before = source_manifest(root)
        snapshot_path = temporary_root / "扫描 快照.json"
        if root in snapshot_path.parents:
            raise AssertionError("快照输出路径必须在扫描根目录之外")

        output = run(
            [binary, "scan", "--path", root, "--files", "--output", snapshot_path]
        )
        print(output, end="", flush=True)
        expected_lines = {
            f"Spacehound 扫描结果：{root}",
            "总占用 295 B · 3 个文件 · 4 个目录",
            "目录占用排行：",
            "空目录：",
            f"  {empty}",
            f"快照已保存：{snapshot_path}",
        }
        for path, size in directory_sizes.items():
            expected_lines.add(f"  {f'{size} B':>10}  {path}")
        for path, (_, size) in expected_files.items():
            expected_lines.add(f"  {f'{size} B':>10}  {path}")
        missing = expected_lines - set(output.splitlines())
        if missing:
            raise AssertionError(f"扫描文本缺少预期行：{sorted(missing)!r}\n{output}")
        if source_manifest(root) != before:
            raise AssertionError("默认扫描改变了源文件内容、大小、mtime 或目录项")

        report = json.loads(run([binary, "scan", "--path", root, "--group-by", "directory"]))
        if (report["total_bytes"], report["total_files"], report["total_directories"]) != (
            295, 3, 4
        ):
            raise AssertionError("完整报告的逻辑总字节数、文件数或目录数不符")
        actual_files = {
            entry["path"]: (entry["directory"], entry["size_bytes"])
            for entry in report["files"]
        }
        if actual_files != expected_files or len(report["files"]) != len(expected_files):
            raise AssertionError(f"文件路径、大小或父目录归属不符：{report['files']!r}")
        actual_sizes = {entry["path"]: entry["size_bytes"] for entry in report["dir_sizes"]}
        if actual_sizes != directory_sizes or len(report["dir_sizes"]) != len(directory_sizes):
            raise AssertionError(f"目录递归逻辑占用不符：{report['dir_sizes']!r}")

        snapshot = json.loads(snapshot_path.read_text(encoding="utf-8"))
        for label, document in (("完整报告", report), ("快照", snapshot)):
            if document["root"] != str(root):
                raise AssertionError(f"{label}的扫描根路径不符")
            directories = document["directories"]
            if set(directories) != set(directory_sizes) or len(directories) != 4:
                raise AssertionError(f"{label}的目录集合不符：{directories!r}")
            if document["incomplete_directories"]:
                raise AssertionError(f"{label}存在未完成扫描的目录")
        snapshot_files = {entry["path"]: entry["size"] for entry in snapshot["files"]}
        if snapshot_files != {path: size for path, (_, size) in expected_files.items()} or len(
            snapshot["files"]
        ) != len(expected_files):
            raise AssertionError(f"快照文件路径或大小不符：{snapshot['files']!r}")
        if source_manifest(root) != before:
            raise AssertionError("报告扫描改变了源文件内容、大小、mtime 或目录项")

    print("通过：release 扫描的逻辑总量为 295 字节，3 个文件、4 个目录")
    print("通过：中文及空格路径、文件大小、父目录归属和目录递归占用正确")
    print("通过：空目录完整保留，JSON 快照位于扫描根目录之外")
    print("通过：扫描前后源文件内容、大小、mtime 和目录项均未改变")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, KeyError, OSError, RuntimeError, TypeError, UnicodeError, ValueError) as error:
        print(f"失败：{error}", file=sys.stderr)
        raise SystemExit(1)
