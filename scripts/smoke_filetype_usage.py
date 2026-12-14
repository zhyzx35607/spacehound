#!/usr/bin/env python3
import csv
import io
import re
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
EXPECTED_EXTENSIONS = [
    (".mp4", 2, 50, 47.17),
    (".bin", 1, 26, 24.53),
    (".png", 1, 15, 14.15),
    (".txt", 1, 10, 9.43),
    ("[无扩展名]", 1, 5, 4.72),
]


def run_cli(*args: str) -> str:
    result = subprocess.run(
        ["cargo", "run", "--locked", "--quiet", "--", *args],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    return result.stdout


def available_address() -> tuple[str, int]:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return "127.0.0.1", listener.getsockname()[1]


def wait_for_server(process: subprocess.Popen, address: tuple[str, int]) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"web server exited with {process.returncode}")
        try:
            with socket.create_connection(address, timeout=0.2):
                return
        except OSError:
            time.sleep(0.05)
    raise TimeoutError("web server did not start")


def extension_rows(output: str) -> list[tuple[str, int, int, float]]:
    rows = []
    for line in output.splitlines():
        match = re.match(
            r"^\s*(\S+)\s+(\d+)\s+.+?\(\s*(\d+) B\)\s+([\d.]+)%$",
            line,
        )
        if match:
            extension, files, size, percent = match.groups()
            rows.append((extension, int(files), int(size), float(percent)))
    return rows


def category_totals(output: str) -> dict[str, tuple[int, int, float]]:
    totals = {}
    for line in output.splitlines():
        match = re.match(
            r"^(视频|图片|音频|压缩包|其他)：(\d+) 个文件，.+?（(\d+) 字节），占 ([\d.]+)%$",
            line,
        )
        if match:
            category, files, size, percent = match.groups()
            totals[category] = (int(files), int(size), float(percent))
    return totals


def visible_rows(page) -> list[tuple[str, int, int, float]]:
    return page.locator("#file-type-usage tbody tr[data-type-extension]").evaluate_all(
        "rows => rows.map(row => [row.dataset.typeExtension, Number(row.dataset.files), Number(row.dataset.bytes), Number(row.dataset.percent)])"
    )


def verify_cli(root: Path) -> None:
    output = run_cli("types", str(root))
    assert "扫描到 6 个文件，总占用 106 B（106 字节）" in output, output
    expected = [(extension, files, size, percent) for extension, files, size, percent in EXPECTED_EXTENSIONS]
    assert extension_rows(output) == expected, output
    assert category_totals(output) == {
        "视频": (2, 50, 47.17),
        "图片": (1, 15, 14.15),
        "其他": (3, 41, 38.68),
    }, output
    print("[通过] CLI 分组、文件数、106 B 总量、占比与降序排序")


def verify_browser(root: Path) -> None:
    host, port = available_address()
    address = (host, port)
    process = subprocess.Popen(
        [
            "cargo",
            "run",
            "--locked",
            "--quiet",
            "--",
            "web",
            str(root),
            "--bind",
            f"{host}:{port}",
        ],
        cwd=REPOSITORY_ROOT,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        wait_for_server(process, address)
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(headless=True)
            page = browser.new_page(accept_downloads=True)
            page.goto(f"http://{host}:{port}/", wait_until="domcontentloaded")
            assert page.locator('[data-type-filtered-files="6"]').count() == 1
            assert page.locator('[data-type-filtered-bytes="106"]').count() == 1
            assert visible_rows(page) == EXPECTED_EXTENSIONS

            page.locator("#type-path").fill("nested/video")
            page.locator("#type-min-size").fill("0")
            page.get_by_role("button", name="筛选").click()
            assert page.locator('[data-type-filtered-files="2"]').count() == 1
            assert page.locator('[data-type-filtered-bytes="50"]').count() == 1
            assert visible_rows(page) == [(".mp4", 2, 50, 100.0)]
            print("[通过] 浏览器路径筛选（嵌套目录）")

            page.locator("#type-path").fill("")
            page.locator("#type-min-size").fill("25")
            page.get_by_role("button", name="筛选").click()
            assert page.locator('[data-type-filtered-files="3"]').count() == 1
            assert page.locator('[data-type-filtered-bytes="76"]').count() == 1
            assert visible_rows(page) == [
                (".mp4", 2, 50, 65.79),
                (".bin", 1, 26, 34.21),
            ]
            print("[通过] 浏览器最小文件大小筛选")

            page.locator("#type-path").fill("nested/video")
            page.locator("#type-min-size").fill("25")
            page.get_by_role("button", name="筛选").click()
            current_rows = visible_rows(page)
            assert page.locator('[data-type-filtered-files="1"]').count() == 1
            assert page.locator('[data-type-filtered-bytes="30"]').count() == 1
            assert current_rows == [(".mp4", 1, 30, 100.0)]

            with page.expect_download() as download_info:
                page.get_by_role("link", name="下载当前结果 CSV").click()
            download = download_info.value
            assert download.suggested_filename == "spacehound-types.csv"
            csv_text = Path(download.path()).read_text(encoding="utf-8-sig")
            records = list(csv.DictReader(io.StringIO(csv_text)))
            assert len(records) == len(current_rows) == 1
            record = records[0]
            assert (
                record["扩展名"],
                int(record["文件数"]),
                int(record["占用字节"]),
                float(record["占比"]),
            ) == current_rows[0]
            print("[通过] 浏览器组合筛选与下载 CSV 和当前结果一致")
            browser.close()
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="spacehound-filetype-smoke-") as directory:
        root = Path(directory)
        (root / "nested" / "video").mkdir(parents=True)
        (root / "nested" / "images").mkdir(parents=True)
        (root / "nested" / "docs").mkdir(parents=True)
        files = {
            root / "nested" / "video" / "large.MP4": 30,
            root / "nested" / "video" / "small.mp4": 20,
            root / "nested" / "images" / "picture.png": 15,
            root / "nested" / "docs" / "notes.txt": 10,
            root / "nested" / "docs" / "bundle.bin": 26,
            root / "no-extension": 5,
        }
        for path, size in files.items():
            path.write_bytes(b"x" * size)
        verify_cli(root)
        verify_browser(root)
    print("文件类型占用冒烟检查全部通过。")


if __name__ == "__main__":
    main()
