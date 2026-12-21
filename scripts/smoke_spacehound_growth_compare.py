#!/usr/bin/env python3
import hashlib
import json
import os
import shlex
import socket
import subprocess
import tempfile
import time
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
ARTIFACTS_DIR = Path(tempfile.gettempdir()) / "spacehound-growth-compare-artifacts"


class BrowserUnavailable(RuntimeError):
    pass


def clean_text(value: str, scratch: Path | None = None) -> str:
    if scratch is not None:
        value = value.replace(str(scratch), "<sample>")
    value = value.replace(str(REPOSITORY_ROOT), "<repository>")
    value = value.replace(str(Path(tempfile.gettempdir())), "<temporary>")
    return value.strip()


def record(lines: list[str], message: str) -> None:
    lines.append(message)
    print(message)


def run_command(
    command: list[str],
    lines: list[str],
    scratch: Path | None = None,
    cwd: Path = REPOSITORY_ROOT,
) -> subprocess.CompletedProcess[str]:
    display_command = clean_text(shlex.join(command), scratch)
    record(lines, f"$ {display_command}")
    result = subprocess.run(
        command,
        cwd=cwd,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
    )
    if result.stdout.strip():
        record(lines, f"stdout: {clean_text(result.stdout, scratch)}")
    if result.stderr.strip():
        record(lines, f"stderr: {clean_text(result.stderr, scratch)}")
    record(lines, f"exit code: {result.returncode}")
    return result


def source_manifest(root: Path) -> tuple[tuple[str, int, str], ...]:
    return tuple(
        (
            path.relative_to(root).as_posix(),
            path.stat().st_size,
            hashlib.sha256(path.read_bytes()).hexdigest(),
        )
        for path in sorted(root.rglob("*"))
        if path.is_file()
    )


def run_cli(
    binary: Path,
    arguments: tuple[object, ...],
    root: Path,
    scratch: Path,
    lines: list[str],
    expect_success: bool = True,
) -> subprocess.CompletedProcess[str]:
    command = [str(binary), *(str(argument) for argument in arguments)]
    before = source_manifest(root)
    result = run_command(command, lines, scratch=scratch)
    after = source_manifest(root)
    if (result.returncode == 0) != expect_success:
        expectation = "success" if expect_success else "failure"
        raise AssertionError(
            f"CLI expected {expectation}, got exit code {result.returncode}"
        )
    if after != before:
        raise AssertionError("CLI changed fixture paths or file sizes")
    return result


def saved_snapshot_path(result: subprocess.CompletedProcess[str]) -> Path:
    prefix = "快照已保存："
    line = next(
        (line for line in result.stdout.splitlines() if line.startswith(prefix)),
        None,
    )
    if line is None:
        raise AssertionError(f"snapshot save message missing: {result.stdout}")
    return Path(line.removeprefix(prefix))


def relative_changes(root: Path, changes: list[dict]) -> list[tuple]:
    normalized = []
    for change in changes:
        change_path = Path(change["path"])
        if change_path.is_absolute():
            change_path = change_path.relative_to(root)
        normalized.append(
            (
                change_path.as_posix() or ".",
                change["type"],
                change["previous_size"],
                change["current_size"],
                change["delta"],
            )
        )
    return normalized


def verify_cli(
    binary: Path, scratch: Path, lines: list[str]
) -> tuple[Path, str, str, dict]:
    root = scratch / "扫描 根目录 空间"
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

    old_name = "before"
    current_name = "current"
    run_cli(
        binary,
        ("snapshot", root, "--name", old_name),
        root,
        scratch,
        lines,
    )

    growth_file.write_bytes(b"expanded")
    shrink_file.write_bytes(b"small")
    removed_file.unlink()
    added_file.parent.mkdir(parents=True)
    added_file.write_bytes(b"n" * 257)
    run_cli(
        binary,
        ("snapshot", root, "--name", current_name),
        root,
        scratch,
        lines,
    )

    result = run_cli(
        binary,
        (
            "compare",
            old_name,
            current_name,
            "--root",
            root,
            "--format",
            "json",
        ),
        root,
        scratch,
        lines,
    )
    report = json.loads(result.stdout)
    reported_root = Path(report["root"])
    root_matches = (
        reported_root == root
        if reported_root.is_absolute()
        else reported_root == Path(".")
    )
    if not root_matches:
        raise AssertionError("growth report root does not match the fixture")
    if report["incomplete_directories"]:
        raise AssertionError(
            f"fixture scan should be complete: {report['incomplete_directories']}"
        )
    totals = (
        report["old_total_bytes"],
        report["current_total_bytes"],
        report["total_delta"],
    )
    if totals != (38, 287, 249):
        raise AssertionError(f"unexpected CLI totals: {totals}")

    directories = relative_changes(root, report["directories"])
    expected_directories = [
        ("新增", "新增", 0, 257, 257),
        (".", "修改", 38, 287, 249),
        ("扩写", "修改", 3, 8, 5),
        ("删除", "修改", 7, 0, -7),
        ("缩小", "修改", 11, 5, -6),
    ]
    if directories != expected_directories:
        raise AssertionError(f"unexpected directory changes: {directories}")

    files = relative_changes(root, report["file_changes"])
    expected_files = [
        ("新增/新 文件.bin", "新增", None, 257, 257),
        ("扩写/可变 文件.txt", "大小变化", 3, 8, 5),
        ("缩小/缩小 文件.bin", "大小变化", 11, 5, -6),
        ("删除/旧 文件.dat", "删除", 7, None, -7),
    ]
    if files != expected_files:
        raise AssertionError(f"unexpected file classifications or order: {files}")
    if sum(change[-1] for change in files) != report["total_delta"]:
        raise AssertionError("file-change sum does not match the root delta")
    if any("保持" in change[0] for change in files):
        raise AssertionError("unchanged file was included in the comparison")

    summary = {
        "old_total_bytes": report["old_total_bytes"],
        "current_total_bytes": report["current_total_bytes"],
        "total_delta": report["total_delta"],
        "root_file_manifest": [
            {"path": path, "size": size, "sha256": digest}
            for path, size, digest in source_manifest(root)
        ],
        "directories": [
            {
                "path": path,
                "type": kind,
                "previous_size": previous,
                "current_size": current,
                "delta": delta,
            }
            for path, kind, previous, current, delta in directories
        ],
        "file_changes": [
            {
                "path": path,
                "type": kind,
                "previous_size": previous,
                "current_size": current,
                "delta": delta,
            }
            for path, kind, previous, current, delta in files
        ],
    }
    record(
        lines,
        "Named CLI comparison passed: 38 -> 287 bytes, net +249 bytes.",
    )
    return root, old_name, current_name, summary


def available_port() -> int:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return int(listener.getsockname()[1])


def wait_for_server(
    process: subprocess.Popen,
    port: int,
    log,
    scratch: Path,
) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            log.seek(0)
            details = clean_text(log.read(), scratch)
            raise RuntimeError(
                f"web server exited with {process.returncode}: {details}"
            )
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    process.terminate()
    raise TimeoutError("web server did not start within 30 seconds")


def sanitize_page(page, scratch: Path) -> None:
    page.evaluate(
        """temporaryPath => {
            const replacement = '<temporary>';
            const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
            while (walker.nextNode()) {
                walker.currentNode.textContent = walker.currentNode.textContent.replaceAll(temporaryPath, replacement);
            }
            for (const element of document.body.querySelectorAll('*')) {
                for (const attribute of element.attributes) {
                    attribute.value = attribute.value.replaceAll(temporaryPath, replacement);
                }
            }
        }""",
        str(scratch),
    )


def verify_web(
    binary: Path,
    root: Path,
    old_name: str,
    current_name: str,
    scratch: Path,
    screenshot: Path,
    lines: list[str],
    expected: dict,
) -> None:
    port = available_port()
    address = f"127.0.0.1:{port}"
    server_log = tempfile.TemporaryFile(mode="w+t", encoding="utf-8")
    process = None
    try:
        command = [
            str(binary),
            "web",
            str(root),
            "--bind",
            address,
        ]
        record(lines, f"$ {clean_text(shlex.join(command), scratch)}")
        process = subprocess.Popen(
            command,
            cwd=REPOSITORY_ROOT,
            stdout=server_log,
            stderr=subprocess.STDOUT,
            text=True,
        )
        wait_for_server(process, port, server_log, scratch)

        try:
            from playwright.sync_api import sync_playwright
        except ModuleNotFoundError as error:
            raise BrowserUnavailable("Python Playwright package is not installed") from error

        with sync_playwright() as playwright:
            chromium_path = Path(playwright.chromium.executable_path)
            if not chromium_path.is_file():
                raise BrowserUnavailable(
                    "Playwright Chromium is not installed at its expected path"
                )
            try:
                browser = playwright.chromium.launch(headless=True)
            except Exception as error:
                raise BrowserUnavailable(
                    f"Playwright Chromium could not launch: {clean_text(str(error), scratch)}"
                ) from error

            page_errors: list[str] = []
            console_errors: list[str] = []
            http_errors: list[str] = []
            page = browser.new_page(viewport={"width": 1440, "height": 1000})
            page.on("pageerror", lambda error: page_errors.append(str(error)))
            page.on(
                "console",
                lambda message: console_errors.append(message.text)
                if message.type == "error"
                else None,
            )
            page.on(
                "response",
                lambda response: http_errors.append(
                    f"{response.status} {response.url}"
                )
                if response.status >= 500
                else None,
            )
            page.goto(f"http://{address}/", wait_until="domcontentloaded")
            page.locator("#snapshot-old").select_option(old_name)
            page.locator("#snapshot-new").select_option(current_name)
            page.get_by_role("button", name="比较快照").click()
            growth = page.locator("#growth-results")
            growth.wait_for(state="visible")
            if page.locator("#snapshot-old").input_value() != old_name:
                raise AssertionError("web comparison did not retain the old snapshot")
            if page.locator("#snapshot-new").input_value() != current_name:
                raise AssertionError("web comparison did not retain the current snapshot")
            paragraphs = growth.locator("p").all_inner_texts()
            total_lines = [line for line in paragraphs if "当前占用" in line]
            if len(total_lines) != 1:
                raise AssertionError("web page did not show exactly one root total")
            root_total = total_lines[0]
            expected_delta = f"+{expected['total_delta']} 字节"
            expected_current = f"{expected['current_total_bytes']} 字节"
            if expected_delta not in root_total:
                raise AssertionError(f"web delta differs from CLI: {root_total}")
            if expected_current not in root_total:
                raise AssertionError(f"web current total differs from CLI: {root_total}")

            expected_file_changes = {
                item["path"]: item["delta"] for item in expected["file_changes"]
            }
            web_file_changes = {}
            for row in growth.locator(".file-growth-ranking tr[data-delta]").all():
                path = row.locator("td.path").inner_text()
                web_file_changes[path] = int(row.get_attribute("data-delta"))
            if web_file_changes != expected_file_changes:
                raise AssertionError(
                    f"web file details differ from CLI: {web_file_changes}"
                )
            if source_manifest(root) != tuple(
                (item["path"], item["size"], item["sha256"])
                for item in expected["root_file_manifest"]
            ):
                raise AssertionError("web server changed fixture paths or file sizes")
            if page_errors or console_errors or http_errors:
                raise AssertionError(
                    "browser errors: "
                    f"page={page_errors!r}, console={console_errors!r}, "
                    f"HTTP 5xx={http_errors!r}"
                )

            sanitize_page(page, scratch)
            screenshot.parent.mkdir(parents=True, exist_ok=True)
            growth.screenshot(path=str(screenshot))
            record(
                lines,
                f"Web named-snapshot comparison passed: {expected_delta}; current {expected_current}; all four file details match CLI.",
            )
    finally:
        if process is not None and process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        server_log.close()


def main() -> int:
    import argparse

    parser = argparse.ArgumentParser(
        description="Build Spacehound and smoke-test CLI and web growth comparison"
    )
    parser.add_argument(
        "--artifacts-dir",
        type=Path,
        default=ARTIFACTS_DIR,
        help="directory for sanitized run log, evidence JSON, and screenshot",
    )
    args = parser.parse_args()
    artifacts_dir = args.artifacts_dir.resolve()
    artifacts_dir.mkdir(parents=True, exist_ok=True)
    log_path = artifacts_dir / "run.log"
    evidence_path = artifacts_dir / "evidence.json"
    screenshot_path = artifacts_dir / "growth-comparison.png"

    lines: list[str] = []
    evidence: dict = {
        "status": "failed",
        "checks": [
            "locked Cargo metadata and release build",
            "CLI snapshot comparison totals, classifications, and ordering",
            "web-selected named snapshots, root totals, and file details",
        ],
        "browser": {"status": "not_run"},
    }
    scratch: Path | None = None
    try:
        metadata_result = run_command(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--no-deps"],
            lines,
        )
        if metadata_result.returncode != 0:
            raise RuntimeError("locked Cargo metadata failed")
        metadata = json.loads(metadata_result.stdout)
        target_directory = Path(metadata["target_directory"])
        build_result = run_command(
            ["cargo", "build", "--release", "--locked", "--bin", "spacehound"],
            lines,
        )
        if build_result.returncode != 0:
            raise RuntimeError("locked release build failed")
        binary = target_directory / "release" / "spacehound"
        if os.name == "nt":
            binary = binary.with_suffix(".exe")
        if not binary.is_file():
            raise RuntimeError(f"release binary not found: {binary}")

        with tempfile.TemporaryDirectory(prefix="spacehound growth compare ") as directory:
            scratch = Path(directory).resolve()
            root, old_name, current_name, comparison = verify_cli(
                binary, scratch, lines
            )
            evidence["comparison"] = comparison
            evidence["browser"] = {"status": "running"}
            try:
                verify_web(
                    binary,
                    root,
                    old_name,
                    current_name,
                    scratch,
                    screenshot_path,
                    lines,
                    comparison,
                )
            except BrowserUnavailable as error:
                reason = clean_text(str(error), scratch)
                evidence["browser"] = {"status": "unavailable", "reason": reason}
                raise
            else:
                evidence["browser"] = {
                    "status": "passed",
                    "screenshot": screenshot_path.name,
                }
                evidence["status"] = "passed"
        record(lines, "All CLI and browser growth-comparison checks passed.")
    except Exception as error:
        evidence["status"] = "failed"
        evidence["error"] = clean_text(str(error), scratch)
        record(lines, f"FAILED: {clean_text(str(error), scratch)}")
        raise
    finally:
        log_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
        evidence_path.write_text(
            json.dumps(evidence, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        print(f"Run log: {log_path}")
        print(f"Evidence: {evidence_path}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
