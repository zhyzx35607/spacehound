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

        def saved_snapshot_path(output):
            prefix = "快照已保存："
            first_line = output.splitlines()[0]
            assert first_line.startswith(prefix), f"快照保存输出不匹配：{output}"
            return Path(first_line.removeprefix(prefix))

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
        baseline = saved_snapshot_path(cli("snapshot", root, "--name", "smoke-old"))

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
            ("归档", "消失", 2 * MIB, 0, -2 * MIB),
        ], f"目录变化及排序不匹配，得到 {directories}"
        files = relative_changes(root, report["file_changes"])
        assert files == [
            ("缓存/构建/新包.bin", "新增", None, 8 * MIB, 8 * MIB),
            ("日志/应用.log", "大小变化", MIB, 5 * MIB, 4 * MIB),
            ("归档/旧文件.bin", "消失", 2 * MIB, None, -2 * MIB),
        ], f"文件变化及排序不匹配，得到 {files}"
        file_delta_sum = sum(change[-1] for change in files)
        directory_rollup_delta_sum = sum(change[-1] for change in directories)
        assert file_delta_sum == delta, (
            f"文件变化净增应与根目录净增相等，得到 {file_delta_sum} 与 {delta}"
        )
        assert directory_rollup_delta_sum == 28 * MIB, (
            "目录变化包含父子级汇总，预期展示行合计为 28 MiB，"
            f"得到 {directory_rollup_delta_sum} 字节"
        )
        assert directory_rollup_delta_sum != delta, (
            "目录父子级汇总不可重复累计为根目录净增"
        )

        current = saved_snapshot_path(cli("snapshot", root, "--name", "smoke-new"))
        named_snapshots = cli("snapshots", root)
        assert "smoke-old" in named_snapshots and "smoke-new" in named_snapshots, (
            f"具名快照历史列表缺少保存项：{named_snapshots}"
        )
        saved_report = json.loads(cli("compare", baseline, current, "--format", "json"))
        assert saved_report == report, "实时比较与两份快照的比较结果有差异"
        reverse_report = json.loads(cli("compare", current, baseline, "--format", "json"))
        assert (
            reverse_report["old_total_bytes"],
            reverse_report["current_total_bytes"],
            reverse_report["total_delta"],
        ) == (13 * MIB, 3 * MIB, -10 * MIB), "交换基线后总量与净变化应反向"
        reverse_files = relative_changes(root, reverse_report["file_changes"])
        assert reverse_files == [
            ("缓存/构建/新包.bin", "消失", 8 * MIB, None, -8 * MIB),
            ("日志/应用.log", "大小变化", 5 * MIB, MIB, -4 * MIB),
            ("归档/旧文件.bin", "新增", None, 2 * MIB, 2 * MIB),
        ], f"新增与消失应相对于所选基线判定，得到 {reverse_files}"

        incomplete_root = scratch / "不完整扫描目录"
        unreadable_directory = incomplete_root / "无权访问"
        unreadable_directory.mkdir(parents=True)
        (unreadable_directory / "隐藏文件.bin").write_bytes(b"hidden")
        visible_file = incomplete_root / "可读文件.txt"
        visible_file.write_bytes(b"visible")
        incomplete_baseline = scratch / "incomplete.snapshot"
        cli("snapshot", incomplete_root, "--output", incomplete_baseline)
        unreadable_directory.chmod(0)
        scratch.chmod(0o755)
        privilege = {"user": 65534, "group": 65534} if os.geteuid() == 0 else {}
        incomplete_result = subprocess.run(
            [
                binary,
                "compare",
                incomplete_baseline,
                incomplete_root,
                "--format",
                "json",
            ],
            capture_output=True,
            encoding="utf-8",
            **privilege,
        )
        unreadable_directory.chmod(0o755)
        if incomplete_result.returncode:
            details = incomplete_result.stderr.strip().replace(str(scratch), "<临时目录>")
            raise SystemExit(
                f"不完整扫描比较失败（退出码 {incomplete_result.returncode}）\n{details}"
            )
        incomplete_report = json.loads(incomplete_result.stdout)
        assert incomplete_report["incomplete_directories"] == [str(unreadable_directory)], (
            f"不可读目录应标记为扫描不完整：{incomplete_report['incomplete_directories']}"
        )
        assert incomplete_report["file_changes"] == [], (
            f"不完整扫描不应将不可读位置误判为消失：{incomplete_report['file_changes']}"
        )
        assert (
            incomplete_report["old_total_bytes"],
            incomplete_report["current_total_bytes"],
            incomplete_report["total_delta"],
        ) == (len(b"visible"), len(b"visible"), 0), (
            "不可读目录不应贡献虚假消失净减，且可读文件应保留计量："
            f"{incomplete_report['old_total_bytes']}, "
            f"{incomplete_report['current_total_bytes']}, "
            f"{incomplete_report['total_delta']}"
        )

        print(f"扫描根目录总占用 {before} 字节 → {after} 字节，净变化 {delta:+} 字节")
        for title, changes in (("目录变化", directories), ("文件变化", files)):
            print(title)
            for path, kind, previous_size, current_size, change in changes:
                sizes = " → ".join(
                    "无" if size is None else f"{size} 字节"
                    for size in (previous_size, current_size)
                )
                print(f"  {kind}  {path}  {sizes}（{change:+} 字节）")
        print(
            "文件变化净增与根目录净增均为 "
            f"{file_delta_sum:+} 字节；目录父子汇总展示行相加为 "
            f"{directory_rollup_delta_sum:+} 字节（不作为总量）"
        )
        print("具名历史快照：smoke-old、smoke-new；列表与两快照比较均通过。")
        print("实时比较与两份快照的比较结果一致。")
        print("不可读目录被标记为不完整；其中旧文件未被误报消失。")


if __name__ == "__main__":
    main()
