#!/usr/bin/env python3
import argparse
import json
import os
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


MIB = 1024 * 1024


def relative_changes(root, changes):
    return [
        (
            Path(change["path"]).relative_to(root).as_posix(),
            change["type"],
            change["previous_size"],
            change["current_size"],
            change["delta"],
        )
        for change in changes
    ]


def main():
    parser = argparse.ArgumentParser(description="实跑 Spacehound 快照和实时目录比较")
    parser.add_argument(
        "--binary",
        type=Path,
        default=Path(os.environ.get("CARGO_TARGET_DIR") or "target")
        / "release"
        / "spacehound",
        help="Spacehound 可执行文件路径，默认使用 release 构建",
    )
    binary = parser.parse_args().binary.resolve()
    if not binary.is_file():
        parser.error("未找到 Spacehound 可执行文件，请通过 --binary 指定路径")

    with TemporaryDirectory(prefix="spacehound-scan-diff-") as directory:
        scratch = Path(directory).resolve()
        root = scratch / "扫描目录"
        baseline = scratch / "基线.snapshot"
        current = scratch / "当前.snapshot"

        def cli(*args):
            result = subprocess.run(
                [binary, *args], capture_output=True, encoding="utf-8"
            )
            if result.returncode:
                details = result.stderr.strip().replace(str(scratch), "<临时目录>")
                raise SystemExit(f"{args[0]} 命令失败（退出码 {result.returncode}）\n{details}")
            return result.stdout

        log_file = root / "日志" / "应用.log"
        old_file = root / "归档" / "旧文件.bin"
        added_file = root / "缓存" / "构建" / "新包.bin"
        for file in (log_file, old_file):
            file.parent.mkdir(parents=True)
        log_file.write_bytes(b"l" * MIB)
        old_file.write_bytes(b"o" * (2 * MIB))
        cli("snapshot", root, "--output", baseline)

        with log_file.open("ab") as log:
            log.write(b"l" * (4 * MIB))
        old_file.unlink()
        old_file.parent.rmdir()
        added_file.parent.mkdir(parents=True)
        added_file.write_bytes(b"n" * (8 * MIB))

        report = json.loads(cli("compare", baseline, root, "--format", "json"))
        assert Path(report["root"]) == root, "扫描根目录不匹配"
        assert report["incomplete_directories"] == [], "临时样例应完整扫描"
        before = report["old_total_bytes"]
        after = report["current_total_bytes"]
        delta = report["total_delta"]
        assert (before, after, delta) == (3 * MIB, 13 * MIB, 10 * MIB), (
            f"总量不匹配，得到 {(before, after, delta)}"
        )

        directories = relative_changes(root, report["directories"])
        assert directories == [
            (".", "修改", 3 * MIB, 13 * MIB, 10 * MIB),
            ("缓存", "新增", 0, 8 * MIB, 8 * MIB),
            ("缓存/构建", "新增", 0, 8 * MIB, 8 * MIB),
            ("日志", "修改", MIB, 5 * MIB, 4 * MIB),
            ("归档", "删除", 2 * MIB, 0, -2 * MIB),
        ], f"目录变化及排序不匹配，得到 {directories}"
        files = relative_changes(root, report["file_changes"])
        assert files == [
            ("缓存/构建/新包.bin", "新增", None, 8 * MIB, 8 * MIB),
            ("日志/应用.log", "大小变化", MIB, 5 * MIB, 4 * MIB),
            ("归档/旧文件.bin", "删除", 2 * MIB, None, -2 * MIB),
        ], f"文件变化及排序不匹配，得到 {files}"

        cli("snapshot", root, "--output", current)
        saved_report = json.loads(cli("compare", baseline, current, "--format", "json"))
        assert saved_report == report, "实时比较与两份快照的比较结果有差异"

        print(f"扫描根目录总占用 {before} 字节 → {after} 字节，净变化 {delta:+} 字节")
        for title, changes in (("目录变化", directories), ("文件变化", files)):
            print(title)
            for path, kind, previous_size, current_size, change in changes:
                sizes = " → ".join(
                    "无" if size is None else f"{size} 字节"
                    for size in (previous_size, current_size)
                )
                print(f"  {kind}  {path}  {sizes}（{change:+} 字节）")
        print("实时比较与两份快照的比较结果一致。")


if __name__ == "__main__":
    main()
