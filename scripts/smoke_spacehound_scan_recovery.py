#!/usr/bin/env python3
"""实跑 Spacehound 扫描并记录可复核的恢复证据。"""

import argparse
import hashlib
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


class Evidence:
    """保存每条命令及每项断言的可读证据。"""

    def __init__(self, directory: Path):
        self.directory = directory
        self.directory.mkdir(parents=True, exist_ok=True)
        self.commands: list[dict[str, object]] = []
        self.checks: list[dict[str, object]] = []

    def run(
        self,
        label: str,
        command: list[object],
        *,
        cwd: Path = REPOSITORY_ROOT,
        env: dict[str, str] | None = None,
    ) -> subprocess.CompletedProcess[str]:
        argv = [str(argument) for argument in command]
        command_cwd = cwd.resolve()
        index = len(self.commands) + 1
        safe_label = re.sub(r"[^A-Za-z0-9_.-]+", "_", label).strip("_") or "command"
        prefix = f"{index:03d}-{safe_label}"
        command_line = shlex.join(argv)
        print(f"\n命令 {index}: {command_line}")
        print(f"cwd: {command_cwd}")

        try:
            result = subprocess.run(
                argv,
                cwd=command_cwd,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
                check=False,
            )
            stdout = result.stdout
            stderr = result.stderr
            exit_code = result.returncode
        except OSError as error:
            stdout = ""
            stderr = f"{type(error).__name__}: {error}"
            exit_code = -1
            result = subprocess.CompletedProcess(argv, exit_code, stdout, stderr)

        record = {
            "label": label,
            "argv": argv,
            "command": command_line,
            "cwd": str(command_cwd),
            "stdout": stdout,
            "stderr": stderr,
            "exit_code": exit_code,
        }
        self.commands.append(record)
        (self.directory / f"{prefix}.command.txt").write_text(
            command_line + "\n", encoding="utf-8"
        )
        (self.directory / f"{prefix}.cwd.txt").write_text(
            str(command_cwd) + "\n", encoding="utf-8"
        )
        (self.directory / f"{prefix}.stdout.txt").write_text(stdout, encoding="utf-8")
        (self.directory / f"{prefix}.stderr.txt").write_text(stderr, encoding="utf-8")
        (self.directory / f"{prefix}.exit_code.txt").write_text(
            f"{exit_code}\n", encoding="utf-8"
        )

        print(f"exit code: {exit_code}")
        if stdout:
            print("stdout:")
            print(stdout, end="" if stdout.endswith("\n") else "\n")
        if stderr:
            print("stderr:")
            print(stderr, end="" if stderr.endswith("\n") else "\n")
        if exit_code != 0:
            raise RuntimeError(
                f"命令失败（退出码 {exit_code}）：{command_line}\n{stderr.strip()}"
            )
        return result

    def check(self, name: str, passed: bool, detail: str) -> None:
        status = "PASS" if passed else "FAIL"
        self.checks.append({"name": name, "status": status, "detail": detail})
        print(f"{status}: {name} — {detail}")
        if not passed:
            raise AssertionError(f"{name}: {detail}")

    def finalize(self, status: str, error: str | None = None) -> Path:
        summary = {
            "status": status,
            "commands": self.commands,
            "checks": self.checks,
        }
        if error is not None:
            summary["error"] = error
        summary_path = self.directory / "summary.json"
        summary_path.write_text(
            json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print(f"证据汇总：{summary_path}")
        return summary_path


def cargo_target_dir() -> Path:
    configured = os.environ.get("CARGO_TARGET_DIR")
    if configured:
        target = Path(configured).expanduser()
        return target if target.is_absolute() else REPOSITORY_ROOT / target
    return REPOSITORY_ROOT / "target"


def install_binary(evidence: Evidence, install_root: Path) -> Path:
    evidence.run(
        "cargo-install",
        [
            "cargo",
            "install",
            "--path",
            ".",
            "--locked",
            "--root",
            install_root,
        ],
    )
    executable = "spacehound.exe" if os.name == "nt" else "spacehound"
    binary = install_root / "bin" / executable
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"安装后未找到可执行的 Spacehound：{binary}")
    return binary.resolve()


def resolve_binary(configured: Path) -> Path:
    path = configured.expanduser()
    if path.is_absolute():
        return path.resolve()

    candidates = [Path.cwd() / path, REPOSITORY_ROOT / path]
    if path.parts and path.parts[0] == "target":
        candidates.append(cargo_target_dir().joinpath(*path.parts[1:]))
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    return candidates[0].resolve()


def source_manifest(
    root: Path,
) -> dict[str, tuple[str, bytes | None, int, int, str | None]]:
    manifest: dict[str, tuple[str, bytes | None, int, int, str | None]] = {}
    paths = [root, *sorted(root.rglob("*"), key=lambda path: path.as_posix())]
    for path in paths:
        metadata = path.stat()
        relative = "." if path == root else path.relative_to(root).as_posix()
        if path.is_dir():
            manifest[relative] = (
                "directory",
                None,
                metadata.st_size,
                metadata.st_mtime_ns,
                None,
            )
        elif path.is_file():
            contents = path.read_bytes()
            manifest[relative] = (
                "file",
                contents,
                metadata.st_size,
                metadata.st_mtime_ns,
                hashlib.sha256(contents).hexdigest(),
            )
        else:
            manifest[relative] = (
                "other",
                None,
                metadata.st_size,
                metadata.st_mtime_ns,
                None,
            )
    return manifest


def paths_text(paths: set[str]) -> str:
    return ", ".join(sorted(paths)) or "（无）"


def check_source_unchanged(
    evidence: Evidence,
    before: dict[str, tuple[str, bytes | None, int, int, str | None]],
    after: dict[str, tuple[str, bytes | None, int, int, str | None]],
    scan_name: str,
) -> None:
    before_paths = set(before)
    after_paths = set(after)
    evidence.check(
        f"{scan_name} 后目录项集合未变化",
        before_paths == after_paths,
        f"扫描前后目录项均为 {len(before_paths)} 项"
        if before_paths == after_paths
        else f"缺少：{paths_text(before_paths - after_paths)}；新增：{paths_text(after_paths - before_paths)}",
    )

    common_paths = before_paths & after_paths
    changed_kinds = sorted(
        path for path in common_paths if before[path][0] != after[path][0]
    )
    evidence.check(
        f"{scan_name} 后目录项类型未变化",
        not changed_kinds,
        "所有目录项类型保持不变"
        if not changed_kinds
        else f"类型变化：{paths_text(set(changed_kinds))}",
    )

    changed_contents = sorted(
        path
        for path in common_paths
        if before[path][0] == "file" and before[path][1] != after[path][1]
    )
    evidence.check(
        f"{scan_name} 后文件内容未变化",
        not changed_contents,
        "所有文件内容保持不变"
        if not changed_contents
        else f"内容变化：{paths_text(set(changed_contents))}",
    )

    file_paths = sorted(
        path for path in common_paths if before[path][0] == "file" and after[path][0] == "file"
    )
    hash_details = "; ".join(
        f"{path}: {before[path][4]} -> {after[path][4]}"
        for path in file_paths
    )
    changed_hashes = [path for path in file_paths if before[path][4] != after[path][4]]
    evidence.check(
        f"{scan_name} 后源文件 SHA-256 未变化",
        not changed_hashes,
        hash_details or "无普通文件",
    )

    changed_sizes = sorted(
        path for path in common_paths if before[path][2] != after[path][2]
    )
    evidence.check(
        f"{scan_name} 后文件和目录大小未变化",
        not changed_sizes,
        "所有文件和目录大小保持不变"
        if not changed_sizes
        else f"大小变化：{paths_text(set(changed_sizes))}",
    )

    changed_mtimes = sorted(
        path for path in common_paths if before[path][3] != after[path][3]
    )
    evidence.check(
        f"{scan_name} 后文件和目录 mtime 未变化",
        not changed_mtimes,
        "所有文件和目录 mtime 保持不变"
        if not changed_mtimes
        else f"mtime 变化：{paths_text(set(changed_mtimes))}",
    )


def validate_snapshot(
    evidence: Evidence,
    snapshot_path: Path,
    root: Path,
    expected_directories: set[str],
    expected_files: dict[str, tuple[str, int]],
) -> None:
    evidence.check(
        "普通 JSON 快照已生成且位于扫描根目录之外",
        snapshot_path.is_file() and root not in snapshot_path.resolve().parents,
        f"snapshot={snapshot_path}, root={root}",
    )
    snapshot = json.loads(snapshot_path.read_text(encoding="utf-8"))
    required_fields = {"root", "directories", "incomplete_directories", "files"}
    evidence.check(
        "普通 JSON 快照字段完整",
        required_fields <= set(snapshot),
        f"字段={sorted(snapshot)}",
    )
    evidence.check(
        "普通 JSON 快照根路径正确",
        snapshot["root"] == str(root),
        f"root={snapshot.get('root')!r}",
    )
    directories = set(snapshot["directories"])
    evidence.check(
        "普通 JSON 快照目录集合正确",
        directories == expected_directories and len(snapshot["directories"]) == len(expected_directories),
        f"目录数={len(snapshot['directories'])}",
    )
    evidence.check(
        "普通 JSON 快照不存在未完成目录",
        snapshot["incomplete_directories"] == [],
        f"incomplete_directories={snapshot['incomplete_directories']!r}",
    )
    actual_files = {
        entry["path"]: entry["size"] for entry in snapshot["files"]
    }
    evidence.check(
        "普通 JSON 快照文件路径和大小正确",
        actual_files == {path: size for path, (_, size) in expected_files.items()}
        and len(snapshot["files"]) == len(expected_files),
        f"文件数={len(snapshot['files'])}",
    )


def validate_report(
    evidence: Evidence,
    report: dict,
    root: Path,
    expected_directories: set[str],
    expected_files: dict[str, tuple[str, int]],
    expected_directory_sizes: dict[str, int],
) -> None:
    evidence.check(
        "完整 JSON 报告根路径和总量正确",
        (
            report.get("root") == str(root)
            and report.get("total_bytes") == 295
            and report.get("total_files") == 3
            and report.get("total_directories") == 4
        ),
        "总量=295 B，文件=3，目录=4",
    )
    evidence.check(
        "完整 JSON 报告目录集合正确",
        set(report.get("directories", [])) == expected_directories
        and len(report.get("directories", [])) == len(expected_directories),
        f"目录数={len(report.get('directories', []))}",
    )
    evidence.check(
        "完整 JSON 报告不存在未完成目录",
        report.get("incomplete_directories") == [],
        f"incomplete_directories={report.get('incomplete_directories')!r}",
    )
    actual_files = {
        entry["path"]: (entry["directory"], entry["size_bytes"])
        for entry in report.get("files", [])
    }
    evidence.check(
        "完整 JSON 报告文件路径、父目录和大小正确",
        actual_files == expected_files and len(report.get("files", [])) == len(expected_files),
        f"文件数={len(report.get('files', []))}",
    )
    actual_directory_sizes = {
        entry["path"]: entry["size_bytes"] for entry in report.get("dir_sizes", [])
    }
    evidence.check(
        "完整 JSON 报告目录递归占用正确",
        actual_directory_sizes == expected_directory_sizes
        and len(report.get("dir_sizes", [])) == len(expected_directory_sizes),
        f"目录占用={actual_directory_sizes}",
    )


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary",
        type=Path,
        help="使用指定的 Spacehound 可执行文件；省略时通过 cargo install 隔离安装",
    )
    return parser.parse_args()


def main() -> int:
    arguments = parse_args()
    temporary_parent = os.environ.get("TMPDIR") or None
    with tempfile.TemporaryDirectory(
        prefix="spacehound-scan-recovery-", dir=temporary_parent
    ) as temporary_directory:
        scratch = Path(temporary_directory).resolve()
        evidence = Evidence(scratch / "evidence")
        try:
            binary = (
                resolve_binary(arguments.binary)
                if arguments.binary is not None
                else install_binary(evidence, scratch / "install")
            )
            evidence.check(
                "Spacehound 可执行文件可用",
                binary.is_file() and os.access(binary, os.X_OK),
                str(binary),
            )

            root = scratch / "扫描 样例"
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

            expected_directories = {str(root), str(nested), str(deep), str(empty)}
            expected_files = {
                str(path): (str(path.parent), len(content))
                for path, content in contents.items()
            }
            expected_directory_sizes = {
                str(root): 295,
                str(nested): 288,
                str(deep): 257,
                str(empty): 0,
            }
            before = source_manifest(root)
            snapshot_path = scratch / "扫描 快照.json"
            evidence.check(
                "测试样例已创建",
                len(before) == 7,
                "文件大小=根 文件.txt 7 B、中文 数据.bin 31 B、"
                "深层 文件.bin 257 B；总量=295 B、文件=3、目录=4",
            )

            snapshot_result = evidence.run(
                "scan-snapshot",
                [
                    binary,
                    "scan",
                    "--path",
                    root,
                    "--files",
                    "--output",
                    snapshot_path,
                ],
            )
            for expected in (
                f"Spacehound 扫描结果：{root}",
                "总占用 295 B · 3 个文件 · 4 个目录",
                f"快照已保存：{snapshot_path}",
            ):
                evidence.check(
                    "普通扫描命令行输出包含预期内容",
                    expected in snapshot_result.stdout,
                    expected,
                )
            validate_snapshot(
                evidence,
                snapshot_path,
                root,
                expected_directories,
                expected_files,
            )
            after_snapshot = source_manifest(root)
            check_source_unchanged(evidence, before, after_snapshot, "普通扫描")

            report_result = evidence.run(
                "scan-report",
                [binary, "scan", root, "--group-by", "directory"],
            )
            report = json.loads(report_result.stdout)
            validate_report(
                evidence,
                report,
                root,
                expected_directories,
                expected_files,
                expected_directory_sizes,
            )
            after_report = source_manifest(root)
            check_source_unchanged(evidence, before, after_report, "完整报告扫描")

            evidence.finalize("PASS")
            print(
                "通过：Spacehound 正确扫描中文、空格和空目录路径；"
                "总量 295 字节，3 个文件、4 个目录。"
            )
            return 0
        except (
            AssertionError,
            json.JSONDecodeError,
            KeyError,
            OSError,
            RuntimeError,
            TypeError,
            UnicodeError,
            ValueError,
        ) as error:
            evidence.finalize("FAIL", str(error))
            print(f"失败：{error}", file=sys.stderr)
            print(f"证据目录：{evidence.directory}", file=sys.stderr)
            return 1


if __name__ == "__main__":
    raise SystemExit(main())
