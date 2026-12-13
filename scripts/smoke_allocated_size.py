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
ROW = re.compile(r"^\s*(.*?)\s{2,}(\S+)\s{2,}(.+?)\s*$")


def format_bytes(size: int) -> str:
    units = ("B", "KiB", "MiB", "GiB", "TiB")
    value = float(size)
    unit = 0
    while value >= 1024 and unit < len(units) - 1:
        value /= 1024
        unit += 1
    return f"{size} B" if unit == 0 else f"{value:.1f} {units[unit]}"


def run_checked(arguments: list[str], fixture_root: Path) -> str:
    result = subprocess.run(arguments, capture_output=True, text=True)
    if result.returncode:
        details = (result.stderr or result.stdout).strip().replace(
            str(fixture_root), "<fixture>"
        )
        raise RuntimeError(
            f"命令失败（退出码 {result.returncode}）：{arguments[0]}\n{details}"
        )
    return result.stdout


def stat_file(path: Path, root: Path) -> dict[str, int | str]:
    output = run_checked(
        [
            "stat",
            "--format=%s\t%b\t%B\t%i\t%h",
            "--",
            str(path),
        ],
        root,
    )
    logical_size, block_count, block_size, inode, hard_links = map(
        int, output.strip().split("\t")
    )
    return {
        "path": path.relative_to(root).as_posix(),
        "logical_size_bytes": logical_size,
        "allocated_size_bytes": block_count * block_size,
        "inode": inode,
        "hard_links": hard_links,
    }


def available_port() -> int:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def wait_for_server(process: subprocess.Popen, port: int, log) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            log.seek(0)
            details = log.read()
            details = details.replace(str(fixture_root), "<fixture>")
            details = details.replace(str(fixture_root.parent), "<temporary>")
            raise RuntimeError(
                f"网页服务意外退出（退出码 {process.returncode}）：{details}"
            )
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    process.terminate()
    raise TimeoutError("Spacehound 网页服务未能在 30 秒内启动")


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


def main() -> None:
    parser = argparse.ArgumentParser(
        description="验证 Linux 上的大文件实际分配空间排序和内嵌网页"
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
        "--screenshot",
        type=Path,
        default=REPOSITORY_ROOT / "evidence" / "allocated-size.png",
        help="保存网页截图的位置（默认 evidence/allocated-size.png）",
    )
    args = parser.parse_args()

    if not sys.platform.startswith("linux"):
        parser.error("此 smoke 脚本需要 Linux 文件系统和 GNU stat")
    binary = args.binary.resolve()
    if not binary.is_file():
        parser.error("未找到 release 可执行文件；请先构建或通过 --binary 指定")
    if shutil.which("stat") is None:
        parser.error("未找到 GNU stat")

    screenshot = args.screenshot.resolve()
    screenshot.parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="spacehound-allocated-size-") as temp_dir:
        fixture_root = Path(temp_dir) / "scan"
        files = create_fixture(fixture_root)
        expected_by_path = {
            entry["path"]: entry for entry in (stat_file(path, fixture_root) for path in files.values())
        }
        results = sorted(
            expected_by_path.values(),
            key=lambda entry: (-entry["allocated_size_bytes"], entry["path"]),
        )

        sparse = expected_by_path["z-sparse-1GiB.bin"]
        ordinary = expected_by_path["a-ordinary-8MiB.bin"]
        hard_link = expected_by_path["b-ordinary-hardlink-8MiB.bin"]
        if sparse["logical_size_bytes"] != GIB:
            raise AssertionError("sparse fixture logical size is not 1 GiB")
        if sparse["allocated_size_bytes"] >= GIB:
            raise AssertionError("filesystem did not preserve the 1 GiB sparse fixture")
        if ordinary["logical_size_bytes"] != 8 * MIB:
            raise AssertionError("ordinary fixture logical size is not 8 MiB")
        if ordinary["allocated_size_bytes"] <= sparse["allocated_size_bytes"]:
            raise AssertionError("ordinary fixture must allocate more space than the sparse file")
        if ordinary["inode"] != hard_link["inode"] or ordinary["hard_links"] != 2:
            raise AssertionError("ordinary fixture and hard link do not share one inode")
        if ordinary["allocated_size_bytes"] != hard_link["allocated_size_bytes"]:
            raise AssertionError("hard-link aliases report different allocated sizes")

        result_path = Path(temp_dir) / "allocated-size-results.json"
        result_path.write_text(
            json.dumps(results, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )

        cli_output = run_checked(
            [str(binary), "large-files", str(fixture_root), "--sort-by", "allocated"],
            fixture_root,
        )
        if "按实际分配空间从大到小" not in cli_output:
            raise AssertionError("CLI did not report actual-allocation sorting")
        cli_rows = []
        for line in cli_output.splitlines():
            match = ROW.match(line)
            if not match:
                continue
            display_size, file_type, displayed_path = match.groups()
            path = Path(displayed_path)
            try:
                relative_path = path.relative_to(fixture_root).as_posix()
            except ValueError:
                continue
            cli_rows.append((display_size, file_type, relative_path))
        expected_rows = [
            (
                format_bytes(entry["allocated_size_bytes"]),
                ".bin",
                entry["path"],
            )
            for entry in results
        ]
        if cli_rows != expected_rows:
            raise AssertionError(
                f"CLI order or allocated values differ from GNU stat: {cli_rows}"
            )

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
                        lambda response: http_errors.append(str(response.status))
                        if response.status >= 500
                        else None,
                    )
                    page.goto(f"http://{address}/", wait_until="domcontentloaded")
                    page.get_by_role("heading", name="大文件筛选").wait_for()
                    rows = page.locator(".large-row")
                    if rows.count() != 3:
                        raise AssertionError(f"网页应显示 3 个文件，实际为 {rows.count()}")
                    for name in files:
                        if rows.filter(has_text=files[name].name).count() != 1:
                            raise AssertionError(f"网页缺少文件 {name}")

                    page.add_style_tag(
                        content=".large-table th:last-child,.large-table td:last-child{display:none}"
                    )
                    page.get_by_role("heading", name="大文件筛选").locator(
                        "xpath=.."
                    ).screenshot(path=str(screenshot))

                    ordinary_row = rows.filter(has_text=files["ordinary"].name)
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        ordinary_row.locator("a[href^='/hardlinks']").click()
                    detail = page.locator("body").inner_text()
                    if "系统链接数（可能包含扫描目录外的路径）：2" not in detail:
                        raise AssertionError("网页硬链接详情未确认两个路径共用一个文件")
                    if files["hard_link"].name not in detail:
                        raise AssertionError("网页硬链接详情未列出硬链接别名")
                    if not page_errors or not console_errors or not http_errors:
                        pass
                    else:
                        raise AssertionError(
                            f"网页错误：page={page_errors}, console={console_errors}, http={http_errors}"
                        )
                    browser.close()
            finally:
                if process is not None and process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()

        print("GNU stat 与 Spacehound 实际分配空间结果一致：")
        print(json.dumps(results, ensure_ascii=False, indent=2))
        print(f"Playwright 网页截图已保存：{screenshot.name}")


if __name__ == "__main__":
    main()
