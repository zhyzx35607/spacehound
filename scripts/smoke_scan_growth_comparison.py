#!/usr/bin/env python3
import hashlib
import json
import os
import shlex
import socket
import subprocess
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright


def source_manifest(roots):
    manifest = []
    for root in roots:
        if not root.is_dir():
            continue
        for path in sorted(path for path in root.rglob("*") if path.is_file()):
            before = path.stat()
            content = path.read_bytes()
            after = path.stat()
            signature_before = (
                before.st_dev,
                before.st_ino,
                before.st_size,
                before.st_mtime_ns,
                before.st_ctime_ns,
            )
            signature_after = (
                after.st_dev,
                after.st_ino,
                after.st_size,
                after.st_mtime_ns,
                after.st_ctime_ns,
            )
            if signature_before != signature_after or len(content) != after.st_size:
                raise AssertionError(f"读取时扫描源文件发生变化：{path}")
            manifest.append(
                (
                    str(root.resolve()),
                    path.relative_to(root).as_posix(),
                    len(content),
                    hashlib.sha256(content).hexdigest(),
                    after.st_dev,
                    after.st_ino,
                    after.st_mtime_ns,
                    after.st_ctime_ns,
                )
            )
    return tuple(manifest)


def run_cli(binary, args, roots, expect_success=True):
    command = [str(binary), *(str(argument) for argument in args)]
    before = source_manifest(roots)
    result = subprocess.run(command, capture_output=True, encoding="utf-8")
    after = source_manifest(roots)

    print(f"命令：{shlex.join(command)}")
    print(f"退出码：{result.returncode}")
    if (result.returncode == 0) != expect_success:
        expectation = "成功" if expect_success else "失败"
        raise AssertionError(
            f"CLI 命令预期{expectation}，实际退出码 {result.returncode}："
            f"{result.stderr.strip()}"
        )
    if before != after:
        raise AssertionError("CLI 执行前后扫描源文件路径、字节数、哈希或元数据发生变化")
    return result


def saved_snapshot_path(result):
    prefix = "快照已保存："
    first_line = result.stdout.splitlines()[0]
    if not first_line.startswith(prefix):
        raise AssertionError(f"快照保存输出不匹配：{result.stdout}")
    return Path(first_line.removeprefix(prefix)).resolve()


def relative_file_changes(root, changes):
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


def free_local_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def web_order(change):
    delta = change["delta"]
    if delta > 0:
        return 0, -delta, change["path"]
    if delta < 0:
        return 1, delta, change["path"]
    return 2, 0, change["path"]


def check_web(binary, root, baseline, roots, report, repository):
    address = f"127.0.0.1:{free_local_port()}"
    command = [str(binary), "web", str(root), "--compare", str(baseline), "--bind", address]
    before = source_manifest(roots)
    print(f"命令：{shlex.join(command)}")
    server = subprocess.Popen(
        command,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        page_errors = []
        console_errors = []
        server_errors = []
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(headless=True)
            page = browser.new_page()
            page.on("pageerror", lambda error: page_errors.append(str(error)))
            page.on(
                "console",
                lambda message: console_errors.append(message.text)
                if message.type == "error"
                else None,
            )
            page.on(
                "response",
                lambda response: server_errors.append(
                    f"HTTP {response.status} {response.url}"
                )
                if response.status >= 500
                else None,
            )
            response = None
            last_error = None
            for _ in range(100):
                if server.poll() is not None:
                    raise AssertionError(f"Web 服务提前退出，退出码 {server.returncode}")
                try:
                    response = page.goto(
                        f"http://{address}/", wait_until="domcontentloaded", timeout=1000
                    )
                    break
                except Exception as error:
                    last_error = error
                    time.sleep(0.1)
            if response is None:
                raise AssertionError(f"Web 服务未能响应：{last_error}")
            if response.status != 200:
                raise AssertionError(f"Web 服务返回 HTTP {response.status}")

            page.get_by_role("heading", name="增长与缩减").wait_for()
            body_text = page.locator("body").inner_text()
            if str(root) not in body_text:
                raise AssertionError("网页未展示实际比较扫描根目录")
            if "目录占用包含其后代，请勿把目录汇总与文件明细相加" not in body_text:
                raise AssertionError("网页未说明目录汇总不可与文件明细相加")
            if "不推断文件改名" not in body_text:
                raise AssertionError("网页未说明不会根据路径变化推断文件改名")

            expected = sorted(report["file_changes"], key=web_order)
            rows = page.locator("table.file-change-table tbody tr")
            actual = []
            for row in rows.all():
                cells = row.locator("td").all_text_contents()
                if len(cells) != 6:
                    raise AssertionError(f"网页文件变化列数不匹配：{cells}")
                actual.append(
                    {
                        "kind": cells[0].strip(),
                        "previous_size": cells[1].strip(),
                        "current_size": cells[2].strip(),
                        "delta": int(row.get_attribute("data-delta")),
                        "path": cells[4].strip(),
                    }
                )

            for change, rendered in zip(expected, actual, strict=True):
                previous_size = change["previous_size"]
                current_size = change["current_size"]
                kind = (
                    "新增"
                    if previous_size is None
                    else "删除"
                    if current_size is None
                    else "大小变化"
                )
                if rendered["kind"] != kind:
                    raise AssertionError(f"网页文件变化类型不匹配：{rendered}")
                if rendered["path"] != change["path"]:
                    raise AssertionError(f"网页文件路径或排序与 CLI 不匹配：{rendered}")
                if rendered["delta"] != change["delta"]:
                    raise AssertionError(f"网页文件差值与 CLI 不匹配：{rendered}")
                for field, size in (
                    ("previous_size", previous_size),
                    ("current_size", current_size),
                ):
                    if size is not None and f"{size} 字节" not in rendered[field]:
                        raise AssertionError(f"网页未显示精确文件大小：{rendered}")

            positive_cli = [change["path"] for change in expected if change["delta"] > 0]
            positive_web = [change["path"] for change in actual if change["delta"] > 0]
            if positive_web != positive_cli:
                raise AssertionError(
                    f"网页增长排序与 CLI 比较结果不一致：{positive_web} != {positive_cli}"
                )
            required_paths = {
                str(root / "新增" / "新 文件.bin"),
                str(root / "删除" / "旧 文件.dat"),
                str(root / "缩小" / "缩小 文件.bin"),
                str(root / "扩写" / "可变 文件.txt"),
            }
            if {change["path"] for change in actual} != required_paths:
                raise AssertionError(f"网页新增、删除或大小变化项目不完整：{actual}")

            artifact_dir = Path(
                os.environ.get(
                    "SCAN_GROWTH_ARTIFACT_DIR",
                    repository / "artifacts" / "scan-growth",
                )
            )
            if not artifact_dir.is_absolute():
                artifact_dir = repository / artifact_dir
            artifact_dir.mkdir(parents=True, exist_ok=True)
            screenshot = artifact_dir / "growth-comparison.png"
            page.screenshot(path=str(screenshot), full_page=True)
            browser.close()

        if page_errors or console_errors or server_errors:
            raise AssertionError(
                f"网页存在运行错误：pageerror={page_errors}，console.error={console_errors}，"
                f"HTTP 5xx={server_errors}"
            )
        print(f"Playwright 截图：{screenshot}")
        print(f"Playwright 文件变化排序：{[change['delta'] for change in actual]}")
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()

    if source_manifest(roots) != before:
        raise AssertionError("Web 检查前后扫描源文件路径、字节数、哈希或元数据发生变化")


def main():
    repository = Path(__file__).resolve().parent.parent
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    if not target_dir.is_absolute():
        target_dir = repository / target_dir
    target_dir = target_dir.resolve()
    build_environment = os.environ.copy()
    build_environment["CARGO_TARGET_DIR"] = str(target_dir)
    build_command = ["cargo", "build", "--quiet", "--locked", "--bin", "spacehound"]
    print(f"构建：{shlex.join(build_command)}")
    subprocess.run(build_command, cwd=repository, env=build_environment, check=True)
    binary_name = "spacehound.exe" if os.name == "nt" else "spacehound"
    binary = target_dir / "debug" / binary_name
    if not binary.is_file():
        raise AssertionError(f"构建完成但未找到 CLI：{binary}")

    with TemporaryDirectory(prefix="spacehound growth comparison ") as directory:
        scratch = Path(directory).resolve()
        root = scratch / "扫描 根目录 空间"
        other_root = scratch / "另一个 扫描根目录"
        growth_file = root / "扩写" / "可变 文件.txt"
        shrink_file = root / "缩小" / "缩小 文件.bin"
        removed_file = root / "删除" / "旧 文件.dat"
        unchanged_file = root / "保持" / "不变 文件.dat"

        for path in (growth_file, shrink_file, removed_file, unchanged_file):
            path.parent.mkdir(parents=True, exist_ok=True)
        growth_file.write_bytes(b"old")
        shrink_file.write_bytes(b"s" * 11)
        removed_file.write_bytes(b"r" * 7)
        unchanged_file.write_bytes(b"u" * 17)

        old_snapshot = scratch / "旧 快照.snapshot"
        current_snapshot = scratch / "当前 快照.snapshot"
        unchanged_snapshot = scratch / "未变化 快照.snapshot"
        roots = (root, other_root)

        saved_old = run_cli(
            binary,
            ("snapshot", root, "--output", old_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_old) != old_snapshot:
            raise AssertionError("基线快照未保存到扫描根目录之外的预期路径")
        (other_root / "不同根目录 文件.dat").parent.mkdir(parents=True, exist_ok=True)
        (other_root / "不同根目录 文件.dat").write_bytes(b"other")
        different_root = run_cli(
            binary,
            ("compare", old_snapshot, other_root, "--format", "json"),
            roots,
            expect_success=False,
        )
        if "两个快照对应的扫描根目录范围不同" not in different_root.stderr:
            raise AssertionError("不同扫描根目录未被 CLI 明确拒绝比较")

        growth_file.write_bytes(b"expanded")
        shrink_file.write_bytes(b"small")
        removed_file.unlink()
        added_file = root / "新增" / "新 文件.bin"
        added_file.parent.mkdir(parents=True)
        added_file.write_bytes(b"n" * 257)

        compared = run_cli(
            binary,
            ("compare", old_snapshot, root, "--format", "json"),
            roots,
        )
        report = json.loads(compared.stdout)
        if Path(report["root"]) != root or report["incomplete_directories"]:
            raise AssertionError("比较报告根目录不匹配，或样例扫描并不完整")
        totals = (
            report["old_total_bytes"],
            report["current_total_bytes"],
            report["total_delta"],
        )
        if totals != (38, 287, 249):
            raise AssertionError(f"比较总字节数不匹配：{totals}")
        if report["added_file_bytes"] != 257:
            raise AssertionError(f"新增文件总占用不匹配：{report['added_file_bytes']}")
        if not report["old_captured_at"] or not report["current_captured_at"]:
            raise AssertionError("比较报告未保留两次实际扫描时间")
        expected_files = [
            ("新增/新 文件.bin", "新增", None, 257, 257),
            ("删除/旧 文件.dat", "删除", 7, None, -7),
            ("缩小/缩小 文件.bin", "大小变化", 11, 5, -6),
            ("扩写/可变 文件.txt", "大小变化", 3, 8, 5),
        ]
        files = relative_file_changes(root, report["file_changes"])
        if sorted(files) != sorted(expected_files):
            raise AssertionError(f"文件类型、路径或精确字节数不匹配：{files}")
        table = run_cli(binary, ("compare", old_snapshot, root), roots)
        for expected in ("扫描根目录：", "比较时间：基线", "新增文件占用：257 B（257 字节）"):
            if expected not in table.stdout:
                raise AssertionError(f"CLI 表格输出缺少预期内容：{expected!r}")
        if str(root) not in table.stdout:
            raise AssertionError("CLI 表格输出未显示实际扫描根目录")

        saved_current = run_cli(
            binary,
            ("snapshot", root, "--output", current_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_current) != current_snapshot:
            raise AssertionError("当前快照未保存到扫描根目录之外的预期路径")

        saved_unchanged = run_cli(
            binary,
            ("snapshot", root, "--output", unchanged_snapshot),
            roots,
        )
        if saved_snapshot_path(saved_unchanged) != unchanged_snapshot:
            raise AssertionError("未变化快照未保存到扫描根目录之外的预期路径")
        unchanged = run_cli(
            binary,
            ("compare", current_snapshot, unchanged_snapshot, "--format", "json"),
            roots,
        )
        unchanged_report = json.loads(unchanged.stdout)
        unchanged_totals = (
            unchanged_report["old_total_bytes"],
            unchanged_report["current_total_bytes"],
            unchanged_report["total_delta"],
        )
        if unchanged_totals != (287, 287, 0):
            raise AssertionError(f"未变化比较字节数不匹配：{unchanged_totals}")
        if unchanged_report["file_changes"] or unchanged_report["directories"]:
            raise AssertionError("未变化快照比较应没有文件或目录变化")

        check_web(binary, root, old_snapshot, roots, report, repository)
        print("通过：JSON 精确报告新增、删除、缩小、增大及零变化样例。")
        print("通过：Playwright 实际打开网页，核对 CLI 一致的增长排序与文件字节数。")
        print("通过：CLI 与 Web 检查均未改写扫描源文件。")


if __name__ == "__main__":
    main()
