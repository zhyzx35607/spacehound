#!/usr/bin/env python3
"""Run the duplicate-files CLI against a temporary, real-file fixture."""

import argparse
import csv
import hashlib
import io
import os
import subprocess
import sys
import tempfile
from pathlib import Path


MIB = 1024 * 1024
FILE_SIZE = 2 * MIB
CSV_HEADER = [
    "重复组",
    "单个文件大小_字节",
    "文件数",
    "文件占用合计_字节",
    "可释放空间_字节",
    "硬链接关系",
    "文件路径",
]


def cargo_target_dir(repository_root: Path) -> Path:
    configured_target = os.environ.get("CARGO_TARGET_DIR")
    if configured_target is None:
        return repository_root / "target"
    target = Path(configured_target).expanduser()
    return target if target.is_absolute() else repository_root / target


def build_binary(repository_root: Path) -> Path:
    command = ["cargo", "build", "--release", "--locked", "--bin", "spacehound"]
    result = subprocess.run(
        command,
        cwd=repository_root,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if result.returncode:
        raise RuntimeError(
            f"构建失败（退出码 {result.returncode}）：{command!r}\n"
            f"标准输出：{result.stdout.strip()}\n"
            f"标准错误：{result.stderr.strip()}"
        )
    return cargo_target_dir(repository_root) / "release" / "spacehound"


def run_cli(binary: Path, *arguments: object, fixture_root: Path) -> str:
    command = [str(binary), *(str(argument) for argument in arguments)]
    result = subprocess.run(
        command,
        capture_output=True,
        encoding="utf-8",
        errors="strict",
        check=False,
    )
    if result.returncode:
        raise RuntimeError(
            f"命令失败（退出码 {result.returncode}）：{command!r}\n"
            f"标准输出：{result.stdout.strip()}\n"
            f"标准错误：{result.stderr.strip()}".replace(str(fixture_root), "<临时目录>")
        )
    return result.stdout


def fixture_state(root: Path) -> dict[Path, tuple[bytes, int, int, int, int, int, int]]:
    state = {}
    for path in sorted(root.rglob("*")):
        if path.is_file():
            metadata = path.stat()
            state[path] = (
                path.read_bytes(),
                metadata.st_size,
                metadata.st_mtime_ns,
                metadata.st_mode,
                metadata.st_dev,
                metadata.st_ino,
                metadata.st_nlink,
            )
    return state


def assert_fixture_unchanged(
    root: Path,
    before: dict[Path, tuple[bytes, int, int, int, int, int, int]],
) -> dict[Path, tuple[bytes, int, int, int, int, int, int]]:
    after = fixture_state(root)
    if after.keys() != before.keys():
        missing = sorted(str(path) for path in before.keys() - after.keys())
        added = sorted(str(path) for path in after.keys() - before.keys())
        raise AssertionError(f"扫描改变了夹具文件集合，缺失：{missing!r}，新增：{added!r}")
    for path, original_state in before.items():
        if after[path] != original_state:
            raise AssertionError(f"扫描改变了文件内容或元数据：{path}")
    return after


def verify_cli_output(output: str, root: Path, same_files: tuple[Path, Path], unique: Path) -> None:
    expected_summary = (
        f"重复文件扫描：{root} · 1 组 · 重复文件占用 4.0 MiB · 可释放空间 2.0 MiB"
    )
    if expected_summary not in output:
        raise AssertionError(f"CLI 摘要不匹配，缺少 {expected_summary!r}\n{output}")
    expected_group = "第 1 组：2 个文件 · 单个 2.0 MiB · 文件占用合计 4.0 MiB · 可释放 2.0 MiB"
    if expected_group not in output:
        raise AssertionError(f"CLI 重复组摘要不匹配，缺少 {expected_group!r}\n{output}")
    for path in same_files:
        if str(path) not in output:
            raise AssertionError(f"CLI 输出缺少重复文件路径：{path}\n{output}")
    if str(unique) in output:
        raise AssertionError(f"内容不同的文件被错误列为重复项：{unique}\n{output}")


def verify_csv(csv_path: Path, same_files: tuple[Path, Path], unique: Path) -> None:
    if not csv_path.is_file():
        raise AssertionError(f"CLI 未生成 CSV：{csv_path}")
    with csv_path.open(encoding="utf-8-sig", newline="") as csv_file:
        text = csv_file.read()
    rows = list(csv.reader(io.StringIO(text, newline=""), strict=True))
    if not rows or rows[0] != CSV_HEADER:
        raise AssertionError(f"CSV 表头不匹配：{rows[:1]!r}")
    records = rows[1:]
    if len(records) != 2:
        raise AssertionError(f"CSV 应包含 2 条重复文件记录，实际为 {len(records)} 条：{records!r}")

    paths = {record[6] for record in records}
    expected_paths = {str(path) for path in same_files}
    if paths != expected_paths:
        raise AssertionError(f"CSV 路径不匹配：得到 {paths!r}，预期 {expected_paths!r}")
    for record in records:
        if len(record) != len(CSV_HEADER):
            raise AssertionError(f"CSV 列数不匹配：{record!r}")
        if record[:5] != ["1", str(FILE_SIZE), "2", str(2 * FILE_SIZE), str(FILE_SIZE)]:
            raise AssertionError(f"CSV 大小或重复组字段不匹配：{record!r}")
        if record[5] != "独立文件（本组内未发现其他硬链接路径）":
            raise AssertionError(f"CSV 硬链接关系不匹配：{record!r}")
    if str(unique) in text:
        raise AssertionError(f"内容不同的文件出现在 CSV：{unique}")


def main() -> None:
    parser = argparse.ArgumentParser(description="使用真实临时文件验证 Spacehound 重复文件 CLI")
    parser.add_argument(
        "--binary",
        type=Path,
        help="使用指定的 Spacehound 可执行文件，省略时先运行 cargo build",
    )
    args = parser.parse_args()
    repository_root = Path(__file__).resolve().parents[1]

    with tempfile.TemporaryDirectory(prefix="spacehound-duplicate-files-") as directory:
        scratch = Path(directory).resolve()
        root = scratch / "扫描目录"
        root.mkdir()
        same_a = root / "副本一.bin"
        same_b = root / "副本二.bin"
        unique = root / "内容不同.bin"
        duplicate_content = b"duplicate-content\n"
        unique_content = b"unique-content-\n"
        same_a.write_bytes(
            duplicate_content * (FILE_SIZE // len(duplicate_content))
            + duplicate_content[: FILE_SIZE % len(duplicate_content)]
        )
        same_b.write_bytes(same_a.read_bytes())
        unique.write_bytes(
            unique_content * (FILE_SIZE // len(unique_content))
            + unique_content[: FILE_SIZE % len(unique_content)]
        )
        before = fixture_state(root)

        csv_path = scratch / "重复文件清单.csv"
        binary = (
            args.binary.expanduser().resolve()
            if args.binary is not None
            else build_binary(repository_root)
        )
        if not binary.is_file():
            raise FileNotFoundError(f"未找到 Spacehound 可执行文件：{binary}")
        output = run_cli(binary, "duplicates", root, "--output", csv_path, fixture_root=scratch)
        verify_cli_output(output, root, (same_a, same_b), unique)
        if f"重复文件清单已导出：{csv_path}" not in output:
            raise AssertionError(f"CLI 输出缺少 CSV 输出路径：{output}")
        verify_csv(csv_path, (same_a, same_b), unique)
        after = assert_fixture_unchanged(root, before)

        print(output, end="")
        print(f"[通过] CSV 报告已核对：2 条重复文件记录，路径与大小字段正确：{csv_path}")
        for path in sorted(before):
            before_digest = hashlib.sha256(before[path][0]).hexdigest()
            after_digest = hashlib.sha256(after[path][0]).hexdigest()
            before_mtime = before[path][2]
            after_mtime = after[path][2]
            print(
                f"[通过] 源文件内容与修改时间未变：{path.name} | "
                f"SHA-256 {before_digest} -> {after_digest} | "
                f"mtime_ns {before_mtime} -> {after_mtime}"
            )

    print("[通过] 相同内容文件被归为 1 组，2.0 MiB 可释放空间已报告")
    print("[通过] 同大小但内容不同的文件未被列入重复组")
    print("[通过] 扫描未新增、删除或修改任何夹具文件")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
