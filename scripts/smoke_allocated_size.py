#!/usr/bin/env python3
import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright


GIB = 1024**3
MIB = 1024**2
REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def format_bytes(size: int) -> str:
    units = ("B", "KiB", "MiB", "GiB", "TiB")
    value = float(size)
    unit = 0
    while value >= 1024 and unit < len(units) - 1:
        value /= 1024
        unit += 1
    return f"{size} B" if unit == 0 else f"{value:.1f} {units[unit]}"


def sanitize(text: str, fixture_root: Path) -> str:
    text = text.replace(str(fixture_root), "<scan-root>")
    return text.replace(str(fixture_root.parent), "<temporary>")


def run_checked(arguments: list[str], fixture_root: Path) -> str:
    result = subprocess.run(arguments, capture_output=True, text=True)
    if result.returncode:
        details = sanitize((result.stderr or result.stdout).strip(), fixture_root)
        raise RuntimeError(
            f"命令执行失败（退出码 {result.returncode}）：{arguments[0]}\n{details}"
        )
    return result.stdout


def stat_file(path: Path, root: Path) -> dict[str, int | str]:
    output = run_checked(
        ["stat", "--format=%s\t%b\t%B\t%i\t%h\t%d", "--", str(path)], root
    )
    logical_size, block_count, block_size, inode, hard_links, device = map(
        int, output.strip().split("\t")
    )
    return {
        "path": path.relative_to(root).as_posix(),
        "logical_size_bytes": logical_size,
        "allocated_size_bytes": block_count * block_size,
        "inode": inode,
        "device": device,
        "hard_links": hard_links,
    }


def available_port() -> int:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def wait_for_server(
    process: subprocess.Popen, port: int, fixture_root: Path, log
) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            log.seek(0)
            details = sanitize(log.read(), fixture_root)
            raise RuntimeError(
                f"内嵌网页服务器已退出（退出码 {process.returncode}）：{details}"
            )
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    process.terminate()
    raise TimeoutError("内嵌网页服务器未能在 30 秒内启动")


def create_fixture(root: Path) -> dict[str, Path]:
    root.mkdir()
    sparse = root / "z-sparse-1GiB.bin"
    sparse.touch()
    with sparse.open("r+b") as file:
        file.truncate(GIB)

    ordinary = root / "a-ordinary-8MiB.bin"
    with ordinary.open("wb") as file:
        block = b"spacehound-allocated-size-smoke\n" * 32768
        remaining = 8 * MIB
        while remaining:
            chunk = block[:remaining]
            file.write(chunk)
            remaining -= len(chunk)

    hard_link = root / "b-ordinary-hardlink-8MiB.bin"
    os.link(ordinary, hard_link)
    return {"sparse": sparse, "ordinary": ordinary, "hard_link": hard_link}


def relative_cli_path(path_text: str, fixture_root: Path) -> str:
    path = Path(path_text)
    try:
        return path.resolve().relative_to(fixture_root.resolve()).as_posix()
    except ValueError:
        raise AssertionError("CLI 返回了扫描目录之外的路径") from None


def parse_cli_rows(output: str, fixture_root: Path, mode: str) -> list[tuple[str, ...]]:
    rows = []
    for line in output.splitlines():
        columns = re.split(r"\s{2,}", line.strip(), maxsplit=3)
        expected_column_count = 3 if mode == "size" else 4
        if len(columns) != expected_column_count:
            continue
        try:
            relative_path = relative_cli_path(columns[-1], fixture_root)
        except (AssertionError, OSError):
            continue
        if mode == "size":
            display_size, file_type, _ = columns
            rows.append((display_size, file_type, relative_path))
        else:
            logical_size, allocated_size, file_type, _ = columns
            rows.append((logical_size, allocated_size, file_type, relative_path))
    return rows


def cli_expected_rows(entries: list[dict], mode: str) -> list[tuple[str, ...]]:
    key = "logical_size_bytes" if mode == "size" else "allocated_size_bytes"
    ordered = sorted(entries, key=lambda entry: (-entry[key], entry["path"]))
    if mode == "size":
        return [
            (format_bytes(entry["logical_size_bytes"]), ".bin", entry["path"])
            for entry in ordered
        ]
    return [
        (
            format_bytes(entry["logical_size_bytes"]),
            format_bytes(entry["allocated_size_bytes"]),
            ".bin",
            entry["path"],
        )
        for entry in ordered
    ]


def verify_cli(binary: Path, fixture_root: Path, entries: list[dict], mode: str):
    output = run_checked(
        [str(binary), "large-files", str(fixture_root), "--sort-by", mode],
        fixture_root,
    )
    heading = "按大小从大到小" if mode == "size" else "按实际分配空间从大到小"
    if heading not in output:
        raise AssertionError(f"CLI 未报告 {mode!r} 排序")
    actual = parse_cli_rows(output, fixture_root, mode)
    expected = cli_expected_rows(entries, mode)
    if actual != expected:
        raise AssertionError(f"CLI 的 {mode} 排序结果与 GNU stat 不一致：{actual!r}")
    return actual


def verify_scan_directory_totals(
    binary: Path, fixture_root: Path, entries: list[dict]
) -> tuple[int, int]:
    output = run_checked([str(binary), "scan", str(fixture_root)], fixture_root)
    logical_total = sum(entry["logical_size_bytes"] for entry in entries)
    expected_summary = f"总占用 {format_bytes(logical_total)} · {len(entries)} 个文件 ·"
    if expected_summary not in output:
        raise AssertionError(
            "CLI 扫描目录逻辑总量与 GNU stat 不一致："
            f"预期包含 {expected_summary!r}，实际输出为 {output!r}"
        )

    inode_allocations = {
        (entry["device"], entry["inode"]): entry["allocated_size_bytes"]
        for entry in entries
    }
    unique_allocated_total = sum(inode_allocations.values())
    expected_allocated_row = "  {:>10}  {}".format(
        format_bytes(unique_allocated_total), fixture_root
    )
    if "目录实际分配空间排行" not in output or expected_allocated_row not in output:
        raise AssertionError(
            "CLI 扫描目录唯一 inode 实际分配总量与 GNU stat 不一致："
            f"预期包含 {expected_allocated_row!r}，实际输出为 {output!r}"
        )
    return logical_total, unique_allocated_total


def verify_web_rows(page, entries: list[dict], cli_rows: list[tuple[str, ...]], mode: str):
    rows = page.locator(".large-row")
    cli_by_path = {row[-1]: row for row in cli_rows}
    expected = sorted(
        entries,
        key=lambda entry: (
            -entry["logical_size_bytes"]
            if mode == "size"
            else -entry["allocated_size_bytes"],
            entry["path"],
        ),
    )
    if rows.count() != len(expected):
        raise AssertionError(f"网页表格含 {rows.count()} 行，预期为 {len(expected)} 行")

    displayed_paths = []
    for index, entry in enumerate(expected):
        row = rows.nth(index)
        name = row.locator("td:nth-child(2)").inner_text().strip()
        if name != Path(entry["path"]).name:
            raise AssertionError(f"网页的 {mode} 排序顺序与 CLI 和 GNU stat 不一致")
        displayed_paths.append(entry["path"])
        logical = int(row.get_attribute("data-logical-size"))
        allocated_text = row.get_attribute("data-allocated-size")
        allocated = int(allocated_text) if allocated_text else None
        if logical != entry["logical_size_bytes"]:
            raise AssertionError(f"网页中的逻辑大小与 GNU stat 不一致：{entry['path']}")
        if allocated != entry["allocated_size_bytes"]:
            raise AssertionError(f"网页中的实际分配空间与 GNU stat 不一致：{entry['path']}")
        cli_row = cli_by_path[entry["path"]]
        expected_display = (
            format_bytes(logical)
            if mode == "size"
            else format_bytes(allocated)
        )
        size_cell = row.locator(".large-size-value")
        if expected_display not in size_cell.inner_text():
            raise AssertionError(f"网页显示的 {mode} 数值不正确：{entry['path']}")
        cli_value = cli_row[0] if mode == "size" else cli_row[1]
        if cli_value != expected_display:
            raise AssertionError(f"CLI 与网页的 {mode} 数值不一致：{entry['path']}")
    return displayed_paths


def fail_on_browser_errors(
    page_errors: list, console_errors: list, http_errors: list, fixture_root: Path
):
    if page_errors or console_errors or http_errors:
        raise AssertionError(
            "浏览器错误："
            f"页面异常={[sanitize(error, fixture_root) for error in page_errors]!r}，"
            f"控制台错误={[sanitize(error, fixture_root) for error in console_errors]!r}，"
            f"HTTP 5xx={[sanitize(error, fixture_root) for error in http_errors]!r}"
        )


def display_path(path: Path) -> str:
    try:
        return path.resolve().relative_to(REPOSITORY_ROOT).as_posix()
    except ValueError:
        return path.name


def main() -> None:
    parser = argparse.ArgumentParser(
        description="在 Linux 上验证实际分配空间排序和内嵌网页界面"
    )
    default_target = Path(os.environ.get("CARGO_TARGET_DIR") or "target")
    if not default_target.is_absolute():
        default_target = REPOSITORY_ROOT / default_target
    parser.add_argument(
        "--binary",
        type=Path,
        default=default_target / "release" / "spacehound",
        help="已构建的 release 可执行文件路径",
    )
    parser.add_argument(
        "--before-screenshot",
        type=Path,
        help="逻辑大小视图截图路径",
    )
    parser.add_argument(
        "--after-screenshot",
        type=Path,
        help="实际分配空间视图截图路径",
    )
    parser.add_argument(
        "--screenshot",
        type=Path,
        help="兼容旧用法：实际分配空间截图路径；逻辑大小截图写入同目录的 *-before 文件",
    )
    parser.add_argument(
        "--evidence-json",
        type=Path,
        help="验证通过后写入脱敏摘要的 JSON 路径（默认与实际分配空间截图同目录）",
    )
    args = parser.parse_args()

    if args.screenshot is not None and args.after_screenshot is not None:
        parser.error("--screenshot 与 --after-screenshot 不能同时指定")

    default_before = REPOSITORY_ROOT / "evidence" / "allocated-size-before.png"
    default_after = REPOSITORY_ROOT / "evidence" / "allocated-size-after.png"
    after_screenshot = args.screenshot or args.after_screenshot or default_after
    if args.before_screenshot is not None:
        before_screenshot = args.before_screenshot
    elif args.screenshot is not None or args.after_screenshot is not None:
        before_screenshot = after_screenshot.with_name(
            f"{after_screenshot.stem}-before{after_screenshot.suffix}"
        )
    else:
        before_screenshot = default_before
    evidence_json = args.evidence_json or after_screenshot.with_name(
        f"{after_screenshot.stem}-evidence.json"
    )

    if not sys.platform.startswith("linux"):
        parser.error("需要 Linux、GNU stat 和已安装的 Playwright Chromium")
    binary = args.binary.resolve()
    if not binary.is_file():
        parser.error("未找到 release 可执行文件；请先构建，或传入 --binary")
    if shutil.which("stat") is None:
        parser.error("未找到 GNU stat")
    stat_version = subprocess.run(
        ["stat", "--version"], capture_output=True, text=True, check=True
    ).stdout
    if "GNU coreutils" not in stat_version:
        parser.error("需要 coreutils 提供的 GNU stat")

    before_screenshot = before_screenshot.resolve()
    after_screenshot = after_screenshot.resolve()
    evidence_json = evidence_json.resolve()
    output_paths = {before_screenshot, after_screenshot, evidence_json}
    if len(output_paths) != 3:
        parser.error("两张截图和证据 JSON 的输出路径必须互不相同")
    if binary in output_paths:
        parser.error("截图或证据 JSON 的输出路径不能覆盖 release 可执行文件")
    before_screenshot.parent.mkdir(parents=True, exist_ok=True)
    after_screenshot.parent.mkdir(parents=True, exist_ok=True)
    evidence_json.parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="spacehound-allocated-size-") as temp_dir:
        fixture_root = Path(temp_dir) / "scan"
        files = create_fixture(fixture_root)
        entries = [stat_file(path, fixture_root) for path in files.values()]
        expected_by_path = {entry["path"]: entry for entry in entries}
        sparse = expected_by_path["z-sparse-1GiB.bin"]
        ordinary = expected_by_path["a-ordinary-8MiB.bin"]
        hard_link = expected_by_path["b-ordinary-hardlink-8MiB.bin"]

        if sparse["logical_size_bytes"] != GIB:
            raise AssertionError("稀疏测试文件的逻辑大小不是 1 GiB")
        if sparse["allocated_size_bytes"] >= GIB:
            raise AssertionError("文件系统未保留 1 GiB 稀疏测试文件")
        if ordinary["logical_size_bytes"] != 8 * MIB:
            raise AssertionError("普通测试文件的逻辑大小不是 8 MiB")
        if ordinary["allocated_size_bytes"] <= sparse["allocated_size_bytes"]:
            raise AssertionError("普通写入文件应比稀疏文件占用更多实际空间")
        if (
            ordinary["device"],
            ordinary["inode"],
            ordinary["hard_links"],
        ) != (
            hard_link["device"],
            hard_link["inode"],
            2,
        ):
            raise AssertionError("普通文件及其硬链接未共享一个双链接 inode")
        if ordinary["allocated_size_bytes"] != hard_link["allocated_size_bytes"]:
            raise AssertionError("硬链接别名报告的实际分配空间不同")

        inode_allocations = {}
        for entry in entries:
            identity = (entry["device"], entry["inode"])
            inode_allocations[identity] = entry["allocated_size_bytes"]
        unique_allocated_bytes = sum(inode_allocations.values())
        expected_unique_allocated_bytes = (
            sparse["allocated_size_bytes"] + ordinary["allocated_size_bytes"]
        )
        if unique_allocated_bytes != expected_unique_allocated_bytes:
            raise AssertionError("按唯一 inode 统计目录实际分配总量时重复计算了硬链接")
        if sum(entry["allocated_size_bytes"] for entry in entries) <= unique_allocated_bytes:
            raise AssertionError("硬链接测试未能体现重复计算的实际分配字节")

        logical_total_bytes, cli_unique_allocated_bytes = verify_scan_directory_totals(
            binary, fixture_root, entries
        )
        if cli_unique_allocated_bytes != unique_allocated_bytes:
            raise AssertionError("CLI 根目录实际分配总量未按唯一 inode 去重")
        logical_cli_rows = verify_cli(binary, fixture_root, entries, "size")
        allocated_cli_rows = verify_cli(binary, fixture_root, entries, "allocated")

        logical_web_paths = []
        allocated_web_paths = []
        address = f"127.0.0.1:{available_port()}"
        process = None
        with tempfile.TemporaryFile(mode="w+t") as log:
            try:
                process = subprocess.Popen(
                    [str(binary), "web", str(fixture_root), "--bind", address],
                    stdout=log,
                    stderr=log,
                )
                wait_for_server(
                    process, int(address.rsplit(":", 1)[1]), fixture_root, log
                )
                page_errors = []
                console_errors = []
                http_errors = []
                with sync_playwright() as playwright:
                    chromium_path = Path(playwright.chromium.executable_path)
                    if not chromium_path.is_file():
                        raise RuntimeError(
                            "未安装 Playwright Chromium；请在运行本脚本之外安装匹配版本的浏览器"
                        )
                    browser = playwright.chromium.launch(headless=True)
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
                    try:
                        page.goto(f"http://{address}/", wait_until="domcontentloaded")
                        page.get_by_role("heading", name="大文件筛选").wait_for()
                        mode_selector = page.locator("#large-size-mode")
                        if mode_selector.input_value() != "logical":
                            raise AssertionError("网页未以逻辑大小模式启动")
                        logical_web_paths = verify_web_rows(
                            page, entries, logical_cli_rows, "size"
                        )
                        if logical_web_paths[0] != "z-sparse-1GiB.bin":
                            raise AssertionError("逻辑大小视图未将稀疏文件排在首位")
                        page.add_style_tag(
                            content=(
                                ".large-table th:last-child,.large-table td:last-child"
                                "{display:none}"
                            )
                        )
                        section = page.get_by_role("heading", name="大文件筛选").locator(
                            "xpath=.."
                        )
                        section.screenshot(path=str(before_screenshot))

                        mode_selector.select_option("allocated")
                        page.wait_for_function(
                            "document.querySelector('#large-size-header').textContent === '实际占用'"
                        )
                        allocated_web_paths = verify_web_rows(
                            page, entries, allocated_cli_rows, "allocated"
                        )
                        if allocated_web_paths[0] != "a-ordinary-8MiB.bin":
                            raise AssertionError(
                                "实际分配空间视图未将普通写入文件排在首位"
                            )
                        section.screenshot(path=str(after_screenshot))

                        page.locator("style").last.evaluate("element => element.remove()")
                        ordinary_row = page.locator(".large-row").filter(
                            has_text=files["ordinary"].name
                        )
                        with page.expect_navigation(wait_until="domcontentloaded"):
                            ordinary_row.locator("a[href^='/hardlinks']").click()
                        detail = page.locator("body").inner_text()
                        if "系统链接数（可能包含扫描目录外的路径）：2" not in detail:
                            raise AssertionError("硬链接详情未报告两个系统链接")
                        if files["hard_link"].name not in detail:
                            raise AssertionError("硬链接详情未列出别名路径")
                        if f"（{ordinary['logical_size_bytes']} 字节）" not in detail:
                            raise AssertionError("硬链接详情的逻辑大小与 GNU stat 不一致")
                        if f"（{ordinary['allocated_size_bytes']} 字节）" not in detail:
                            raise AssertionError(
                                "硬链接详情的实际分配空间与 GNU stat 不一致"
                            )
                        fail_on_browser_errors(
                            page_errors, console_errors, http_errors, fixture_root
                        )
                    finally:
                        browser.close()
            finally:
                if process is not None and process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()

        summary = [
            {
                "path": entry["path"],
                "logical_size_bytes": entry["logical_size_bytes"],
                "allocated_size_bytes": entry["allocated_size_bytes"],
                "hard_links": entry["hard_links"],
            }
            for entry in sorted(entries, key=lambda entry: entry["path"])
        ]
        evidence = {
            "status": "passed",
            "checks": [
                "GNU stat 文件大小与分配空间",
                "CLI 逻辑大小及实际分配空间排序",
                "网页排序及显示数值",
                "硬链接详情与唯一 inode 空间统计",
            "CLI 扫描目录逻辑总量及唯一 inode 实际分配总量",
            ],
            "files": summary,
            "logical_directory_total_bytes": logical_total_bytes,
            "unique_inode_allocated_bytes": unique_allocated_bytes,
            "sort_order": {
                "logical_size": {
                    "cli": [row[-1] for row in logical_cli_rows],
                    "web": logical_web_paths,
                },
                "allocated_size": {
                    "cli": [row[-1] for row in allocated_cli_rows],
                    "web": allocated_web_paths,
                },
            },
            "screenshots": {
                "logical_size": display_path(before_screenshot),
                "allocated_size": display_path(after_screenshot),
            },
        }
        evidence_json.write_text(
            json.dumps(evidence, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        print("验证通过：GNU stat、release CLI 与内嵌网页中的数据一致。")
        print(json.dumps(summary, ensure_ascii=False, indent=2))
        print(f"目录逻辑总量：{logical_total_bytes} 字节")
        print(
            "测试目录按唯一 inode 统计的实际分配空间："
            f"{cli_unique_allocated_bytes} 字节"
        )
        print(f"逻辑大小视图截图：{display_path(before_screenshot)}")
        print(f"实际分配空间视图截图：{display_path(after_screenshot)}")
        print(f"脱敏验证摘要：{display_path(evidence_json)}")


if __name__ == "__main__":
    main()
