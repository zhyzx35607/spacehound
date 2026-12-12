#!/usr/bin/env python3
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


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
                with sync_playwright() as playwright:
                    browser = playwright.chromium.launch(headless=True)
                    page = browser.new_page(accept_downloads=True)
                    page.on("pageerror", lambda error: page_errors.append(str(error)))
                    page.goto(f"http://{address}/", wait_until="domcontentloaded")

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
    print("Playwright Chromium: CLI start, pageerror, sorting, filtering, selection, CSV export all passed")
