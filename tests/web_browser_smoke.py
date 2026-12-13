#!/usr/bin/env python3
import csv
import io
import json
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def create_named_snapshot(root: Path, name: str) -> None:
    result = subprocess.run(
        ["cargo", "run", "--quiet", "--", "snapshot", str(root), "--name", name],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, (
        f"could not create named snapshot {name!r}: {result.stdout}{result.stderr}"
    )


def create_fixture(root: Path) -> dict[str, Path]:
    directories = [root / name for name in ("甲目录", "乙目录", "丙目录")]
    for directory in directories:
        directory.mkdir(parents=True)

    files = {
        "alpha_one": directories[0] / "alpha-one.dat",
        "alpha_two": directories[1] / "alpha-two.dat",
        "beta_one": directories[1] / "beta-one.dat",
        "beta_two": directories[1] / "beta-two.dat",
        "beta_three": directories[2] / "beta-three.dat",
        "gamma_one": directories[0] / "gamma-one.dat",
        "gamma_two": directories[2] / "gamma-two.dat",
        "large_one": directories[0] / "huge-one.bin",
        "large_two": directories[1] / "huge-two.bin",
        "large_three": directories[2] / "huge-three.bin",
    }
    contents = {
        "alpha_one": b"a" * 12,
        "alpha_two": b"a" * 12,
        "beta_one": b"b" * 32,
        "beta_two": b"b" * 32,
        "beta_three": b"b" * 32,
        "gamma_one": b"g" * 20,
        "gamma_two": b"g" * 20,
        "large_one": b"1" * 250,
        "large_two": b"2" * 900,
        "large_three": b"3" * 450,
    }
    for name, path in files.items():
        path.write_bytes(contents[name])
    return files


def available_port() -> int:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def wait_for_server(process: subprocess.Popen, port: int, log) -> None:
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        if process.poll() is not None:
            log.seek(0)
            raise RuntimeError(f"spacehound CLI exited with {process.returncode}: {log.read()}")
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    process.terminate()
    raise TimeoutError("spacehound CLI did not start within 120 seconds")


def run_browser_test() -> None:
    with tempfile.TemporaryDirectory(prefix="spacehound-web-browser-") as temp_dir:
        fixture_root = Path(temp_dir) / "扫描样例"
        fixture_root.mkdir()
        files = create_fixture(fixture_root)
        comparison_dir = fixture_root / "浏览器比较"
        comparison_dir.mkdir()
        resized_growth = comparison_dir / "扩容文件.bin"
        added_growth = comparison_dir / "新增文件.bin"
        resized_shrink = comparison_dir / "缩容文件.bin"
        deleted_shrink = comparison_dir / "删除文件.bin"
        resized_growth.write_bytes(b"g" * 11)
        resized_shrink.write_bytes(b"s" * 23)
        deleted_shrink.write_bytes(b"d" * 19)
        create_named_snapshot(fixture_root, "browser-old")

        added_growth.write_bytes(b"a" * 37)
        resized_growth.write_bytes(b"G" * 29)
        resized_shrink.write_bytes(b"S" * 7)
        deleted_shrink.unlink()
        create_named_snapshot(fixture_root, "browser-new")

        port = available_port()
        address = f"127.0.0.1:{port}"
        with tempfile.TemporaryFile(mode="w+t") as log:
            process = subprocess.Popen(
                [
                    "cargo",
                    "run",
                    "--quiet",
                    "--",
                    "web",
                    str(fixture_root),
                    "--bind",
                    address,
                ],
                cwd=REPOSITORY_ROOT,
                stdout=log,
                stderr=log,
            )
            try:
                wait_for_server(process, port, log)
                page_errors = []
                console_errors = []
                http_errors = []
                with sync_playwright() as playwright:
                    browser = playwright.chromium.launch(headless=True)
                    page = browser.new_page(accept_downloads=True)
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

                    page.locator("#snapshot-old").select_option("browser-old")
                    page.locator("#snapshot-new").select_option("browser-new")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.locator("#snapshot-comparison button[type=submit]").click()
                    assert page.locator("#snapshot-old").input_value() == "browser-old"
                    assert page.locator("#snapshot-new").input_value() == "browser-new"
                    assert "增长与缩减" in page.locator("body").inner_text()

                    page.locator("#change-direction").select_option("growth")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.locator("#change-direction").locator(
                            "xpath=ancestor::form"
                        ).locator("button[type=submit]").click()
                    assert page.locator("#snapshot-old").input_value() == "browser-old"
                    assert page.locator("#snapshot-new").input_value() == "browser-new"
                    growth_section = page.get_by_role(
                        "heading", name="增长与缩减"
                    ).locator("xpath=..")
                    file_change_rows = growth_section.locator("table tbody tr").all_text_contents()
                    assert any(str(added_growth) in row and "37 字节" in row for row in file_change_rows)
                    assert any(
                        str(resized_growth) in row and "29 字节" in row and "+18" in row
                        for row in file_change_rows
                    )
                    assert all(
                        str(path) not in row
                        for path in (resized_shrink, deleted_shrink)
                        for row in file_change_rows
                    )

                    with page.expect_download() as csv_download_info:
                        growth_section.locator('a[href^="/changes.csv"]').click()
                    csv_download = csv_download_info.value
                    assert csv_download.suggested_filename == "spacehound-changes.csv"
                    csv_rows = list(
                        csv.DictReader(
                            io.StringIO(
                                Path(csv_download.path()).read_text(encoding="utf-8-sig")
                            )
                        )
                    )
                    csv_changes = {row["路径"]: row for row in csv_rows}
                    assert set(csv_changes) == {str(added_growth), str(resized_growth)}
                    assert (
                        csv_changes[str(added_growth)]["变化类型"],
                        csv_changes[str(added_growth)]["之前大小字节"],
                        csv_changes[str(added_growth)]["当前大小字节"],
                        csv_changes[str(added_growth)]["变化字节"],
                    ) == ("新增", "", "37", "37")
                    assert (
                        csv_changes[str(resized_growth)]["变化类型"],
                        csv_changes[str(resized_growth)]["之前大小字节"],
                        csv_changes[str(resized_growth)]["当前大小字节"],
                        csv_changes[str(resized_growth)]["变化字节"],
                    ) == ("大小变化", "11", "29", "18")

                    with page.expect_download() as json_download_info:
                        growth_section.locator('a[href^="/changes.json"]').click()
                    json_download = json_download_info.value
                    assert json_download.suggested_filename == "spacehound-changes.json"
                    comparison = json.loads(
                        Path(json_download.path()).read_text(encoding="utf-8")
                    )
                    json_changes = {
                        change["path"]: change for change in comparison["file_changes"]
                    }
                    assert set(json_changes) == {str(added_growth), str(resized_growth)}
                    assert json_changes[str(added_growth)] == {
                        "type": "新增",
                        "path": str(added_growth),
                        "previous_size": None,
                        "current_size": 37,
                        "delta": 37,
                    }
                    assert json_changes[str(resized_growth)] == {
                        "type": "大小变化",
                        "path": str(resized_growth),
                        "previous_size": 11,
                        "current_size": 29,
                        "delta": 18,
                    }

                    tree_list = page.locator(
                        "#folder-treemap > .treemap-level > .treemap-list"
                    )
                    tree_sort = page.locator(
                        "#folder-treemap > .treemap-level > .treemap-controls > .treemap-sort"
                    )
                    def tree_sizes():
                        return tree_list.locator(":scope > .treemap-entry").evaluate_all(
                            "items => items.map(item => Number(item.dataset.size))"
                        )

                    tree_sort.click()
                    ascending_sizes = tree_sizes()
                    assert ascending_sizes == sorted(ascending_sizes)
                    tree_sort.click()
                    descending_sizes = tree_sizes()
                    assert descending_sizes == sorted(descending_sizes, reverse=True)

                    duplicate_filter = page.locator("#dupe-filter")
                    duplicate_filter.fill("BeTa")
                    visible_groups = page.locator(
                        "#duplicate-groups .group:not([hidden])"
                    )
                    assert visible_groups.count() == 1
                    assert "beta" in visible_groups.first.get_attribute("data-search")
                    duplicate_filter.fill("")

                    duplicate_sort = page.locator("#dupe-sort")
                    duplicate_sort.select_option("occupied")
                    occupied_values = page.locator("#duplicate-groups .group").evaluate_all(
                        "groups => groups.map(group => Number(group.dataset.occupied))"
                    )
                    assert occupied_values == sorted(occupied_values, reverse=True)
                    page.locator("#dupe-sort-direction").click()
                    occupied_values = page.locator("#duplicate-groups .group").evaluate_all(
                        "groups => groups.map(group => Number(group.dataset.occupied))"
                    )
                    assert occupied_values == sorted(occupied_values)

                    page.locator("#large-min-size").fill("100")
                    page.locator("#large-directory").fill("甲目录")
                    visible_large_rows = page.locator(".large-row:not([hidden])")
                    assert visible_large_rows.count() == 1
                    assert visible_large_rows.locator(".large-select").input_value() == str(
                        files["large_one"]
                    )
                    page.locator("#large-select-visible").click()
                    selected_paths = page.locator(".large-select:checked").evaluate_all(
                        "checkboxes => checkboxes.map(checkbox => checkbox.value)"
                    )
                    assert selected_paths == [str(files["large_one"])]

                    with page.expect_download() as download_info:
                        page.locator("#large-export").click()
                    download = download_info.value
                    assert download.suggested_filename == "spacehound-large-files.csv"
                    with open(download.path(), "r", encoding="utf-8-sig") as exported_file:
                        manifest = exported_file.read()
                    assert str(files["large_one"]) in manifest
                    assert str(files["large_two"]) not in manifest
                    assert str(files["alpha_one"]) not in manifest
                    assert "已导出 1 项清理清单" in page.locator(
                        "#large-selection-notice"
                    ).inner_text()
                    assert not page_errors, f"browser page errors: {page_errors}"
                    assert not console_errors, f"browser console errors: {console_errors}"
                    assert not http_errors, f"HTTP 5xx responses: {http_errors}"
                    browser.close()

                assert files["large_one"].read_bytes() == b"1" * 250
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()


if __name__ == "__main__":
    run_browser_test()
    print(
        "Playwright Chromium: CLI start, browser errors, snapshot comparison, exports, "
        "sorting, filtering, selection, and CSV export all passed"
    )
