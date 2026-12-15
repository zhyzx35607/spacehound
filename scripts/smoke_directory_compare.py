#!/usr/bin/env python3
"""Run an end-to-end directory comparison against real temporary trees."""

import argparse
import json
import os
import shlex
import stat
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path
from typing import Any


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
STAT_FIELDS = (
    "st_mode",
    "st_dev",
    "st_ino",
    "st_nlink",
    "st_uid",
    "st_gid",
    "st_size",
    "st_mtime_ns",
    "st_ctime_ns",
)
CHANGE_STATUSES = {"added", "removed", "content_changed", "metadata_only"}


def target_directory() -> Path:
    configured = os.environ.get("CARGO_TARGET_DIR")
    if configured is None:
        return REPOSITORY_ROOT / "target"
    path = Path(configured).expanduser()
    return path if path.is_absolute() else REPOSITORY_ROOT / path


def build_binary() -> Path:
    command = ["cargo", "build", "--locked", "--quiet", "--bin", "spacehound"]
    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode:
        raise RuntimeError(
            f"Build failed (exit code {result.returncode}): {result.stderr.strip()}"
        )
    binary = target_directory() / "debug" / "spacehound"
    if not binary.is_file():
        raise RuntimeError(f"Built Spacehound binary not found: {binary}")
    return binary


def resolve_binary(configured: Path) -> Path:
    path = configured.expanduser()
    if path.is_absolute():
        return path.resolve()

    candidates = [Path.cwd() / path, REPOSITORY_ROOT / path]
    if path.parts and path.parts[0] == "target":
        candidates.append(target_directory().joinpath(*path.parts[1:]))

    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    return candidates[0].resolve()


def run_cli(command: list[str]) -> str:
    result = subprocess.run(
        command,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if result.returncode:
        raise RuntimeError(
            f"Command failed (exit code {result.returncode}): {shlex.join(command)}\n"
            f"{result.stderr.strip()}"
        )
    return result.stdout


def snapshot_tree(root: Path) -> dict[str, tuple[tuple[int, ...], object]]:
    paths = [root, *sorted(root.rglob("*"))]
    snapshot = {}
    for path in paths:
        relative_path = "." if path == root else path.relative_to(root).as_posix()
        info = path.lstat()
        metadata = tuple(getattr(info, field) for field in STAT_FIELDS)
        if stat.S_ISREG(info.st_mode):
            contents: object = path.read_bytes()
        elif stat.S_ISLNK(info.st_mode):
            contents = os.readlink(path)
        else:
            contents = None
        snapshot[relative_path] = (metadata, contents)
    return snapshot


def normalize_path(value: Any, roots: tuple[Path, Path]) -> str:
    path = Path(str(value))
    if path.is_absolute():
        for root in roots:
            try:
                return path.relative_to(root).as_posix()
            except ValueError:
                continue
    return path.as_posix()


def change_records(document: Any) -> list[tuple[str, str]]:
    if isinstance(document, list):
        records = document
    elif isinstance(document, dict):
        grouped = next(
            (
                document[key]
                for key in ("changes", "results", "items", "entries")
                if key in document
            ),
            None,
        )
        if isinstance(grouped, dict) and any(
            key in grouped for key in CHANGE_STATUSES
        ):
            records = [
                {"status": status, "path": path}
                for status, paths in grouped.items()
                if status in CHANGE_STATUSES
                for path in (paths if isinstance(paths, list) else [paths])
            ]
        elif isinstance(grouped, list):
            records = grouped
        elif any(key in document for key in CHANGE_STATUSES):
            records = [
                {"status": status, "path": path}
                for status, paths in document.items()
                if status in CHANGE_STATUSES
                for path in (paths if isinstance(paths, list) else [paths])
            ]
        else:
            raise AssertionError("JSON export has no change list")
    else:
        raise AssertionError("JSON export must be an object or array")

    normalized = []
    for record in records:
        if not isinstance(record, dict):
            raise AssertionError(f"Invalid change record: {record!r}")
        status = next(
            (
                record[key]
                for key in ("status", "change_type", "type", "kind", "change")
                if key in record
            ),
            None,
        )
        if isinstance(status, dict):
            status = next(
                (status[key] for key in ("status", "type", "kind", "name") if key in status),
                None,
            )
        path = next(
            (record[key] for key in ("path", "relative_path", "file") if key in record),
            None,
        )
        if not isinstance(status, str) or path is None:
            raise AssertionError(f"Change record lacks a status or path: {record!r}")
        normalized.append((status.lower().replace("-", "_"), str(path)))
    return normalized


def set_mtime(path: Path, timestamp_ns: int) -> None:
    os.utime(path, ns=(timestamp_ns, timestamp_ns))


def populate_trees(left: Path, right: Path) -> None:
    common_timestamp_ns = 1_700_000_000_000_000_000
    files = {
        left: {
            "shared.txt": b"unchanged contents",
            "content.txt": b"old payload",
            "metadata.txt": b"same payload",
            "removed.txt": b"removed from right",
        },
        right: {
            "shared.txt": b"unchanged contents",
            "content.txt": b"new content payload",
            "metadata.txt": b"same payload",
            "added.txt": b"added on right",
        },
    }
    for root, entries in files.items():
        for relative_path, contents in entries.items():
            path = root / relative_path
            path.write_bytes(contents)
            set_mtime(path, common_timestamp_ns)

    set_mtime(right / "metadata.txt", common_timestamp_ns + 5_000_000_000)


def verify_report(
    document: Any,
    left: Path,
    right: Path,
) -> dict[str, str]:
    records = change_records(document)
    expected = {
        "added": "added.txt",
        "removed": "removed.txt",
        "content_changed": "content.txt",
        "metadata_only": "metadata.txt",
    }
    actual = {}
    for status, raw_path in records:
        if status not in CHANGE_STATUSES:
            raise AssertionError(f"Unexpected change status: {status!r}")
        if status in actual:
            raise AssertionError(f"Duplicate change status: {status!r}")
        actual[status] = normalize_path(raw_path, (left, right))
    if actual != expected:
        raise AssertionError(f"Change report mismatch: expected {expected!r}, got {actual!r}")
    return actual


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Run a real-file end-to-end directory comparison smoke test"
    )
    parser.add_argument(
        "--binary",
        type=Path,
        help="Spacehound executable to use; builds the debug binary if omitted",
    )
    configured = parser.parse_args().binary
    binary = resolve_binary(configured) if configured else build_binary()
    if not binary.is_file():
        parser.error(f"Spacehound executable not found: {binary}")

    with (
        tempfile.TemporaryDirectory(prefix="spacehound-directory-left-") as left_directory,
        tempfile.TemporaryDirectory(prefix="spacehound-directory-right-") as right_directory,
    ):
        left = Path(left_directory).resolve()
        right = Path(right_directory).resolve()
        report_path = (
            Path(tempfile.gettempdir()).resolve()
            / f"spacehound-directory-report-{os.getpid()}-{uuid.uuid4().hex}.json"
        )
        if report_path.is_relative_to(left) or report_path.is_relative_to(right):
            raise AssertionError("JSON report must be outside both scanned roots")

        try:
            populate_trees(left, right)
            before = {left: snapshot_tree(left), right: snapshot_tree(right)}
            command = [
                str(binary),
                "compare-dirs",
                str(left),
                str(right),
                "--format",
                "json",
                "--output",
                str(report_path),
            ]
            stdout = run_cli(command)
            if not report_path.is_file():
                raise AssertionError(f"CLI did not create JSON export: {report_path}")
            with report_path.open(encoding="utf-8") as report_file:
                document = json.load(report_file)
            actual = verify_report(document, left, right)
            after = {left: snapshot_tree(left), right: snapshot_tree(right)}
            if before != after:
                raise AssertionError("Directory comparison modified a source tree")

            print(f"COMMAND: {shlex.join(command)}")
            print(f"RESULT: {stdout.strip() or '(no stdout)'}")
            print(
                "PASS: JSON export reports "
                + ", ".join(f"{status}={actual[status]}" for status in sorted(actual))
            )
            print("PASS: both source trees retain identical contents and stat metadata")
        finally:
            report_path.unlink(missing_ok=True)


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError, json.JSONDecodeError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
