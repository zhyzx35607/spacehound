#!/usr/bin/env python3
"""Exercise the complete scan-report CLI and HTTP export paths."""

import argparse
import csv
import hashlib
import io
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
REPORT_FIELDS = {
    "root",
    "group_by",
    "excluded_directories",
    "total_bytes",
    "total_files",
    "total_directories",
    "files",
    "directories",
    "incomplete_directories",
    "dir_sizes",
    "allocated_dir_sizes",
    "type_stats",
    "largest_files",
    "duplicate_groups",
}
FILE_FIELDS = {
    "path",
    "directory",
    "extension",
    "size_bytes",
    "allocated_size_bytes",
    "modified_unix_seconds",
}
CSV_FIELDS = [
    "record_type",
    "root",
    "path",
    "directory",
    "extension",
    "file_count",
    "total_bytes",
    "total_files",
    "total_directories",
    "size_bytes",
    "allocated_size_bytes",
    "modified_unix_seconds",
    "group_by",
    "group_index",
    "duplicate_bytes",
    "reclaimable_bytes",
    "hardlink_relation",
]


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", help="path to an already-built spacehound binary")
    return parser.parse_args()


def build_binary(temporary_root):
    target_directory = Path(os.environ.get("CARGO_TARGET_DIR", REPOSITORY_ROOT / "target"))
    if not target_directory.is_absolute():
        target_directory = REPOSITORY_ROOT / target_directory
    build_log = temporary_root / "cargo-build.log"
    environment = os.environ.copy()
    environment["CARGO_TARGET_DIR"] = str(target_directory)
    result = subprocess.run(
        ["cargo", "build", "--quiet", "--locked", "--bin", "spacehound"],
        cwd=REPOSITORY_ROOT,
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    build_log.write_text(result.stdout, encoding="utf-8")
    if result.returncode != 0:
        raise RuntimeError(
            "cargo build failed. See build output below:\n" + result.stdout
        )
    return target_directory / "debug" / "spacehound"


def resolve_binary(binary_option, temporary_root):
    if binary_option:
        binary = Path(binary_option).expanduser()
        if not binary.is_absolute():
            binary = Path.cwd() / binary
        binary = binary.resolve()
    else:
        binary = build_binary(temporary_root).resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"spacehound binary is missing or not executable: {binary}")
    return binary


def run_cli(binary, arguments):
    result = subprocess.run(
        [str(binary), *map(str, arguments)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if result.returncode != 0:
        raise RuntimeError(
            "command failed: "
            + " ".join([str(binary), *map(str, arguments)])
            + f"\nstdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result.stdout


def create_fixtures(temporary_root):
    root = temporary_root / "中文扫描样例"
    nested = root / "中文资料"
    second_level = nested / "二级目录"
    second_level.mkdir(parents=True)

    duplicate_content = "相同内容跨扩展名重复\n".encode("utf-8")
    contents = {
        root / "根目录说明.txt": b"root-note",
        nested / "重复原件.txt": duplicate_content,
        second_level / "副本.bin": duplicate_content,
        second_level / "表格.csv": "列,值\n名称,42\n".encode("utf-8"),
        root / "无扩展名": b"unique-extensionless-payload",
    }
    for path, content in contents.items():
        path.write_bytes(content)

    return root.resolve(), contents


def source_manifest(contents):
    manifest = {}
    for path, expected_content in contents.items():
        metadata = path.stat()
        actual_content = path.read_bytes()
        if actual_content != expected_content:
            raise AssertionError(f"fixture content changed before scan: {path}")
        manifest[str(path.resolve())] = {
            "sha256": hashlib.sha256(actual_content).hexdigest(),
            "size": metadata.st_size,
            "mtime_ns": metadata.st_mtime_ns,
        }
    return manifest


def extension_for(path):
    suffix = path.suffix
    return suffix.lower() if suffix else "[无扩展名]"


def expected_file_order(contents, group_by):
    paths = [path.resolve() for path in contents]
    if group_by == "directory":
        return sorted(paths, key=lambda path: (str(path.parent), str(path)))
    if group_by == "extension":
        return sorted(paths, key=lambda path: (extension_for(path), str(path)))
    sizes = {path.resolve(): len(content) for path, content in contents.items()}
    return sorted(paths, key=lambda path: (-sizes[path], str(path)))


def expected_values(contents, root):
    files = {str(path.resolve()): content for path, content in contents.items()}
    directories = {
        root,
        root / "中文资料",
        root / "中文资料" / "二级目录",
    }
    sizes = {path: len(content) for path, content in contents.items()}
    type_stats = {}
    for path, content in contents.items():
        extension = extension_for(path)
        current = type_stats.setdefault(extension, {"files": 0, "bytes": 0})
        current["files"] += 1
        current["bytes"] += len(content)

    duplicate_paths = {
        str((root / "中文资料" / "重复原件.txt").resolve()),
        str((root / "中文资料" / "二级目录" / "副本.bin").resolve()),
    }
    duplicate_size = len(contents[next(path for path in contents if path.name == "重复原件.txt")])
    directory_sizes = {
        str(root): sum(sizes.values()),
        str(root / "中文资料"): (
            sizes[root / "中文资料" / "重复原件.txt"]
            + sizes[root / "中文资料" / "二级目录" / "副本.bin"]
            + sizes[root / "中文资料" / "二级目录" / "表格.csv"]
        ),
        str(root / "中文资料" / "二级目录"): (
            sizes[root / "中文资料" / "二级目录" / "副本.bin"]
            + sizes[root / "中文资料" / "二级目录" / "表格.csv"]
        ),
    }
    return {
        "files": files,
        "directories": {str(path) for path in directories},
        "directory_sizes": directory_sizes,
        "type_stats": type_stats,
        "duplicate_paths": duplicate_paths,
        "duplicate_size": duplicate_size,
        "total_bytes": sum(sizes.values()),
    }


def validate_file_entry(entry, path, content):
    if set(entry) != FILE_FIELDS:
        raise AssertionError(f"unexpected file entry fields for {path}: {set(entry)!r}")
    if entry["path"] != str(path):
        raise AssertionError(f"wrong file path in report: {entry!r}")
    if entry["directory"] != str(path.parent):
        raise AssertionError(f"wrong directory in report for {path}: {entry!r}")
    if entry["extension"] != extension_for(path):
        raise AssertionError(f"wrong extension in report for {path}: {entry!r}")
    if entry["size_bytes"] != len(content):
        raise AssertionError(f"wrong size in report for {path}: {entry!r}")
    if entry["allocated_size_bytes"] is not None and (
        not isinstance(entry["allocated_size_bytes"], int) or entry["allocated_size_bytes"] < 0
    ):
        raise AssertionError(f"invalid allocated size for {path}: {entry!r}")
    if not isinstance(entry["modified_unix_seconds"], int):
        raise AssertionError(f"invalid modification time in report for {path}: {entry!r}")


def validate_json_report(report, contents, root, group_by):
    expected = expected_values(contents, root)
    if set(report) != REPORT_FIELDS:
        raise AssertionError(f"unexpected JSON report fields: {set(report)!r}")
    if report["root"] != str(root) or report["group_by"] != group_by:
        raise AssertionError(f"wrong root or group_by in JSON report: {report!r}")
    if report["total_bytes"] != expected["total_bytes"]:
        raise AssertionError(f"wrong total_bytes in JSON report: {report['total_bytes']!r}")
    if report["total_files"] != len(expected["files"]):
        raise AssertionError(f"wrong total_files in JSON report: {report['total_files']!r}")
    if report["total_directories"] != len(expected["directories"]):
        raise AssertionError(
            f"wrong total_directories in JSON report: {report['total_directories']!r}"
        )
    if report["incomplete_directories"]:
        raise AssertionError("JSON report unexpectedly marks directories incomplete")
    if report["excluded_directories"]:
        raise AssertionError("JSON report unexpectedly excludes directories")
    if set(report["directories"]) != expected["directories"]:
        raise AssertionError(f"wrong directory list in JSON report: {report['directories']!r}")

    file_entries = report["files"]
    expected_order = expected_file_order(contents, group_by)
    if [entry.get("path") for entry in file_entries] != [str(path) for path in expected_order]:
        raise AssertionError(f"wrong file order or paths in JSON report: {file_entries!r}")
    for entry in file_entries:
        path = Path(entry["path"])
        validate_file_entry(entry, path, expected["files"][str(path)])

    directory_sizes = {entry["path"]: entry["size_bytes"] for entry in report["dir_sizes"]}
    if directory_sizes != expected["directory_sizes"] or len(report["dir_sizes"]) != len(
        expected["directory_sizes"]
    ):
        raise AssertionError(f"wrong directory size records: {report['dir_sizes']!r}")
    allocated_directory_sizes = {
        entry["path"]: entry["allocated_size_bytes"] for entry in report["allocated_dir_sizes"]
    }
    if set(allocated_directory_sizes) != expected["directories"]:
        raise AssertionError(
            f"wrong allocated directory paths: {report['allocated_dir_sizes']!r}"
        )
    for allocated_size in allocated_directory_sizes.values():
        if allocated_size is not None and (
            not isinstance(allocated_size, int) or allocated_size < 0
        ):
            raise AssertionError(f"invalid allocated directory size: {allocated_size!r}")
    if report["type_stats"] != expected["type_stats"]:
        raise AssertionError(f"wrong type statistics: {report['type_stats']!r}")

    largest_files = report["largest_files"]
    if [entry.get("path") for entry in largest_files] != [
        str(path)
        for path in sorted(
            (Path(path) for path in expected["files"]),
            key=lambda path: (-len(expected["files"][str(path)]), str(path)),
        )
    ]:
        raise AssertionError(f"wrong largest-files order: {largest_files!r}")
    for entry in largest_files:
        path = Path(entry["path"])
        validate_file_entry(entry, path, expected["files"][str(path)])

    duplicate_groups = report["duplicate_groups"]
    if len(duplicate_groups) != 1:
        raise AssertionError(f"expected one duplicate group, got {duplicate_groups!r}")
    duplicate_group = duplicate_groups[0]
    if set(duplicate_group) != {
        "group_index",
        "size_bytes",
        "file_count",
        "duplicate_bytes",
        "reclaimable_bytes",
        "paths",
        "file_identities",
    }:
        raise AssertionError(f"unexpected duplicate-group fields: {duplicate_group!r}")
    if duplicate_group["group_index"] != 1 or duplicate_group["file_count"] != 2:
        raise AssertionError(f"wrong duplicate-group index or count: {duplicate_group!r}")
    if duplicate_group["size_bytes"] != expected["duplicate_size"]:
        raise AssertionError(f"wrong duplicate size: {duplicate_group!r}")
    if duplicate_group["duplicate_bytes"] != 2 * expected["duplicate_size"]:
        raise AssertionError(f"wrong duplicate occupied bytes: {duplicate_group!r}")
    if duplicate_group["reclaimable_bytes"] != expected["duplicate_size"]:
        raise AssertionError(f"wrong reclaimable bytes: {duplicate_group!r}")
    duplicate_paths = duplicate_group["paths"]
    if set(duplicate_paths) != expected["duplicate_paths"] or len(duplicate_paths) != 2:
        raise AssertionError(f"wrong duplicate file paths: {duplicate_paths!r}")
    identities = duplicate_group["file_identities"]
    identity_paths = [path for identity in identities for path in identity["paths"]]
    if set(identity_paths) != expected["duplicate_paths"] or len(identity_paths) != 2:
        raise AssertionError(f"wrong duplicate file identities: {identities!r}")
    for identity in identities:
        if set(identity) != {"paths", "system_links"}:
            raise AssertionError(f"unexpected duplicate identity fields: {identity!r}")
        if identity["system_links"] is not None and (
            not isinstance(identity["system_links"], int) or identity["system_links"] < 1
        ):
            raise AssertionError(f"invalid system link count: {identity!r}")


def validate_csv_report(csv_text, contents, root, group_by):
    expected = expected_values(contents, root)
    reader = csv.DictReader(io.StringIO(csv_text))
    if reader.fieldnames != CSV_FIELDS:
        raise AssertionError(f"unexpected CSV columns: {reader.fieldnames!r}")
    rows = list(reader)
    if any(None in row for row in rows):
        raise AssertionError("CSV report has a row with more columns than its header")
    if any(not row["record_type"] for row in rows):
        raise AssertionError("CSV report has a row without a record_type")
    by_type = {}
    for row in rows:
        by_type.setdefault(row["record_type"], []).append(row)
        if row["root"] != str(root) or row["group_by"] != group_by:
            raise AssertionError(f"wrong root/group_by in CSV row: {row!r}")
    if set(by_type) != {
        "report",
        "directory",
        "type",
        "largest_file",
        "file",
        "duplicate_group",
        "duplicate_file",
    }:
        raise AssertionError(f"wrong CSV record types: {set(by_type)!r}")

    if len(by_type["report"]) != 1:
        raise AssertionError("CSV report must have one summary row")
    summary = by_type["report"][0]
    if (
        int(summary["total_bytes"]),
        int(summary["total_files"]),
        int(summary["total_directories"]),
    ) != (expected["total_bytes"], len(expected["files"]), len(expected["directories"])):
        raise AssertionError(f"wrong CSV summary values: {summary!r}")

    directory_rows = {row["path"]: row for row in by_type["directory"]}
    if set(directory_rows) != expected["directories"]:
        raise AssertionError(f"wrong CSV directory rows: {directory_rows!r}")
    if {path: int(row["size_bytes"]) for path, row in directory_rows.items()} != expected[
        "directory_sizes"
    ]:
        raise AssertionError(f"wrong CSV directory sizes: {directory_rows!r}")

    actual_type_stats = {
        row["extension"]: {"files": int(row["file_count"]), "bytes": int(row["size_bytes"])}
        for row in by_type["type"]
    }
    if actual_type_stats != expected["type_stats"]:
        raise AssertionError(f"wrong CSV type rows: {by_type['type']!r}")

    expected_order = [str(path) for path in expected_file_order(contents, group_by)]
    file_rows = by_type["file"]
    if [row["path"] for row in file_rows] != expected_order:
        raise AssertionError(f"wrong CSV file order or paths: {file_rows!r}")
    for row in file_rows:
        path = Path(row["path"])
        content = expected["files"][str(path)]
        if row["directory"] != str(path.parent):
            raise AssertionError(f"wrong CSV directory for {path}: {row!r}")
        if row["extension"] != extension_for(path) or int(row["size_bytes"]) != len(content):
            raise AssertionError(f"wrong CSV file details: {row!r}")
        if not row["modified_unix_seconds"].lstrip("-").isdigit():
            raise AssertionError(f"invalid CSV modification time: {row!r}")

    largest_paths = {
        str(path)
        for path in sorted(
            (Path(path) for path in expected["files"]),
            key=lambda path: (-len(expected["files"][str(path)]), str(path)),
        )
    }
    if {row["path"] for row in by_type["largest_file"]} != largest_paths:
        raise AssertionError(f"wrong CSV largest-file rows: {by_type['largest_file']!r}")
    duplicate_group_rows = by_type["duplicate_group"]
    if len(duplicate_group_rows) != 1:
        raise AssertionError(f"expected one CSV duplicate group: {duplicate_group_rows!r}")
    duplicate_group_row = duplicate_group_rows[0]
    if (
        int(duplicate_group_row["size_bytes"]),
        int(duplicate_group_row["file_count"]),
        int(duplicate_group_row["duplicate_bytes"]),
        int(duplicate_group_row["reclaimable_bytes"]),
    ) != (
        expected["duplicate_size"],
        2,
        expected["duplicate_size"] * 2,
        expected["duplicate_size"],
    ):
        raise AssertionError(f"wrong CSV duplicate group summary: {duplicate_group_row!r}")
    duplicate_file_rows = by_type["duplicate_file"]
    if {row["path"] for row in duplicate_file_rows} != expected["duplicate_paths"]:
        raise AssertionError(f"wrong CSV duplicate file paths: {duplicate_file_rows!r}")
    if len(duplicate_file_rows) != 2:
        raise AssertionError(f"wrong CSV duplicate-file count: {duplicate_file_rows!r}")


def free_local_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def http_get(url):
    request = urllib.request.Request(url, headers={"Connection": "close"})
    with urllib.request.urlopen(request, timeout=5) as response:
        return response.status, response.headers, response.read()


def start_web(binary, root, temporary_root):
    port = free_local_port()
    address = f"127.0.0.1:{port}"
    log_path = temporary_root / "web.log"
    log_file = log_path.open("wb")
    process = subprocess.Popen(
        [str(binary), "web", str(root), "--bind", address],
        cwd=REPOSITORY_ROOT,
        stdout=subprocess.DEVNULL,
        stderr=log_file,
    )
    log_file.close()
    base_url = f"http://{address}"
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(
                f"web server exited with status {process.returncode}: "
                + log_path.read_text(encoding="utf-8", errors="replace")
            )
        try:
            status, headers, body = http_get(base_url + "/")
            return process, log_path, base_url, status, headers, body
        except (urllib.error.URLError, TimeoutError, ConnectionError):
            time.sleep(0.1)
    process.terminate()
    process.wait(timeout=5)
    raise RuntimeError(
        "web server did not accept HTTP requests: "
        + log_path.read_text(encoding="utf-8", errors="replace")
    )


def stop_web(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def validate_http_report_exports(base_url, contents, root):
    query = "?group_by=extension"
    status, headers, body = http_get(base_url + "/report.json" + query)
    if status != 200 or not headers.get_content_type().startswith("application/json"):
        raise AssertionError(f"bad JSON export response: HTTP {status}, {headers!r}")
    disposition = headers.get("Content-Disposition", "")
    if "attachment" not in disposition.lower() or "json" not in disposition.lower():
        raise AssertionError(f"JSON export is missing an attachment filename: {disposition!r}")
    validate_json_report(json.loads(body.decode("utf-8")), contents, root, "extension")

    status, headers, body = http_get(base_url + "/report.csv" + query)
    if status != 200 or not headers.get_content_type().startswith("text/csv"):
        raise AssertionError(f"bad CSV export response: HTTP {status}, {headers!r}")
    disposition = headers.get("Content-Disposition", "")
    if "attachment" not in disposition.lower() or "csv" not in disposition.lower():
        raise AssertionError(f"CSV export is missing an attachment filename: {disposition!r}")
    csv_text = body.decode("utf-8-sig")
    validate_csv_report(csv_text, contents, root, "extension")


def verify_tree_unchanged(root, contents, before):
    after = source_manifest(contents)
    if after != before:
        raise AssertionError(f"scan/report changed source file hash or mtime\nbefore={before!r}\nafter={after!r}")
    actual_files = {str(path.resolve()) for path in root.rglob("*") if path.is_file()}
    if actual_files != set(before):
        raise AssertionError(f"scan/report changed source file paths: {actual_files!r}")


def main():
    args = parse_args()
    with tempfile.TemporaryDirectory(prefix="spacehound-report-smoke-") as temporary_directory:
        temporary_root = Path(temporary_directory)
        binary = resolve_binary(args.binary, temporary_root)
        root, contents = create_fixtures(temporary_root)
        before = source_manifest(contents)

        json_path = temporary_root / "完整扫描报告.json"
        run_cli(
            binary,
            ["scan", root, "--group-by", "extension", "--duplicates", "--output", json_path],
        )
        report = json.loads(json_path.read_text(encoding="utf-8"))
        validate_json_report(report, contents, root, "extension")

        csv_path = temporary_root / "完整扫描报告.csv"
        run_cli(
            binary,
            ["scan", root, "--group-by", "extension", "--duplicates", "--output", csv_path],
        )
        validate_csv_report(csv_path.read_text(encoding="utf-8-sig"), contents, root, "extension")

        size_json_path = temporary_root / "按大小排序.json"
        run_cli(
            binary,
            ["scan", root, "--group-by", "size", "--duplicates", "--output", size_json_path],
        )
        validate_json_report(
            json.loads(size_json_path.read_text(encoding="utf-8")), contents, root, "size"
        )

        process = None
        try:
            process, log_path, base_url, status, headers, body = start_web(
                binary, root, temporary_root
            )
            html = body.decode("utf-8")
            if status != 200 or not headers.get_content_type().startswith("text/html"):
                raise AssertionError(f"bad web home response: HTTP {status}, {headers!r}")
            if "full-report-export" not in html:
                raise AssertionError("web home does not render the complete-report export control")
            if "重复原件.txt" not in html or "副本.bin" not in html:
                raise AssertionError("web home does not display the expected duplicate paths")
            if "类型" not in html or "报告" not in html:
                raise AssertionError("web home does not show the report/type interface")
            validate_http_report_exports(base_url, contents, root)
        finally:
            if process is not None:
                stop_web(process)

        verify_tree_unchanged(root, contents, before)
        print("PASS: CLI JSON and CSV contain complete Chinese-path scan reports")
        print("PASS: JSON/CSV preserve directory, type, largest-file, and duplicate details")
        print("PASS: real web HTTP page displays report controls and duplicate paths")
        print("PASS: real web HTTP report JSON and CSV exports match the CLI data")
        print("PASS: scanning and exporting preserve every source-file hash and mtime")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError, UnicodeError, ValueError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
