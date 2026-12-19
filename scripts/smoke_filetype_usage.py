#!/usr/bin/env python3
import csv
import argparse
import hashlib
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
    (".mp4", 3, 70, 55.56),
    (".zip", 1, 26, 20.63),
    (".png", 1, 15, 11.90),
    (".txt", 1, 10, 7.94),
    ("[无扩展名]", 1, 5, 3.97),
]
EXPECTED_CATEGORIES = [
    ("视频", 3, 70, 55.56),
    ("压缩包", 1, 26, 20.63),
    ("图片", 1, 15, 11.90),
    ("其他", 2, 15, 11.90),
    ("音频", 0, 0, 0.0),
]
INCOMPLETE_SCAN_MARKERS = ("未能完整读取", "扫描可能不完整", "结果可能不完整")


def run_cli(*args: str) -> str:
    result = subprocess.run(
        ["cargo", "run", "--locked", "--quiet", "--", *args],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    output = result.stdout + result.stderr
    for marker in INCOMPLETE_SCAN_MARKERS:
        assert marker not in output, output
    return output


def source_manifest(files: dict[str, Path]) -> dict[Path, tuple[int, int, int, int, str]]:
    manifest = {}
    for path in files.values():
        stat = path.stat()
        assert path.is_file(), f"fixture file is missing: {path}"
        manifest[path] = (
            stat.st_size,
            stat.st_mtime_ns,
            stat.st_mode & 0o7777,
            stat.st_ino,
            hashlib.sha256(path.read_bytes()).hexdigest(),
        )
    assert set(manifest) == set(files.values()), manifest
    return manifest


def assert_source_manifest(
    files: dict[str, Path], expected: dict[Path, tuple[int, int, int, int, str]], phase: str
) -> None:
    current = source_manifest(files)
    assert set(current) == set(expected), f"{phase} changed the fixture file set"
    for path, metadata in expected.items():
        assert current[path] == metadata, (
            f"{phase} changed fixture metadata for {path}: "
            f"expected {metadata!r}, got {current[path]!r}"
        )


def available_address() -> tuple[str, int]:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return "127.0.0.1", listener.getsockname()[1]


def wait_for_server(process: subprocess.Popen, address: tuple[str, int], log) -> None:
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        if process.poll() is not None:
            log.seek(0)
            raise RuntimeError(
                f"web server exited with {process.returncode}: {log.read()}"
            )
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


def category_totals(output: str) -> list[tuple[str, int, int, float]]:
    totals = []
    for line in output.splitlines():
        match = re.match(
            r"^(视频|图片|音频|压缩包|其他)：(\d+) 个文件，.+?（(\d+) 字节），占 ([\d.]+)%$",
            line,
        )
        if match:
            category, files, size, percent = match.groups()
            totals.append((category, int(files), int(size), float(percent)))
    return totals


def extension_file_rows(output: str) -> list[tuple[str, int]]:
    rows = []
    for line in output.splitlines():
        match = re.match(
            r"^\s*\d+(?:\.\d+)? (?:B|KiB|MiB|GiB|TiB)（(\d+) 字节）\s{2}(.+)$",
            line,
        )
        if match:
            size, path = match.groups()
            rows.append((path, int(size)))
    return rows


def visible_rows(page) -> list[tuple[str, int, int, float]]:
    rows = page.locator(
        "#file-type-usage tbody tr[data-type-extension]"
    ).evaluate_all(
        "rows => rows.map(row => [row.dataset.typeExtension, Number(row.dataset.files), Number(row.dataset.bytes), Number(row.dataset.percent)])"
    )
    return [tuple(row) for row in rows]


def filtered_totals(page) -> tuple[int, int]:
    files = page.locator("[data-type-filtered-files]").get_attribute(
        "data-type-filtered-files"
    )
    size = page.locator("[data-type-filtered-bytes]").get_attribute(
        "data-type-filtered-bytes"
    )
    return int(files), int(size)


def submit_type_filter(page, path: str, min_size: int, extension: str = "") -> None:
    page.locator("#type-path").fill(path)
    page.locator("#type-min-size").fill(str(min_size))
    page.locator("#type-extension").fill(extension)
    with page.expect_navigation(wait_until="domcontentloaded"):
        page.get_by_role("button", name="筛选", exact=True).click()


def verify_cli(root: Path, files: dict[str, Path]) -> list[tuple[str, int]]:
    output = run_cli("types", str(root))
    assert str(root) in output, output
    assert (
        "扫描到 7 个文件，总占用 126 B（126 字节）；按扩展名占用从高到低排序。"
        in output
    ), output
    assert extension_rows(output) == EXPECTED_EXTENSIONS, output
    assert category_totals(output) == EXPECTED_CATEGORIES, output

    file_output = run_cli("types", str(root), "--files")
    assert str(root) in file_output, file_output
    for path in files.values():
        assert str(path) in file_output, file_output
    expected_files = [
        (files["largest"], 30),
        (files["tie_b"], 20),
        (files["tie_a"], 20),
        (files["bundle"], 26),
        (files["image"], 15),
        (files["text"], 10),
        (files["extensionless"], 5),
    ]
    cli_file_rows = extension_file_rows(file_output)
    assert cli_file_rows == [
        (str(path), size) for path, size in expected_files
    ], file_output
    assert "[无扩展名]" in file_output, file_output
    extensionless_output = run_cli(
        "types", str(root), "--extension", "[无扩展名]"
    )
    assert (
        "扫描到 7 个文件，总占用 126 B（126 字节）；按扩展名占用从高到低排序。"
        in extensionless_output
    ), extensionless_output
    assert extension_rows(extensionless_output) == [EXPECTED_EXTENSIONS[-1]], (
        extensionless_output
    )
    assert extension_file_rows(extensionless_output) == [
        (str(files["extensionless"]), 5)
    ], extensionless_output

    extension_filter_output = run_cli("types", str(root), "--extension", ".MP4")
    assert extension_rows(extension_filter_output) == [EXPECTED_EXTENSIONS[0]], (
        extension_filter_output
    )
    assert extension_file_rows(extension_filter_output) == [
        (str(files["largest"]), 30),
        (str(files["tie_b"]), 20),
        (str(files["tie_a"]), 20),
    ], extension_filter_output

    sorted_output = run_cli("types", str(root), "--sort", "extension")
    assert "扫描到 7 个文件，总占用 126 B（126 字节）；按扩展名排序。" in sorted_output, (
        sorted_output
    )
    assert [row[0] for row in extension_rows(sorted_output)] == [
        ".mp4",
        ".png",
        ".txt",
        ".zip",
        "[无扩展名]",
    ], sorted_output

    limited_output = run_cli("types", str(root), "--limit", "2")
    assert extension_rows(limited_output) == EXPECTED_EXTENSIONS[:2], limited_output
    assert "扫描到 7 个文件，总占用 126 B（126 字节）；按扩展名占用从高到低排序。" in (
        limited_output
    ), limited_output

    zero_limit_output = run_cli("types", str(root), "--limit", "0")
    assert extension_rows(zero_limit_output) == [], zero_limit_output
    assert "排行上限为 0：没有输出扩展名排行。" in zero_limit_output, zero_limit_output
    print("[通过] CLI 中文路径、大小写扩展合并、分类汇总及降序/路径次序")
    return cli_file_rows


def verify_browser(
    root: Path,
    scratch: Path,
    screenshot_path: Path,
    cli_file_rows: list[tuple[str, int]],
) -> None:
    host, port = available_address()
    address = (host, port)
    server_log_path = scratch / "web-server.log"
    browser_errors = {"pageerror": [], "console.error": [], "http_5xx": []}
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
        stdout=server_log_path.open("w+", encoding="utf-8"),
        stderr=subprocess.STDOUT,
    )
    added_file = root / "媒体" / "扫描后新增.MP4"
    try:
        with server_log_path.open("r+", encoding="utf-8") as server_log:
            wait_for_server(process, address, server_log)
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(headless=True)
            page = browser.new_page(accept_downloads=True)
            requests = []
            page.on("request", lambda request: requests.append(request.url))
            page.on("pageerror", lambda error: browser_errors["pageerror"].append(str(error)))
            page.on(
                "console",
                lambda message: browser_errors["console.error"].append(message.text)
                if message.type == "error"
                else None,
            )
            page.on(
                "response",
                lambda response: browser_errors["http_5xx"].append(
                    f"{response.status} {response.url}"
                )
                if 500 <= response.status < 600
                else None,
            )

            response = page.goto(
                f"http://{host}:{port}/", wait_until="domcontentloaded"
            )
            assert response is not None and response.status == 200
            assert filtered_totals(page) == (7, 126)
            initial_rows = visible_rows(page)
            assert initial_rows == EXPECTED_EXTENSIONS, initial_rows
            requests_after_load = len(requests)
            added_file.write_bytes(b"x" * 99)
            assert filtered_totals(page) == (7, 126)
            assert visible_rows(page) == initial_rows
            assert len(requests) == requests_after_load, requests

            video_category = page.locator('.type-category[data-category="视频"]')
            assert video_category.count() == 1
            video_category.locator(":scope > summary").click()
            assert video_category.evaluate("element => element.open")
            video_files = video_category.locator("table.type-file-table").first
            file_rows = [
                tuple(row)
                for row in video_files.locator(
                    "tbody tr.type-file-row"
                ).evaluate_all(
                    "rows => rows.map(row => [Number(row.dataset.size), row.querySelector('.path').innerText])"
                )
            ]
            cli_video_rows = [
                (size, path)
                for path, size in cli_file_rows
                if Path(path).suffix.lower() == ".mp4"
            ]
            assert file_rows == cli_video_rows, (file_rows, cli_video_rows)
            assert file_rows[0][0] == 30, file_rows
            assert all("扫描后新增.MP4" not in path for _, path in file_rows)
            assert len(requests) == requests_after_load, requests

            directory_link = video_category.locator(
                ".type-directory-table .location-link"
            ).first
            tree_target_id = directory_link.get_attribute("data-target")
            assert tree_target_id
            directory_link.click()
            tree_target = page.locator(f'[id="{tree_target_id}"]')
            assert tree_target.evaluate("element => element.open")
            assert len(requests) == requests_after_load, requests
            video_files.locator(".type-file-row .location-link").evaluate_all(
                "(links, root) => links.forEach(link => { link.textContent = link.textContent.replace(root, '<临时目录>'); })",
                str(root),
            )
            video_category.screenshot(path=str(screenshot_path))
            assert screenshot_path.is_file() and screenshot_path.stat().st_size > 0
            added_file.unlink()
            assert not added_file.exists()
            print("[通过] 网页类型展开、最大文件/同尺寸路径排序及展开截图")

            submit_type_filter(page, "媒体/乙", 0)
            assert filtered_totals(page) == (1, 20)
            assert visible_rows(page) == [(".mp4", 1, 20, 100.0)]

            submit_type_filter(page, "", 25)
            assert filtered_totals(page) == (2, 56)
            assert visible_rows(page) == [
                (".mp4", 1, 30, 53.57),
                (".zip", 1, 26, 46.43),
            ]

            submit_type_filter(page, "", 20)
            assert filtered_totals(page) == (4, 96)
            assert visible_rows(page) == [
                (".mp4", 3, 70, 72.92),
                (".zip", 1, 26, 27.08),
            ]

            submit_type_filter(page, "", 21)
            assert filtered_totals(page) == (2, 56)
            assert visible_rows(page) == [
                (".mp4", 1, 30, 53.57),
                (".zip", 1, 26, 46.43),
            ]

            submit_type_filter(page, "媒体", 20)
            current_rows = visible_rows(page)
            assert filtered_totals(page) == (3, 70)
            assert current_rows == [(".mp4", 3, 70, 100.0)]
            with page.expect_download() as files_download_info:
                page.locator("#file-type-usage").get_by_role(
                    "link", name="下载文件清单 CSV", exact=True
                ).click()
            files_download = files_download_info.value
            assert files_download.suggested_filename == "spacehound-type-files.csv"
            files_text = Path(files_download.path()).read_text(encoding="utf-8-sig")
            file_records = list(csv.DictReader(io.StringIO(files_text)))
            assert [record["统计行"] for record in file_records] == [
                "汇总",
                "文件",
                "文件",
                "文件",
            ]
            assert {record["扩展名"] for record in file_records} == {".mp4"}
            assert {record["文件路径"] for record in file_records[1:]} == {
                str(root / "媒体" / "最大.MP4"),
                str(root / "媒体" / "甲" / "同尺寸.mp4"),
                str(root / "媒体" / "乙" / "同尺寸.mp4"),
            }
            with page.expect_download() as download_info:
                page.locator("#file-type-usage").get_by_role(
                    "link", name="下载当前结果 CSV", exact=True
                ).click()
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
                float(record["占比"].removesuffix("%")),
            ) == current_rows[0]
            print("[通过] 网页路径/大小组合筛选与汇总 CSV")

            submit_type_filter(page, "", 0, ".MP4")
            assert filtered_totals(page) == (3, 70)
            assert visible_rows(page) == [(".mp4", 3, 70, 100.0)]
            assert page.locator("#type-extension").input_value() == ".mp4"
            with page.expect_download() as extension_download_info:
                page.locator("#file-type-usage").get_by_role(
                    "link", name="下载当前结果 CSV", exact=True
                ).click()
            extension_download = extension_download_info.value
            extension_rows_csv = list(
                csv.DictReader(
                    io.StringIO(
                        Path(extension_download.path()).read_text(encoding="utf-8-sig")
                    )
                )
            )
            assert len(extension_rows_csv) == 1
            assert extension_rows_csv[0]["扩展名"] == ".mp4"
            assert extension_rows_csv[0]["文件数"] == "3"
            assert extension_rows_csv[0]["占用字节"] == "70"
            print("[通过] 网页扩展名筛选、大小写归一与汇总 CSV")

            submit_type_filter(page, "", 0, "[无扩展名]")
            assert filtered_totals(page) == (1, 5)
            assert visible_rows(page) == [("[无扩展名]", 1, 5, 100.0)]
            with page.expect_download() as extensionless_download_info:
                page.locator("#file-type-usage").get_by_role(
                    "link", name="下载文件清单 CSV", exact=True
                ).click()
            extensionless_download = extensionless_download_info.value
            extensionless_records = list(
                csv.DictReader(
                    io.StringIO(
                        Path(extensionless_download.path()).read_text(
                            encoding="utf-8-sig"
                        )
                    )
                )
            )
            assert [record["统计行"] for record in extensionless_records] == [
                "汇总",
                "文件",
            ]
            assert all(record["扩展名"] == "[无扩展名]" for record in extensionless_records)
            assert extensionless_records[1]["文件路径"] == str(root / "无扩展名")
            print("[通过] 无扩展名筛选、可读分类与文件清单 CSV")

            submit_type_filter(page, "", 0, ".missing")
            assert filtered_totals(page) == (0, 0)
            assert visible_rows(page) == []
            assert "没有符合筛选条件的文件。" in page.locator(
                "#file-type-usage"
            ).inner_text()

            submit_type_filter(page, "不存在的路径", 0)
            assert filtered_totals(page) == (0, 0)
            assert visible_rows(page) == []
            assert "没有符合筛选条件的文件。" in page.locator(
                "#file-type-usage"
            ).inner_text()
            print("[通过] 网页空筛选结果")

            browser.close()

        assert not browser_errors["pageerror"], browser_errors
        assert not browser_errors["console.error"], browser_errors
        assert not browser_errors["http_5xx"], browser_errors
        print("[通过] 浏览器零 pageerror、console.error 与 HTTP 5xx")
    finally:
        if added_file.exists():
            added_file.unlink()
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def create_fixture(root: Path) -> dict[str, Path]:
    directories = [
        root / "媒体" / "甲",
        root / "媒体" / "乙",
        root / "图片",
        root / "文档",
    ]
    for directory in directories:
        directory.mkdir(parents=True)
    files = {
        "largest": root / "媒体" / "最大.MP4",
        "tie_a": root / "媒体" / "甲" / "同尺寸.mp4",
        "tie_b": root / "媒体" / "乙" / "同尺寸.mp4",
        "image": root / "图片" / "旅行.png",
        "text": root / "文档" / "说明.txt",
        "bundle": root / "文档" / "压缩包.zip",
        "extensionless": root / "无扩展名",
    }
    sizes = {
        "largest": 30,
        "tie_a": 20,
        "tie_b": 20,
        "image": 15,
        "text": 10,
        "bundle": 26,
        "extensionless": 5,
    }
    for name, path in files.items():
        path.write_bytes(b"x" * sizes[name])
    return files


def verify_link_accounting(scratch: Path) -> None:
    root = scratch / "链接统计样例"
    original = root / "数据.TXT"
    hard_link = root / "链接" / "数据副本.txt"
    symbolic_link = root / "符号链接.txt"
    hard_link.parent.mkdir(parents=True)
    original.write_bytes(b"hard-link-content!")
    hard_link.hardlink_to(original)
    symbolic_link.symlink_to(original)

    output = run_cli("types", str(root))
    assert "扫描到 2 个文件，总占用 36 B（36 字节）" in output, output
    assert extension_rows(output) == [(".txt", 2, 36, 100.0)], output
    file_output = run_cli("types", str(root), "--files")
    assert extension_file_rows(file_output) == [
        (str(original), 18),
        (str(hard_link), 18),
    ], file_output
    assert str(symbolic_link) not in file_output, file_output
    print("[通过] 硬链接按路径计入、符号链接不跟随")


def verify_large_file_listing(scratch: Path) -> None:
    root = scratch / "大文件清单样例"
    root.mkdir()
    largest = root / "中文最大.bin"
    content = bytes(index % 251 for index in range(1537))
    largest.write_bytes(content)

    output = run_cli("types", str(root))
    assert "扫描到 1 个文件，总占用 1.5 KiB（1537 字节）" in output, output
    assert extension_rows(output) == [(".bin", 1, 1537, 100.0)], output

    file_output = run_cli("types", str(root), "--files")
    assert extension_file_rows(file_output) == [(str(largest), 1537)], file_output
    assert largest.read_bytes() == content
    print("[通过] KiB 文件的精确字节数与中文最大文件清单")


def verify_fixture_contents(
    files: dict[str, Path], original_contents: dict[Path, bytes]
) -> None:
    for path in files.values():
        assert path.is_file(), f"fixture file is missing: {path}"
        assert path.read_bytes() == original_contents[path], (
            f"fixture contents changed: {path}"
        )
    print("[通过] CLI 与网页扫描后所有样例文件内容保持不变")


def main() -> None:
    parser = argparse.ArgumentParser(description="真实扫描并核对文件类型占用 CLI 与网页结果。")
    parser.add_argument(
        "--截图",
        type=Path,
        help="另存网页展开截图；默认截图随临时目录清理",
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="spacehound-filetype-smoke-") as directory:
        scratch = Path(directory)
        root = scratch / "中文扫描 样例"
        root.mkdir()
        files = create_fixture(root)
        original_contents = {path: path.read_bytes() for path in files.values()}
        original_manifest = source_manifest(files)
        assert_source_manifest(files, original_manifest, "初始 fixture")
        cli_file_rows = verify_cli(root, files)
        assert_source_manifest(files, original_manifest, "CLI 扫描")
        verify_large_file_listing(scratch)
        verify_link_accounting(scratch)
        screenshot_path = (args.截图 or scratch / "filetype-usage-expanded.png").resolve()
        screenshot_path.parent.mkdir(parents=True, exist_ok=True)
        try:
            verify_browser(root, scratch, screenshot_path, cli_file_rows)
        finally:
            assert_source_manifest(files, original_manifest, "浏览器扫描")
        verify_fixture_contents(files, original_contents)
        assert_source_manifest(files, original_manifest, "最终 fixture")
    print("文件类型占用冒烟检查全部通过。")


if __name__ == "__main__":
    main()
