#!/usr/bin/env python3
import argparse
import csv
import io
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path


class SmokeFailure(Exception):
    pass


class ChineseArgumentParser(argparse.ArgumentParser):
    def error(self, message: str) -> None:
        self.print_usage(sys.stderr)
        self.exit(2, f"{self.prog}: 参数错误，请检查命令行选项。\n")


def require(condition: bool, message: str) -> None:
    if not condition:
        raise SmokeFailure(message)


def run_cli(
    binary: Path,
    arguments: list[str],
    stage: str,
    environment: dict[str, str],
    logs: Path,
    expect_success: bool = True,
) -> subprocess.CompletedProcess:
    result = subprocess.run(
        [str(binary), *arguments],
        env=environment,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=60,
    )
    log_name = stage.lower().replace(" ", "-")
    (logs / f"{log_name}.stdout.log").write_text(result.stdout, encoding="utf-8")
    (logs / f"{log_name}.stderr.log").write_text(result.stderr, encoding="utf-8")
    if expect_success:
        require(result.returncode == 0, f"{stage}失败（退出码 {result.returncode}）")
    else:
        require(result.returncode != 0, f"{stage}意外成功")
    return result


def saved_snapshot_path(stdout: str) -> Path:
    lines = stdout.splitlines()
    prefix = "快照已保存："
    require(bool(lines) and lines[0].startswith(prefix), "快照保存结果无效")
    return Path(lines[0][len(prefix) :])


def redact_value(value, root: Path):
    if isinstance(value, str):
        return value.replace(str(root), "<scan-root>")
    if isinstance(value, list):
        return [redact_value(item, root) for item in value]
    if isinstance(value, dict):
        return {key: redact_value(item, root) for key, item in value.items()}
    return value


def redact_text(text: str, paths: list[tuple[Path, str]]) -> str:
    for path, replacement in sorted(paths, key=lambda item: len(str(item[0])), reverse=True):
        text = text.replace(str(path), replacement)
    return text


def make_file(path: Path, size: int) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.touch()
    os.truncate(path, size)


def create_fixture(root: Path) -> dict[str, Path]:
    root.mkdir()
    files = {
        "expanded": root / "expanded" / "item.bin",
        "shrunk": root / "shrunk" / "item.bin",
        "removed": root / "removed" / "item.bin",
        "stable": root / "stable" / "item.bin",
        "added": root / "added" / "nested" / "item.bin",
    }
    for name, size in (("expanded", 3), ("shrunk", 11), ("removed", 7), ("stable", 17)):
        make_file(files[name], size)
    return files


def verify_cli(
    binary: Path,
    root: Path,
    files: dict[str, Path],
    environment: dict[str, str],
    logs: Path,
    output: Path,
    checks: list[str],
) -> None:
    def cli(arguments: list[str], stage: str, expect_success: bool = True):
        return run_cli(binary, arguments, stage, environment, logs, expect_success)

    baseline = cli(["snapshot", str(root), "--name", "before"], "baseline snapshot")
    baseline_path = saved_snapshot_path(baseline.stdout)

    make_file(files["expanded"], 8)
    make_file(files["shrunk"], 5)
    files["removed"].unlink()
    files["removed"].parent.rmdir()
    make_file(files["added"], 257)
    cli(["snapshot", str(root), "--name", "after"], "current snapshot")
    checks.append("named snapshots from the real CLI")

    table_result = cli(
        ["compare", "before", "after", "--root", str(root)], "表格比较"
    )
    table = table_result.stdout
    require(
        "扫描目录净变化：+249 B" in table
        and "当前总占用 287 B" in table
        and "之前总占用 38 B" in table,
        "表格总量与夹具预期不符",
    )
    require(
        "按文件逻辑大小统计" in table and "物理磁盘分配空间" in table,
        "表格缺少逻辑大小免责声明",
    )
    require(
        "“消失”表示相对基线，当前扫描未发现该路径，不代表物理空间已释放。" in table,
        "表格缺少消失状态免责声明",
    )
    table_rows = {
        path: next((line for line in table.splitlines() if path in line), "")
        for path in (
            "added/nested/item.bin",
            "removed/item.bin",
            "shrunk/item.bin",
            "expanded/item.bin",
        )
    }
    require(
        "新增" in table_rows["added/nested/item.bin"]
        and "257" in table_rows["added/nested/item.bin"]
        and "消失" in table_rows["removed/item.bin"]
        and "7" in table_rows["removed/item.bin"]
        and "—" in table_rows["removed/item.bin"]
        and "-7" in table_rows["removed/item.bin"]
        and "大小变化" in table_rows["shrunk/item.bin"]
        and all(size in table_rows["shrunk/item.bin"] for size in ("11", "5", "-6"))
        and "大小变化" in table_rows["expanded/item.bin"]
        and all(size in table_rows["expanded/item.bin"] for size in ("3", "8", "+5")),
        "表格文件变化与夹具预期不符",
    )
    checks.append("table totals, logical-size disclaimers, and file changes")

    json_result = cli(
        ["compare", "before", "after", "--root", str(root), "--format", "json"],
        "JSON comparison",
    )
    report = json.loads(json_result.stdout)
    require(
        (report["old_total_bytes"], report["current_total_bytes"], report["total_delta"])
        == (38, 287, 249),
        "JSON 总量与夹具预期不符",
    )
    require(not report["incomplete_directories"], "JSON 报告不完整")

    changes = {}
    for change in report["file_changes"]:
        relative = Path(change["path"]).relative_to(root).as_posix()
        changes[relative] = (
            change["type"],
            change["previous_size"],
            change["current_size"],
            change["delta"],
        )
    expected_changes = {
        "added/nested/item.bin": ("新增", None, 257, 257),
        "removed/item.bin": ("消失", 7, None, -7),
        "shrunk/item.bin": ("大小变化", 11, 5, -6),
        "expanded/item.bin": ("大小变化", 3, 8, 5),
    }
    require(changes == expected_changes, "JSON 文件变化与夹具预期不符")
    require("stable/item.bin" not in changes, "未变化文件出现在 JSON 变化中")
    (output / "comparison-report.json").write_text(
        json.dumps(redact_value(report, root), ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    checks.append("JSON totals and added, missing, expanded, shrunk, and unchanged files")

    csv_result = cli(
        ["compare", "before", "after", "--root", str(root), "--format", "csv"],
        "CSV comparison",
    )
    rows = list(csv.reader(io.StringIO(csv_result.stdout, newline="")))
    require(
        bool(rows)
        and rows[0] == ["变化类型", "路径", "之前大小字节", "当前大小字节", "变化字节"],
        "CSV 表头不符",
    )
    csv_changes = {}
    for row in rows[1:]:
        relative = Path(row[1]).relative_to(root).as_posix()
        csv_changes[relative] = tuple(row[index] for index in (0, 2, 3, 4))
    expected_csv_changes = {
        "added/nested/item.bin": ("新增", "", "257", "257"),
        "removed/item.bin": ("消失", "7", "", "-7"),
        "shrunk/item.bin": ("大小变化", "11", "5", "-6"),
        "expanded/item.bin": ("大小变化", "3", "8", "5"),
    }
    require(csv_changes == expected_csv_changes, "CSV 行与夹具预期不符")
    with (output / "comparison.csv").open("w", encoding="utf-8", newline="") as stream:
        csv.writer(stream).writerows(redact_value(rows, root))
    checks.append("CSV totals and file classifications agree with JSON")

    other_root = root.parent / "other-fixture"
    other_root.mkdir()
    make_file(other_root / "item.bin", 1)
    other = cli(["snapshot", str(other_root), "--name", "other"], "other root snapshot")
    mismatch = cli(
        ["compare", str(baseline_path), str(saved_snapshot_path(other.stdout)), "--format", "json"],
        "different root comparison",
        expect_success=False,
    )
    require(
        "两个快照对应的扫描根目录范围不同" in mismatch.stderr,
        "未按预期拒绝不同扫描根目录",
    )
    require(not mismatch.stdout.strip(), "不同根目录比较仍输出了报告")
    checks.append("different scan roots are rejected")


def available_address() -> tuple[str, int]:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    return f"127.0.0.1:{port}", port


def wait_for_server(process: subprocess.Popen, port: int) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise SmokeFailure("网页服务器在就绪前退出")
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    raise SmokeFailure("网页服务器未能就绪")


@contextmanager
def temporary_browser_environment(environment: dict[str, str]):
    keys = ("TMPDIR", "TMP", "TEMP")
    previous = {key: os.environ.get(key) for key in keys}
    previous_directory = Path.cwd()
    previous_tempdir = tempfile.tempdir
    browser_environment = environment.copy()
    browser_environment.update({key: "." for key in keys})
    try:
        os.chdir(environment["TMPDIR"])
        os.environ.update({key: "." for key in keys})
        tempfile.tempdir = "."
        yield browser_environment
    finally:
        tempfile.tempdir = previous_tempdir
        os.chdir(previous_directory)
        for key, value in previous.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value


def chromium_executable(playwright) -> Path:
    expected = Path(playwright.chromium.executable_path)
    if expected.is_file():
        return expected
    cache_roots = {expected.parent.parent.parent, Path.home() / ".cache" / "ms-playwright"}
    for cache in sorted(cache_roots):
        for candidate in sorted(cache.glob("chromium-*/*/chrome"), reverse=True):
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return candidate
    raise SmokeFailure("现有浏览器缓存中未安装 Playwright Chromium")


def verify_location_link(page, link, minimum_depth: int = 1) -> None:
    require(link.count() == 1, "浏览器路径展开链接缺失")
    target_id = link.get_attribute("data-target")
    require(bool(target_id), "浏览器路径展开目标缺失")
    closed = page.evaluate(
        """targetId => {
            const target = document.getElementById(targetId);
            if (!target) return false;
            for (let detail = target.closest('details'); detail;
                 detail = detail.parentElement?.closest('details')) detail.open = false;
            return true;
        }""",
        target_id,
    )
    require(closed, "浏览器路径展开目标不存在")
    link.click()
    expanded = page.evaluate(
        """targetId => {
            const target = document.getElementById(targetId);
            let depth = 0;
            for (let detail = target.closest('details'); detail;
                 detail = detail.parentElement?.closest('details')) {
                if (!detail.open) return 0;
                depth += 1;
            }
            return window.location.hash === '#' + targetId ? depth : 0;
        }""",
        target_id,
    )
    require(expanded >= minimum_depth, "浏览器路径展开未打开所有祖先目录")


def redacted_screenshot(locator, root: Path, screenshot: Path) -> None:
    locator.evaluate(
        """(element, rootPath) => {
            const originals = [];
            const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
            while (walker.nextNode()) {
                const node = walker.currentNode;
                if (node.textContent.includes(rootPath)) {
                    originals.push([node, node.textContent]);
                    node.textContent = node.textContent.split(rootPath).join('<scan-root>');
                }
            }
            element.__smokeOriginalText = originals;
        }""",
        str(root),
    )
    try:
        screenshot.parent.mkdir(parents=True, exist_ok=True)
        locator.screenshot(path=str(screenshot), animations="disabled")
        require(screenshot.is_file() and screenshot.stat().st_size > 0, "截图生成失败")
    finally:
        locator.evaluate(
            """element => {
                for (const [node, text] of element.__smokeOriginalText) node.textContent = text;
                delete element.__smokeOriginalText;
            }"""
        )


def verify_browser(
    binary: Path,
    root: Path,
    screenshots: Path,
    environment: dict[str, str],
    web_log,
    checks: list[str],
) -> None:
    try:
        from playwright.sync_api import sync_playwright
    except ImportError:
        raise SmokeFailure("浏览器验证需要安装 Python Playwright") from None

    stage = "启动网页服务"
    address, port = available_address()
    process = subprocess.Popen(
        [str(binary), "web", str(root), "--bind", address],
        env=environment,
        stdout=web_log,
        stderr=subprocess.STDOUT,
    )
    try:
        stage = "等待网页服务就绪"
        wait_for_server(process, port)
        with temporary_browser_environment(environment) as browser_environment, sync_playwright() as playwright:
            stage = "启动 Chromium"
            browser = playwright.chromium.launch(
                headless=True,
                executable_path=str(chromium_executable(playwright)),
                env=browser_environment,
            )
            try:
                page = browser.new_page(viewport={"width": 1440, "height": 1000})
                page_errors = []
                console_errors = []
                http_errors = []
                page.on("pageerror", lambda error: page_errors.append(str(error)))
                page.on(
                    "console",
                    lambda message: console_errors.append(message.text)
                    if message.type == "error"
                    else None,
                )
                page.on(
                    "response",
                    lambda response: http_errors.append(response.status)
                    if response.status >= 500
                    else None,
                )

                stage = "打开网页结果页"
                page.goto(f"http://{address}/", wait_until="domcontentloaded")
                page.locator("#snapshot-old").select_option("before")
                page.locator("#snapshot-new").select_option("after")
                stage = "选择快照并比较"
                with page.expect_navigation(wait_until="domcontentloaded"):
                    page.get_by_role("button", name="比较快照").click()

                results = page.locator("#growth-results")
                results.wait_for()
                stage = "检查增长目录和排序"
                growth_table = page.locator(
                    "#growth-results .change-grid > section:first-child "
                    ".growth-directory-table"
                )
                require(growth_table.count() == 1, "增长目录表格缺失")
                deltas = [
                    int(growth_table.locator("tbody tr").nth(index).get_attribute("data-delta"))
                    for index in range(growth_table.locator("tbody tr").count())
                ]
                require(deltas == [257, 5], "浏览器增长结果不符")
                checks.append("Chromium snapshot selection and growth directory results")

                added_files = results.locator("h3").filter(has_text="新增大文件").locator(
                    "xpath=following-sibling::table[1]"
                )
                disappeared_files = results.locator("h3").filter(
                    has_text="相对基线消失的文件"
                ).locator("xpath=following-sibling::table[1]")
                resized_files = results.locator("h3").filter(
                    has_text="大小发生变化的文件"
                ).locator("xpath=following-sibling::table[1]")
                require(
                    added_files.locator("tbody tr").count() == 1
                    and "added/nested/item.bin" in added_files.inner_text()
                    and "257 B" in added_files.inner_text(),
                    "浏览器新增文件结果不符",
                )
                require(
                    disappeared_files.locator("tbody tr").count() == 1
                    and "removed/item.bin" in disappeared_files.inner_text()
                    and "7 B" in disappeared_files.inner_text()
                    and "—" in disappeared_files.inner_text(),
                    "浏览器消失文件结果不符",
                )
                resized_rows = resized_files.locator("tbody tr")
                resized_text = [
                    resized_rows.nth(index).inner_text()
                    for index in range(resized_rows.count())
                ]
                require(
                    len(resized_text) == 2
                    and any(
                        "expanded/item.bin" in row and "3 B" in row and "8 B" in row
                        for row in resized_text
                    )
                    and any(
                        "shrunk/item.bin" in row and "11 B" in row and "5 B" in row
                        for row in resized_text
                    ),
                    "浏览器文件大小变化结果不符",
                )
                checks.append("Chromium added, disappeared, expanded, and shrunk file results")

                sort_button = growth_table.locator("button.sort-by-delta")
                sort_button.click()
                ascending = [
                    int(growth_table.locator("tbody tr").nth(index).get_attribute("data-delta"))
                    for index in range(growth_table.locator("tbody tr").count())
                ]
                require(
                    growth_table.get_attribute("data-order") == "asc" and ascending == [5, 257],
                    "浏览器升序结果不符",
                )
                sort_button.click()
                descending = [
                    int(growth_table.locator("tbody tr").nth(index).get_attribute("data-delta"))
                    for index in range(growth_table.locator("tbody tr").count())
                ]
                require(
                    growth_table.get_attribute("data-order") == "desc"
                    and descending == [257, 5],
                    "浏览器降序结果不符",
                )
                checks.append("Chromium ascending and descending delta sorting")

                stage = "检查路径展开并保存增长截图"
                verify_location_link(page, growth_table.locator("a.location-link").first)
                redacted_screenshot(results, root, screenshots / "growth-comparison.png")

                first_detail = results.get_by_role("link", name="变化详情").first
                require(first_detail.count() == 1, "增长详情链接缺失")
                stage = "打开增长目录详情"
                with page.expect_navigation(wait_until="domcontentloaded"):
                    first_detail.click()
                require(page.get_by_text("目录变化详情").count() == 1, "详情页未打开")
                detail = page.locator("details.contribution-detail")
                stage = "检查嵌套路径展开"
                verify_location_link(page, detail.locator("a.location-link").first, minimum_depth=2)
                checks.append("Chromium path links expand the target and every ancestor")
                stage = "检查嵌套目录变化"
                with page.expect_navigation(wait_until="domcontentloaded"):
                    detail.get_by_role("link", name="展开变化").first.click()
                require(
                    page.locator("details.contribution-detail tbody tr").count() == 1,
                    "嵌套目录详情不符",
                )
                redacted_screenshot(
                    page.locator("details.contribution-detail"),
                    root,
                    screenshots / "growth-detail.png",
                )
                checks.append("Chromium directory details and nested change navigation")

                stage = "返回增长结果并打开消失目录历史详情"
                with page.expect_navigation(wait_until="domcontentloaded"):
                    page.get_by_role("link", name="返回增长结果").click()
                shrinking_table = page.locator(
                    "#growth-results .change-grid > section:nth-child(2) "
                    ".growth-directory-table"
                )
                removed_row = shrinking_table.locator("tbody tr").filter(has_text="removed")
                require(removed_row.count() == 1, "消失目录结果行缺失")
                historical_detail = removed_row.get_by_role("link").filter(has_text="历史详情")
                if historical_detail.count() != 1:
                    diagnostic = {
                        "页面地址": page.url,
                        "缩减目录行": [
                            {
                                "内容": row.inner_text(),
                                "链接": row.locator("a").evaluate_all(
                                    "links => links.map(link => ({text: link.innerText, href: link.getAttribute('href')}))"
                                ),
                            }
                            for row in shrinking_table.locator("tbody tr").all()
                        ],
                    }
                    details = redact_text(
                        json.dumps(diagnostic, ensure_ascii=False),
                        [(root, "<SCAN_ROOT>"), (Path.home(), "<HOME>")],
                    )
                    raise SmokeFailure(f"消失目录历史详情链接缺失：{details}")
                with page.expect_navigation(wait_until="domcontentloaded"):
                    historical_detail.click()
                history_detail = page.locator("details.contribution-detail")
                require(
                    history_detail.get_by_text("目录变化详情").count() == 1
                    and history_detail.locator("tbody tr").count() == 1
                    and "removed/item.bin" in history_detail.locator("tbody tr").inner_text()
                    and "消失" in history_detail.locator("tbody tr").inner_text()
                    and "7 B" in history_detail.locator("tbody tr").inner_text(),
                    "消失目录历史详情未显示基线文件信息",
                )
                redacted_screenshot(
                    history_detail, root, screenshots / "growth-missing-history.png"
                )
                checks.append("Chromium historical details for a disappeared directory")
                stage = "检查浏览器运行时错误"
                if page_errors or console_errors or http_errors:
                    details = json.dumps(
                        {
                            "页面异常": page_errors,
                            "控制台错误": console_errors,
                            "HTTP 5xx": http_errors,
                        },
                        ensure_ascii=False,
                    )
                    details = redact_text(
                        details,
                        [(root, "<SCAN_ROOT>"), (Path.home(), "<HOME>")],
                    )
                    raise SmokeFailure(f"浏览器报告运行时错误：{details}")
                checks.append("no page errors, console errors, or HTTP server errors")
            finally:
                browser.close()
    except SmokeFailure:
        raise
    except Exception as error:
        raise SmokeFailure(f"浏览器“{stage}”失败（{type(error).__name__}）") from error
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def run_smoke(workspace: Path, binary: Path | None, output: Path, evidence: dict) -> None:
    with tempfile.TemporaryDirectory(prefix="spacehound-growth-comparison-") as temporary:
        scratch = Path(temporary).resolve()
        temp_root = scratch / "tmp"
        target_dir = scratch / "cargo-target"
        logs = scratch / "logs"
        screenshots = scratch / "screenshots"
        temp_root.mkdir()
        logs.mkdir()
        environment = os.environ.copy()
        for key in ("TMPDIR", "TMP", "TEMP"):
            environment[key] = str(temp_root)
        environment["CARGO_TARGET_DIR"] = str(target_dir)

        if binary is None:
            with (logs / "cargo-build.log").open("wb") as build_log:
                build = subprocess.run(
                    ["cargo", "build", "--release", "--locked", "--bin", "spacehound"],
                    cwd=workspace,
                    env=environment,
                    stdout=build_log,
                    stderr=subprocess.STDOUT,
                    timeout=600,
                )
            require(build.returncode == 0, f"release build failed (exit {build.returncode})")
            binary_name = "spacehound.exe" if os.name == "nt" else "spacehound"
            binary = target_dir / "release" / binary_name
            require(binary.is_file(), "release binary was not produced")
            evidence["binary"] = "isolated release build from current source"
        else:
            binary = binary.resolve()
            require(binary.is_file(), "the supplied binary does not exist")
            evidence["binary"] = "supplied binary"
        evidence["checks"].append("real Spacehound executable")

        fixture_root = scratch / "fixture"
        files = create_fixture(fixture_root)
        verify_cli(binary, fixture_root, files, environment, logs, output, evidence["checks"])
        try:
            with (logs / "web-server.log").open("wb") as web_log:
                verify_browser(
                    binary, fixture_root, screenshots, environment, web_log, evidence["checks"]
                )
        finally:
            log_path = logs / "web-server.log"
            if log_path.exists():
                sanitized_log = redact_text(
                    log_path.read_text(encoding="utf-8", errors="replace"),
                    [
                        (workspace.resolve(), "<REPOSITORY_ROOT>"),
                        (scratch, "<TEMP_ROOT>"),
                        (fixture_root, "<SCAN_ROOT>"),
                        (binary.resolve(), "<SPACEHOUND_BINARY>"),
                        (Path.home(), "<HOME>"),
                    ],
                )
                sanitized_log = re.sub(
                    r"http://127\.0\.0\.1:\d+", "http://<local-address>", sanitized_log
                )
                (output / "web-server.log").write_text(sanitized_log, encoding="utf-8")
            for screenshot in sorted(screenshots.glob("*.png")):
                shutil.copyfile(screenshot, output / screenshot.name)


def main() -> int:
    workspace = Path(__file__).resolve().parents[1]
    parser = ChineseArgumentParser(description="验证 Spacehound 命令行和 Chromium 快照比较")
    parser.add_argument(
        "--binary", type=Path, help="使用此可执行文件，跳过隔离的 release 构建"
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=workspace / "artifacts" / "scan-growth-comparison",
        help="保存脱敏比较报告、断言结果和截图的目录",
    )
    arguments = parser.parse_args()
    evidence = {
        "status": "running",
        "fixture": {"before_bytes": 38, "after_bytes": 287, "delta_bytes": 249},
        "checks": [],
    }
    failure = None
    try:
        arguments.output.mkdir(parents=True, exist_ok=True)
        run_smoke(workspace, arguments.binary, arguments.output, evidence)
    except SmokeFailure as error:
        failure = str(error)
    except Exception as error:
        failure = redact_text(
            f"{type(error).__name__}: {error}",
            [
                (workspace.resolve(), "<REPOSITORY_ROOT>"),
                (arguments.output.resolve(), "<EVIDENCE_ROOT>"),
                (Path.home(), "<HOME>"),
            ],
        )

    evidence["status"] = "failed" if failure else "passed"
    if failure:
        evidence["failure"] = failure
    try:
        (arguments.output / "assertions.json").write_text(
            json.dumps(evidence, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
    except OSError:
        print("失败：无法保存脱敏验证材料。", file=sys.stderr)
        return 1
    if failure:
        print(f"失败：{failure}", file=sys.stderr)
        return 1

    print(
        "通过：已验证真实命令行表格/JSON/CSV、根目录校验、Chromium 快照界面、排序、"
        "路径展开、嵌套及消失目录历史详情；脱敏材料已保存，临时原始材料已清理。"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
