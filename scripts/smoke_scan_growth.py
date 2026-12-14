#!/usr/bin/env python3
import argparse
import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path

MIB = 1024 * 1024


def format_bytes(byte_count: int) -> str:
    units = ("B", "KiB", "MiB", "GiB", "TiB")
    amount = float(byte_count)
    unit = 0
    while amount >= 1024 and unit < len(units) - 1:
        amount /= 1024
        unit += 1
    if unit == 0:
        return f"{byte_count} B"
    return f"{amount:.1f} {units[unit]}"


def relative_path(root: Path, value: str) -> str:
    return Path(value).relative_to(root).as_posix()


def run_checked(command: list[str], stdout_path: Path, stderr_path: Path) -> str:
    result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8")
    stdout_path.write_text(result.stdout, encoding="utf-8")
    stderr_path.write_text(result.stderr, encoding="utf-8")
    if result.returncode:
        raise RuntimeError(
            f"命令失败（退出码 {result.returncode}）：{command!r}\n"
            f"{result.stderr.strip()}"
        )
    return result.stdout


class Evidence:
    def __init__(self, output: Path, fixture_root: Path, binary: Path):
        self.output = output
        self.cli_directory = output / "cli"
        self.fixture_root = fixture_root
        self.binary = binary
        self.commands: list[dict] = []
        self.checks: list[dict] = []

    def cli(self, label: str, *arguments: object) -> str:
        command = [str(self.binary), *(str(argument) for argument in arguments)]
        self.commands.append({"label": label, "argv": command})
        return run_checked(
            command,
            self.cli_directory / f"{label}.stdout.log",
            self.cli_directory / f"{label}.stderr.log",
        )

    def check(self, name: str, details: dict) -> None:
        self.checks.append({"name": name, **details})

    def write(self, status: str, error: str | None = None) -> None:
        (self.cli_directory / "commands.json").write_text(
            json.dumps(self.commands, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        document = {
            "status": status,
            "fixture_root": str(self.fixture_root),
            "binary": str(self.binary),
            "checks": self.checks,
            "artifacts": {
                "comparison_report": "comparison-report.json",
                "snapshot_comparison_report": "comparison-snapshots.json",
                "playwright_screenshot": "growth-comparison.png",
                "cli_logs": "cli/",
                "web_server_log": "web-server.log",
            },
        }
        if error:
            document["error"] = error
        (self.output / "assertions.json").write_text(
            json.dumps(document, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )


def saved_snapshot_path(output: str) -> Path:
    prefix = "快照已保存："
    first_line = output.splitlines()[0] if output.splitlines() else ""
    if not first_line.startswith(prefix):
        raise AssertionError(f"快照保存输出不匹配：{output!r}")
    return Path(first_line.removeprefix(prefix))


def create_fixture(root: Path) -> dict[str, Path]:
    root.mkdir(parents=True)
    log_file = root / "日志" / "应用.log"
    deleted_file = root / "归档" / "旧文件.bin"
    hardlink_original = root / "硬链接" / "数据.bin"
    hardlink_alias_one = root / "硬链接" / "别名一.bin"
    hardlink_alias_two = root / "硬链接" / "别名二.bin"
    added_file = root / "缓存" / "构建" / "新包.bin"

    for file_path in (log_file, deleted_file, hardlink_original):
        file_path.parent.mkdir(parents=True, exist_ok=True)
    log_file.write_bytes(b"l" * MIB)
    deleted_file.write_bytes(b"d" * (2 * MIB))
    hardlink_original.write_bytes(b"h" * (2 * MIB))
    os.link(hardlink_original, hardlink_alias_one)
    os.link(hardlink_original, hardlink_alias_two)
    return {
        "log": log_file,
        "deleted": deleted_file,
        "hardlink_original": hardlink_original,
        "hardlink_alias_one": hardlink_alias_one,
        "hardlink_alias_two": hardlink_alias_two,
        "added": added_file,
    }


def stat_allocation(file_path: Path) -> tuple[str, int, int]:
    result = subprocess.run(
        ["stat", "--format=%d:%i:%b:%B:%h", "--", str(file_path)],
        capture_output=True,
        text=True,
        check=True,
    )
    device, inode, blocks, block_size, hard_links = result.stdout.strip().split(":")
    return f"{device}:{inode}", int(blocks) * int(block_size), int(hard_links)


def unique_allocated_bytes(paths: list[Path]) -> tuple[int, int]:
    identities: dict[str, int] = {}
    path_total = 0
    for file_path in paths:
        identity, allocated, _ = stat_allocation(file_path)
        path_total += allocated
        identities[identity] = allocated
    return sum(identities.values()), path_total


def verify_scan_output(
    output: str,
    root: Path,
    file_count: int,
    logical_total: int,
    unique_allocated: int,
) -> None:
    expected_summary = f"总占用 {format_bytes(logical_total)} · {file_count} 个文件 ·"
    if expected_summary not in output:
        raise AssertionError(
            "scan 逻辑总量不匹配："
            f"预期 {logical_total} 字节 / {file_count} 个文件"
        )

    heading = "目录实际分配空间排行（子树内按文件身份去重；不代表删除后可释放空间）："
    if heading not in output:
        raise AssertionError("scan 未显示按唯一文件身份统计的分配空间说明")
    expected_allocation = f"  {format_bytes(unique_allocated)}  {root}"
    if expected_allocation not in output:
        raise AssertionError(
            "scan 分配空间总量与 GNU stat 唯一 inode 总量不匹配："
            f"预期行 {expected_allocation!r}"
        )


def relative_directory_changes(root: Path, report: dict) -> list[tuple[str, str, int]]:
    return [
        (
            relative_path(root, change["path"]),
            change["type"],
            change["delta"],
        )
        for change in report["directories"]
    ]


def relative_file_changes(root: Path, report: dict) -> list[tuple[str, str, int]]:
    changes = []
    for change in report["file_changes"]:
        kind = change["type"]
        changes.append((relative_path(root, change["path"]), kind, change["delta"]))
    return changes


def available_address() -> tuple[str, int]:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    return f"127.0.0.1:{port}", port


def wait_for_server(process: subprocess.Popen, port: int, log_path: Path) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            details = log_path.read_text(encoding="utf-8", errors="replace")
            raise RuntimeError(
                f"网页服务器已退出（退出码 {process.returncode}）：{details}"
            )
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    raise TimeoutError("网页服务器未能在 30 秒内启动")


def verify_web(
    evidence: Evidence,
    root: Path,
    screenshot_path: Path,
) -> list[tuple[str, int]]:
    try:
        from playwright.sync_api import sync_playwright
    except ImportError as error:
        raise RuntimeError("需要安装 Python Playwright 才能生成真实网页截图") from error

    address, port = available_address()
    web_log_path = evidence.output / "web-server.log"
    with web_log_path.open("w", encoding="utf-8") as web_log:
        process = subprocess.Popen(
            [str(evidence.binary), "web", str(root), "--bind", address],
            stdout=web_log,
            stderr=subprocess.STDOUT,
            text=True,
        )
        try:
            wait_for_server(process, port, web_log_path)
            with sync_playwright() as playwright:
                browser_path = Path(playwright.chromium.executable_path)
                if not browser_path.is_file():
                    raise RuntimeError(
                        "Playwright Chromium 未安装；请先安装与 Playwright 匹配的浏览器"
                    )
                browser = playwright.chromium.launch(headless=True)
                page = browser.new_page(viewport={"width": 1440, "height": 1000})
                page_errors: list[str] = []
                console_errors: list[str] = []
                http_errors: list[str] = []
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
                try:
                    page.goto(f"http://{address}/", wait_until="domcontentloaded")
                    old_selector = page.locator("#snapshot-old")
                    new_selector = page.locator("#snapshot-new")
                    old_selector.select_option("smoke-old")
                    new_selector.select_option("@current")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.get_by_role("button", name="比较快照").click()
                    results = page.locator("#growth-results")
                    results.wait_for()

                    growth_rows = page.locator(
                        "#growth-results .change-grid > section:first-child "
                        ".growth-directory-table tbody tr"
                    )
                    growth = []
                    for index in range(growth_rows.count()):
                        row = growth_rows.nth(index)
                        path_text = row.locator("td.path a.location-link").inner_text().strip()
                        growth.append(
                            (
                                relative_path(root, path_text),
                                int(row.get_attribute("data-delta")),
                                row.locator("td").nth(0).inner_text().strip(),
                            )
                        )
                    expected_growth = [
                        ("缓存", 8 * MIB, "新增"),
                        ("缓存/构建", 8 * MIB, "新增"),
                        ("日志", 4 * MIB, "仍存在"),
                    ]
                    if growth != expected_growth:
                        raise AssertionError(
                            f"网页增长目录排序不匹配：预期 {expected_growth!r}，实际 {growth!r}"
                        )

                    shrink_rows = page.locator(
                        "#growth-results .change-grid > section:nth-child(2) "
                        ".growth-directory-table tbody tr"
                    )
                    archive_row = shrink_rows.filter(has_text="归档").first
                    if archive_row.count() != 1:
                        raise AssertionError("网页缩减目录未显示已删除的归档目录")
                    if archive_row.locator("td").nth(0).inner_text().strip() != "消失":
                        raise AssertionError("网页未将归档目录标记为消失")
                    if archive_row.locator("a.location-link").count() != 0:
                        raise AssertionError("网页为已消失的归档目录提供了无效详情链接")
                    hardlink_row = shrink_rows.filter(has_text="硬链接").first
                    if hardlink_row.count() != 1:
                        raise AssertionError("网页缩减目录未显示硬链接路径变化")
                    if hardlink_row.locator("td").nth(0).inner_text().strip() != "仍存在":
                        raise AssertionError("网页未将仍存在的硬链接目录与消失目录区分")
                    if hardlink_row.locator("a.location-link").count() != 1:
                        raise AssertionError("网页未为仍存在的硬链接目录提供详情链接")
                    if "别名二.bin" not in results.inner_text():
                        raise AssertionError("网页文件变化未显示已删除的硬链接路径")

                    screenshot_path.parent.mkdir(parents=True, exist_ok=True)
                    results.screenshot(path=str(screenshot_path))
                    if not screenshot_path.is_file() or screenshot_path.stat().st_size == 0:
                        raise AssertionError("Playwright 未生成有效网页截图")
                    log_row = growth_rows.filter(has_text="日志").first
                    if log_row.locator("a", has_text="变化详情").count() != 1:
                        raise AssertionError("仍存在的增长目录缺少变化详情入口")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        log_row.locator("a", has_text="变化详情").click()
                    if page.get_by_text("目录变化详情").count() != 1:
                        raise AssertionError("点击仍存在目录后未进入目录变化详情")
                    if page_errors or console_errors or http_errors:
                        raise AssertionError(
                            "网页运行错误："
                            f"页面={page_errors!r} 控制台={console_errors!r} HTTP5xx={http_errors!r}"
                        )
                    return [(path, delta) for path, delta, _ in growth]
                finally:
                    browser.close()
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def run_smoke(evidence: Evidence) -> None:
    root = evidence.fixture_root.resolve()
    files = create_fixture(root)
    original_identity = stat_allocation(files["hardlink_original"])[0]
    alias_identities = [
        stat_allocation(files[name])[0]
        for name in ("hardlink_alias_one", "hardlink_alias_two")
    ]
    initial_link_count = stat_allocation(files["hardlink_original"])[2]
    if alias_identities != [original_identity, original_identity] or initial_link_count != 3:
        raise AssertionError("基线硬链接 fixture 未共享同一文件身份或路径数不为三")

    before_paths = [
        files["log"],
        files["deleted"],
        files["hardlink_original"],
        files["hardlink_alias_one"],
        files["hardlink_alias_two"],
    ]
    before_allocated, before_path_sum = unique_allocated_bytes(before_paths)
    if before_allocated >= before_path_sum:
        raise AssertionError("GNU stat fixture 未体现硬链接唯一 inode 去重")

    scan_before = evidence.cli("scan-before", "scan", root)
    verify_scan_output(scan_before, root, 5, 9 * MIB, before_allocated)
    evidence.check(
        "基线扫描及硬链接分配空间去重",
        {
            "logical_total_bytes": 9 * MIB,
            "file_paths": 5,
            "gnu_stat_unique_inode_allocated_bytes": before_allocated,
            "gnu_stat_per_path_allocated_bytes": before_path_sum,
            "hardlink_path_count": initial_link_count,
        },
    )

    baseline_snapshot = saved_snapshot_path(
        evidence.cli("snapshot-before", "snapshot", root, "--name", "smoke-old")
    )

    with files["log"].open("ab") as log_file:
        log_file.write(b"l" * (4 * MIB))
    files["deleted"].unlink()
    files["deleted"].parent.rmdir()
    files["hardlink_alias_two"].unlink()
    files["added"].parent.mkdir(parents=True)
    files["added"].write_bytes(b"n" * (8 * MIB))

    remaining_identity = stat_allocation(files["hardlink_original"])[0]
    remaining_alias_identity = stat_allocation(files["hardlink_alias_one"])[0]
    remaining_link_count = stat_allocation(files["hardlink_original"])[2]
    if remaining_identity != original_identity or remaining_alias_identity != original_identity:
        raise AssertionError("删除一个硬链接路径后，存留路径未保持同一文件身份")
    if remaining_link_count != 2:
        raise AssertionError(f"预期剩余两个硬链接路径，stat 报告 {remaining_link_count}")

    after_paths = [
        files["log"],
        files["hardlink_original"],
        files["hardlink_alias_one"],
        files["added"],
    ]
    after_allocated, after_path_sum = unique_allocated_bytes(after_paths)
    if after_allocated >= after_path_sum:
        raise AssertionError("修改后 GNU stat fixture 未体现硬链接唯一 inode 去重")

    scan_after = evidence.cli("scan-after", "scan", root)
    verify_scan_output(scan_after, root, 4, 17 * MIB, after_allocated)
    evidence.check(
        "修改后扫描及硬链接路径变化",
        {
            "logical_total_bytes": 17 * MIB,
            "file_paths": 4,
            "gnu_stat_unique_inode_allocated_bytes": after_allocated,
            "gnu_stat_per_path_allocated_bytes": after_path_sum,
            "remaining_hardlink_path_count": remaining_link_count,
            "interpretation": "删除一个别名是路径变化；另两个路径仍指向同一 inode，不据此声称数据块已释放。",
        },
    )

    current_snapshot = saved_snapshot_path(
        evidence.cli("snapshot-after", "snapshot", root, "--name", "smoke-new")
    )
    snapshots_output = evidence.cli("snapshots", "snapshots", root)
    if "smoke-old" not in snapshots_output or "smoke-new" not in snapshots_output:
        raise AssertionError("具名快照列表缺少 smoke-old 或 smoke-new")

    report_stdout = evidence.cli(
        "compare-current",
        "compare",
        baseline_snapshot,
        root,
        "--format",
        "json",
    )
    report = json.loads(report_stdout)
    (evidence.output / "comparison-report.json").write_text(
        report_stdout, encoding="utf-8"
    )
    if Path(report["root"]) != root or report["incomplete_directories"]:
        raise AssertionError("JSON 比较报告的扫描根目录或完整性状态不匹配")
    if (
        report["old_total_bytes"],
        report["current_total_bytes"],
        report["total_delta"],
    ) != (9 * MIB, 17 * MIB, 8 * MIB):
        raise AssertionError("比较报告总量应为 9 MiB → 17 MiB，净增 8 MiB")

    directories = relative_directory_changes(root, report)
    expected_directories = [
        (".", "修改", 8 * MIB),
        ("缓存", "新增", 8 * MIB),
        ("缓存/构建", "新增", 8 * MIB),
        ("日志", "修改", 4 * MIB),
        ("归档", "删除", -2 * MIB),
        ("硬链接", "修改", -2 * MIB),
    ]
    if directories != expected_directories:
        raise AssertionError(
            f"目录增长/缩减排序、类型或净变化不匹配：{directories!r}"
        )
    file_changes = relative_file_changes(root, report)
    expected_file_changes = {
        ("缓存/构建/新包.bin", "新增", 8 * MIB),
        ("日志/应用.log", "大小变化", 4 * MIB),
        ("归档/旧文件.bin", "删除", -2 * MIB),
        ("硬链接/别名二.bin", "删除", -2 * MIB),
    }
    if set(file_changes) != expected_file_changes:
        raise AssertionError(f"文件变化清单不匹配：{file_changes!r}")
    if not (directories[1][2] > directories[3][2] > 0):
        raise AssertionError("目录增长排序未将 +8 MiB 放在 +4 MiB 之前")
    evidence.check(
        "CLI 比较报告增长排序、已删除目录与硬链接路径变化",
        {
            "old_total_bytes": report["old_total_bytes"],
            "current_total_bytes": report["current_total_bytes"],
            "total_delta": report["total_delta"],
            "directory_changes": [
                {"path": path, "type": kind, "delta": delta}
                for path, kind, delta in directories
            ],
            "file_changes": [
                {"path": path, "type": kind, "delta": delta}
                for path, kind, delta in file_changes
            ],
            "hardlink_interpretation": "别名二.bin 路径已删除；数据.bin 和别名一.bin 仍共享原 inode，不表示共享数据块已释放。",
        },
    )

    snapshot_report_stdout = evidence.cli(
        "compare-snapshots",
        "compare",
        baseline_snapshot,
        current_snapshot,
        "--format",
        "json",
    )
    snapshot_report = json.loads(snapshot_report_stdout)
    (evidence.output / "comparison-snapshots.json").write_text(
        snapshot_report_stdout, encoding="utf-8"
    )
    if snapshot_report != report:
        raise AssertionError("实时目录比较与已保存快照比较报告不一致")
    evidence.check(
        "快照比较与实时扫描比较一致",
        {"comparison_reports_equal": True, "named_snapshots": ["smoke-old", "smoke-new"]},
    )

    screenshot = evidence.output / "growth-comparison.png"
    web_growth = verify_web(evidence, root, screenshot)
    evidence.check(
        "Playwright 网页比较及真实截图",
        {
            "selected_old_snapshot": "smoke-old",
            "selected_new_snapshot": "@current",
            "growth_directory_order": [
                {"path": path, "delta": delta} for path, delta in web_growth
            ],
            "screenshot": screenshot.name,
        },
    )


def main() -> int:
    parser = argparse.ArgumentParser(description="实跑扫描增长比较 CLI 与 Playwright smoke")
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--fixture-root", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    arguments = parser.parse_args()
    binary = arguments.binary.resolve()
    output = arguments.output.resolve()
    fixture_root = arguments.fixture_root.resolve()
    if not binary.is_file():
        parser.error(f"未找到 Spacehound 可执行文件：{binary}")
    output.mkdir(parents=True, exist_ok=True)
    (output / "cli").mkdir(parents=True, exist_ok=True)
    evidence = Evidence(output, fixture_root, binary)

    try:
        run_smoke(evidence)
    except Exception as error:
        evidence.write("failed", str(error))
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    evidence.write("passed")
    print("PASS: CLI 扫描、快照、比较及增长排序断言通过。")
    print("PASS: 硬链接按唯一 inode 统计；删除仅记录为路径变化。")
    print(f"PASS: Playwright 截图：{output / 'growth-comparison.png'}")
    print(f"PASS: 比较报告：{output / 'comparison-report.json'}")
    print(f"PASS: 断言结果：{output / 'assertions.json'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
