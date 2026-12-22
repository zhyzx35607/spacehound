#!/usr/bin/env python3
"""实跑当前扫描 CLI 和网页入口，并保留核对证据。"""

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
FIXTURES = {
    "根 文件.txt": b"root-ok",
    "中文 资料/中文 数据.bin": bytes(range(31)),
    "中文 资料/二级 子目录/深层 文件.bin": b"d" * 257,
}
DIRECTORY_SIZES = {
    "": 295,
    "中文 资料": 288,
    "中文 资料/二级 子目录": 257,
    "空 目录": 0,
}


def save_command(path: Path, command: list[str], result: subprocess.CompletedProcess[str]) -> None:
    path.write_text(
        "命令：" + " ".join(command) + "\n"
        + f"退出码：{result.returncode}\n"
        + "--- stdout ---\n"
        + result.stdout
        + "\n--- stderr ---\n"
        + result.stderr,
        encoding="utf-8",
    )


def run(command: list[str], output_path: Path) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    save_command(output_path, command, result)
    if result.returncode != 0:
        raise RuntimeError(
            f"命令退出码为 {result.returncode}，详见 {output_path}\n"
            f"标准输出：\n{result.stdout}\n标准错误：\n{result.stderr}"
        )
    return result


def evidence_directory() -> Path:
    configured = os.environ.get("SPACEHOUND_SMOKE_OUTPUT")
    if configured:
        output = Path(configured).expanduser().resolve()
        output.mkdir(parents=True, exist_ok=True)
        return output
    parent = Path(os.environ.get("RUNNER_TEMP", tempfile.gettempdir())).expanduser()
    parent.mkdir(parents=True, exist_ok=True)
    return Path(tempfile.mkdtemp(prefix="spacehound-current-scan-recovery-", dir=parent))


def build_binary(evidence: Path) -> Path:
    metadata_result = run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        evidence / "cargo-metadata.log",
    )
    target_directory = Path(json.loads(metadata_result.stdout)["target_directory"])
    build_result = run(
        ["cargo", "build", "--release", "--locked", "--bin", "spacehound"],
        evidence / "cargo-build.log",
    )
    print(build_result.stdout + build_result.stderr, end="", flush=True)
    binary = target_directory / "release" / ("spacehound.exe" if os.name == "nt" else "spacehound")
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"release 可执行文件不存在或不可执行：{binary}")
    return binary


def create_fixtures(temporary_root: Path) -> tuple[Path, dict[Path, bytes]]:
    root = temporary_root / "扫描 样例"
    (root / "中文 资料" / "二级 子目录").mkdir(parents=True)
    (root / "空 目录").mkdir()
    contents: dict[Path, bytes] = {}
    for relative_path, content in FIXTURES.items():
        path = root / relative_path
        path.write_bytes(content)
        contents[path] = content
    return root.resolve(), contents


def verify_cli(binary: Path, root: Path, evidence: Path) -> None:
    command = [str(binary), "scan", "--path", str(root), "--files"]
    result = run(command, evidence / "cli-scan.log")
    print("真实 CLI 命令：" + " ".join(command), flush=True)
    print(result.stdout, end="", flush=True)

    expected_lines = {
        f"Spacehound 扫描结果：{root}",
        "总占用 295 B · 3 个文件 · 4 个目录",
        "目录占用排行：",
        "空目录：",
        f"  {root / '空 目录'}",
    }
    for relative_path, size in DIRECTORY_SIZES.items():
        directory = root if not relative_path else root / relative_path
        expected_lines.add(f"  {f'{size} B':>10}  {directory}")
    for relative_path, content in FIXTURES.items():
        expected_lines.add(f"  {f'{len(content)} B':>10}  {root / relative_path}")
    missing = expected_lines - set(result.stdout.splitlines())
    if missing:
        raise AssertionError(f"CLI 输出缺少预期行：{sorted(missing)!r}\n{result.stdout}")


def available_address() -> tuple[str, int]:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    return f"127.0.0.1:{port}", port


def wait_for_web(process: subprocess.Popen[bytes], port: int, log_path: Path) -> str:
    base_url = f"http://127.0.0.1:{port}"
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if process.poll() is not None:
            details = log_path.read_text(encoding="utf-8", errors="replace")
            raise RuntimeError(f"网页进程提前退出（{process.returncode}）：\n{details}")
        try:
            with urllib.request.urlopen(base_url + "/", timeout=2) as response:
                if response.status == 200:
                    return base_url
        except (urllib.error.URLError, TimeoutError, OSError):
            time.sleep(0.1)
    raise TimeoutError(
        "网页未能在 20 秒内响应；服务日志：\n"
        + log_path.read_text(encoding="utf-8", errors="replace")
    )


def stop_web(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def verify_web(binary: Path, root: Path, evidence: Path) -> None:
    try:
        from playwright.sync_api import sync_playwright
    except ImportError as error:
        raise RuntimeError("缺少 Playwright；请按 CI 配置安装 Python Playwright") from error

    address, port = available_address()
    log_path = evidence / "web-server.log"
    command = [str(binary), "web", str(root), "--bind", address]
    with log_path.open("wb") as web_log:
        process = subprocess.Popen(
            command,
            cwd=REPOSITORY_ROOT,
            stdout=web_log,
            stderr=subprocess.STDOUT,
        )
        try:
            base_url = wait_for_web(process, port, log_path)
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(headless=True)
                page = browser.new_page(viewport={"width": 1440, "height": 1100})
                page_errors: list[str] = []
                console_errors: list[str] = []
                server_errors: list[str] = []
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
                        f"HTTP {response.status}: {response.url}"
                    )
                    if response.status >= 500
                    else None,
                )
                try:
                    response = page.goto(base_url + "/", wait_until="domcontentloaded")
                    if response is None or response.status != 200:
                        raise AssertionError(
                            f"工作台首页响应异常：{None if response is None else response.status}"
                        )

                    cards = page.locator(".card")
                    card_values = {
                        cards.nth(index).locator("span").inner_text().strip(): cards
                        .nth(index)
                        .locator("strong")
                        .inner_text()
                        .strip()
                        for index in range(cards.count())
                    }
                    if card_values.get("扫描文件") != "3":
                        raise AssertionError(f"网页文件数不匹配：{card_values!r}")
                    if card_values.get("目录总占用") != "295 B":
                        raise AssertionError(f"网页逻辑总占用不匹配：{card_values!r}")

                    rows = page.locator(".large-row")
                    actual_files = [
                        (
                            rows.nth(index).locator(".large-select").get_attribute("value") or "",
                            int(rows.nth(index).get_attribute("data-logical-size") or "-1"),
                        )
                        for index in range(rows.count())
                    ]
                    expected_files = [
                        (str(root / relative_path), len(content))
                        for relative_path, content in FIXTURES.items()
                    ]
                    if sorted(actual_files) != sorted(expected_files):
                        raise AssertionError(
                            f"网页文件路径或逻辑大小不匹配：{actual_files!r}，预期 {expected_files!r}"
                        )

                    screenshot_path = evidence / "scan-results.png"
                    page.screenshot(path=str(screenshot_path), full_page=True)
                    if page_errors or console_errors or server_errors:
                        raise AssertionError(
                            f"网页运行错误：pageerror={page_errors!r}，"
                            f"console.error={console_errors!r}，HTTP 5xx={server_errors!r}"
                        )
                    print(f"网页核对通过：3 个文件、逻辑总占用 295 B；截图：{screenshot_path}")
                finally:
                    browser.close()
        finally:
            stop_web(process)


def main() -> None:
    evidence = evidence_directory()
    print(f"验证证据目录：{evidence}", flush=True)
    temporary_parent = os.environ.get("TMPDIR")
    with tempfile.TemporaryDirectory(
        prefix="spacehound-current-scan-fixture-", dir=temporary_parent
    ) as temporary_directory:
        fixture_root = Path(temporary_directory).resolve()
        root, _ = create_fixtures(fixture_root)
        binary = build_binary(evidence)
        verify_cli(binary, root, evidence)
        verify_web(binary, root, evidence)
    print("通过：临时目录扫描的 CLI 和网页文件列表、逻辑占用结果一致。")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, ImportError, KeyError, OSError, RuntimeError, TimeoutError, TypeError, ValueError) as error:
        print(f"失败：{error}", file=sys.stderr)
        raise SystemExit(1)
