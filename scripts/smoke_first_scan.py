#!/usr/bin/env python3
"""验证首次扫描的逻辑统计、排行、可直接复制的续扫命令及只读行为。"""

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
FIXTURE_FILES = {
    "根文件.txt": b"R" * 7,
    "大空间 目录/一级.bin": b"A" * 13,
    "大空间 目录/子'目录/二级.bin": b"B" * 29,
    "小空间目录/小文件.bin": b"C" * 11,
}


def run(command, cwd):
    result = subprocess.run(
        command, cwd=cwd, capture_output=True, encoding="utf-8", errors="replace"
    )
    if result.returncode:
        raise RuntimeError(
            f"命令执行失败（退出码 {result.returncode}）：{command!r}\n"
            f"标准输出：\n{result.stdout}\n标准错误：\n{result.stderr}"
        )
    return result.stdout


def resolve_binary(option):
    if option:
        binary = Path(option).expanduser().resolve()
    else:
        output = run(
            ["cargo", "build", "--release", "--locked", "--bin", "spacehound",
             "--message-format=json"], REPOSITORY_ROOT
        )
        binary = None
        for line in output.splitlines():
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                continue
            if (message.get("reason") == "compiler-artifact"
                    and message.get("target", {}).get("name") == "spacehound"
                    and message.get("executable")):
                binary = (REPOSITORY_ROOT / message["executable"]).resolve()
        if binary is None:
            raise RuntimeError("Cargo 构建成功，但没有返回 spacehound 可执行产物。")
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"可执行文件不存在或不可执行：{binary}")
    return binary


def create_fixture(temporary):
    root = temporary / "中文 扫描'样例"
    files = {root / name: content for name, content in FIXTURE_FILES.items()}
    for path, content in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
    alias = root / "小空间目录/硬链接 根文件.txt"
    os.link(root / "根文件.txt", alias)
    files[alias] = FIXTURE_FILES["根文件.txt"]
    return root, files


def manifest(root):
    entries = {}
    for path in [root, *sorted(root.rglob("*"))]:
        metadata = path.lstat()
        content = (os.readlink(path) if path.is_symlink() else
                   path.read_bytes() if path.is_file() else None)
        entries[str(path.relative_to(root))] = (
            metadata.st_mode, metadata.st_mtime_ns, content
        )
    return entries


def section(output, heading):
    marker = f"\n{heading}\n"
    assert output.count(marker) == 1, f"报告章节缺失或重复：{heading}\n{output}"
    return output.split(marker, 1)[1].split("\n\n", 1)[0].splitlines()


def parse_row(line):
    match = re.fullmatch(r"\s+(\d+) B\s{2,}(.+)", line)
    assert match, f"排行行格式错误：{line!r}"
    return int(match.group(1)), match.group(2)


def ranked(sizes):
    return sorted(
        ((size, str(path)) for path, size in sizes.items()),
        key=lambda row: (-row[0], row[1]),
    )[:10]


def verify_report(output, root, fixture_files, binary):
    files = {path: len(content) for path, content in fixture_files.items()
             if path.is_relative_to(root)}
    directories = {root: 0}
    for path, size in files.items():
        parent = path.parent
        while True:
            directories[parent] = directories.get(parent, 0) + size
            if parent == root:
                break
            parent = parent.parent
    summary = (f"总占用 {sum(files.values())} B · {len(files)} 个文件 · "
               f"{len(directories)} 个目录")
    lines = output.splitlines()
    assert lines[0] == f"Spacehound 扫描结果：{root}", f"扫描目标不符：\n{output}"
    assert summary in lines, f"摘要不符，预期：{summary}\n{output}"
    assert "逻辑" in output and "不能直接相加" in output, "缺少逻辑累计口径说明"
    directory_lines = section(output, "目录占用排行：")
    assert len(directory_lines) % 2 == 0, "目录排行缺少逐项续扫命令"
    actual = [parse_row(line) for line in directory_lines[::2]]
    expected = ranked(directories)
    assert actual == expected, f"目录逻辑累计值或排序不符：{actual!r} != {expected!r}"
    commands = []
    for row, command in zip(actual, directory_lines[1::2]):
        command = command.strip()
        assert shlex.split(command) == [str(binary), "scan", row[1]], (
            f"续扫命令必须使用真实可执行文件绝对路径并对应排行目录：{command!r}"
        )
        commands.append(command)
    continuations = [line.removeprefix("继续扫描：") for line in lines
                     if line.startswith("继续扫描：")]
    largest = next((row for row in expected if row[1] != str(root)), None)
    if largest:
        assert (f"最大子目录（不含扫描根目录）：{largest[0]} B  {largest[1]}"
                in lines), "最大非根目录不符"
        expected_command = commands[expected.index(largest)]
        assert continuations == [expected_command], "显式续扫与最大非根目录命令不符"
        commands.extend(continuations)
    else:
        assert not continuations, "没有子目录时不应输出续扫命令"
    actual_files = [parse_row(line) for line in section(output, "大文件排行：")]
    assert actual_files == ranked(files), f"文件路径、逻辑大小或排序不符：{actual_files!r}"
    return summary, commands


def execute_command(command, cwd):
    output = run(
        ["sh", "-c", f"set -e\n{command}\nprintf '\\000%s' \"$PWD\""], cwd
    )
    report, marker, actual_cwd = output.rpartition("\0")
    assert marker and actual_cwd == str(cwd), "续扫命令改变了 shell 工作目录"
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", help="使用已经构建的可执行文件，不再运行 Cargo")
    source_binary = resolve_binary(parser.parse_args().binary)
    with tempfile.TemporaryDirectory(prefix="spacehound-first-scan-") as directory:
        temporary = Path(directory).resolve()
        binary = temporary / "中文 程序'目录" / "spacehound"
        binary.parent.mkdir()
        shutil.copy2(source_binary, binary)
        root, files = create_fixture(temporary)
        cwd = temporary / "无关 工作目录"
        cwd.mkdir()
        before = manifest(root)
        try:
            print(f"实际构建产物：{source_binary}\n路径引用验证副本：{binary}")
            output = run([str(binary), "scan", str(root)], cwd)
            print(f"首次扫描真实输出：\n{output}", end="")
            _, commands = verify_report(output, root, files, binary)
            for index, command in enumerate(commands, 1):
                target = Path(shlex.split(command)[2])
                report = execute_command(command, cwd)
                summary, _ = verify_report(report, target, files, binary)
                print(f"续扫实跑 {index}/{len(commands)}：{command}")
                print(f"  已核对目标 {target} · {summary} · 工作目录未变")
        finally:
            assert manifest(root) == before, "扫描改变了源目录清单、内容或 mtime_ns"
    print("验证通过：逻辑统计、排行、全部续扫命令及源目录只读检查均正确。")


if __name__ == "__main__":
    main()
