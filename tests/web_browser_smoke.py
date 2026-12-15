#!/usr/bin/env python3
import csv
import io
import json
import os
import socket
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import parse_qs, quote, urlsplit

from playwright.sync_api import sync_playwright


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def create_named_snapshot(root: Path, name: str) -> Path:
    result = subprocess.run(
        ["cargo", "run", "--quiet", "--", "snapshot", str(root), "--name", name],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, (
        f"could not create named snapshot {name!r}: {result.stdout}{result.stderr}"
    )
    saved_line = next(
        line for line in result.stdout.splitlines() if line.startswith("快照已保存：")
    )
    snapshot = Path(saved_line.removeprefix("快照已保存："))
    assert snapshot.is_file(), f"snapshot was not written: {snapshot}"
    return snapshot


def compare_cli(old_snapshot: Path, new_snapshot: Path, output_format: str) -> str:
    result = subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--",
            "compare",
            str(old_snapshot),
            str(new_snapshot),
            "--format",
            output_format,
        ],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, (
        f"CLI {output_format} comparison failed: {result.stdout}{result.stderr}"
    )
    return result.stdout


def create_fixture(root: Path) -> dict[str, Path]:
    directories = [root / name for name in ("甲目录", "乙目录", "丙目录")]
    for directory in directories:
        directory.mkdir(parents=True)

    files = {
        "alpha_one": directories[0] / "alpha-one.dat",
        "alpha_two": directories[1] / "alpha-two.dat",
        "alpha_different": directories[2] / "alpha-different.dat",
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
        "alpha_different": b"z" * 12,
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
    files["large_hard_link"] = directories[1] / "huge-one-hardlink.bin"
    files["large_hard_link"].hardlink_to(files["large_one"])
    files["large_identical_copy"] = directories[0] / "huge-one-independent-copy.bin"
    files["large_identical_copy"].write_bytes(contents["large_one"])
    if os.name != "nt":
        files["large_symbolic_link"] = directories[0] / "huge-one-symbolic-link.bin"
        files["large_symbolic_link"].symlink_to(files["large_one"])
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
        duplicate_csv_path = Path(temp_dir) / "重复文件清单.csv"
        files["large_outside_link"] = Path(temp_dir) / "扫描目录外-硬链接.bin"
        files["large_outside_link"].hardlink_to(files["large_one"])
        comparison_dir = fixture_root / "浏览器比较"
        comparison_dir.mkdir()
        resized_growth = comparison_dir / "扩容文件.bin"
        added_growth = comparison_dir / "新增文件.bin"
        resized_shrink = comparison_dir / "缩容文件.bin"
        deleted_shrink = comparison_dir / "删除文件.bin"
        unchanged_file = comparison_dir / "未变化文件.bin"
        resized_growth.write_bytes(b"g" * 11)
        resized_shrink.write_bytes(b"s" * 23)
        deleted_shrink.write_bytes(b"d" * 19)
        unchanged_file.write_bytes(b"same")
        historical_directory = fixture_root / "浏览器历史目录"
        historical_child_directory = historical_directory / "一级"
        historical_file = historical_child_directory / "旧文件.bin"
        historical_child_directory.mkdir(parents=True)
        historical_file.write_bytes(b"old")
        old_snapshot = create_named_snapshot(fixture_root, "browser-old")

        added_growth.write_bytes(b"a" * 37)
        resized_growth.write_bytes(b"G" * 29)
        resized_shrink.write_bytes(b"S" * 7)
        deleted_shrink.unlink()
        historical_file.unlink()
        historical_child_directory.rmdir()
        historical_directory.rmdir()
        nested_growth_root = fixture_root / "浏览器新增目录"
        nested_growth_file = nested_growth_root / "一级" / "二级" / "深层新增.bin"
        nested_growth_file.parent.mkdir(parents=True)
        nested_growth_file.write_bytes(b"n" * 41)
        new_snapshot = create_named_snapshot(fixture_root, "browser-new")

        duplicate_result = subprocess.run(
            [
                "cargo",
                "run",
                "--locked",
                "--quiet",
                "--",
                "duplicates",
                str(fixture_root),
                "--output",
                str(duplicate_csv_path),
            ],
            cwd=REPOSITORY_ROOT,
            capture_output=True,
            text=True,
        )
        assert duplicate_result.returncode == 0, (
            f"duplicate scan failed: {duplicate_result.stdout}{duplicate_result.stderr}"
        )
        duplicate_cli_output = duplicate_result.stdout
        assert "4 组 · 重复文件占用 910 B · 可释放空间 346 B" in duplicate_cli_output
        assert str(files["alpha_different"]) not in duplicate_cli_output
        assert "硬链接：本组内 2 个路径指向同一文件" in duplicate_cli_output
        duplicate_cli_csv = duplicate_csv_path.read_text(encoding="utf-8-sig")
        assert str(files["alpha_different"]) not in duplicate_cli_csv
        print(next(line for line in duplicate_cli_output.splitlines() if "4 组 ·" in line))

        cli_json = json.loads(compare_cli(old_snapshot, new_snapshot, "json"))
        cli_csv = compare_cli(old_snapshot, new_snapshot, "csv")
        cli_table = compare_cli(old_snapshot, new_snapshot, "table")
        assert cli_json["total_delta"] == 58
        assert cli_json["current_total_bytes"] - cli_json["old_total_bytes"] == 58
        assert {change["path"] for change in cli_json["file_changes"]} == {
            str(added_growth),
            str(resized_growth),
            str(resized_shrink),
            str(deleted_shrink),
            str(nested_growth_file),
            str(historical_file),
        }
        assert "+37" in cli_table
        assert "-19" in cli_table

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

                    duplicate_section = page.locator("#duplicate-groups")
                    duplicate_text = duplicate_section.inner_text()
                    assert f"扫描范围：{fixture_root}" in duplicate_text
                    assert "不跟随目录内的符号链接" in duplicate_text
                    duplicate_groups = page.locator("#duplicate-groups .group")
                    assert duplicate_groups.count() == 4
                    duplicate_totals = duplicate_groups.evaluate_all(
                        "groups => groups.map(group => [Number(group.dataset.occupied), Number(group.dataset.reclaimable)])"
                    )
                    assert duplicate_totals == [
                        [750, 250],
                        [96, 64],
                        [40, 20],
                        [24, 12],
                    ]
                    large_duplicate_group = duplicate_groups.filter(
                        has_text=str(files["large_one"])
                    )
                    assert large_duplicate_group.count() == 1
                    large_duplicate_group.locator("summary").click()
                    large_group_text = large_duplicate_group.inner_text()
                    assert str(files["large_hard_link"]) in large_group_text
                    assert str(files["large_identical_copy"]) in large_group_text
                    assert "硬链接：本组内 2 个路径指向同一文件" in large_group_text
                    assert str(files["alpha_different"]) not in duplicate_text
                    assert str(files["large_symbolic_link"]) not in duplicate_text

                    duplicate_filter = page.locator("#dupe-filter")
                    duplicate_filter.fill("beta-one.dat")
                    visible_duplicate_groups = page.locator(
                        "#duplicate-groups .group:not([hidden])"
                    )
                    assert visible_duplicate_groups.count() == 1
                    assert "beta-one.dat" in visible_duplicate_groups.first.get_attribute(
                        "data-search"
                    )
                    duplicate_filter.fill("alpha-different.dat")
                    assert visible_duplicate_groups.count() == 0
                    duplicate_filter.fill("")
                    page.locator("#min-size").fill("100")
                    assert visible_duplicate_groups.count() == 1
                    assert visible_duplicate_groups.first.get_attribute("data-size") == "250"
                    page.locator("#min-size").fill("0")

                    duplicate_hardlink_link = large_duplicate_group.locator(
                        ".group-file"
                    ).filter(has_text=str(files["large_one"])).get_by_role(
                        "link", name="查看硬链接关系"
                    )
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        duplicate_hardlink_link.click()
                    duplicate_detail = page.locator("body").inner_text()
                    assert "硬链接路径" in duplicate_detail
                    assert str(files["large_one"]) in duplicate_detail
                    assert str(files["large_hard_link"]) in duplicate_detail
                    assert "系统链接数（可能包含扫描目录外的路径）：3" in duplicate_detail
                    page.goto(f"http://{address}/", wait_until="domcontentloaded")
                    with page.expect_download() as duplicate_download_info:
                        page.locator('#duplicate-groups a[href="/duplicates.csv"]').click()
                    duplicate_download = duplicate_download_info.value
                    assert duplicate_download.suggested_filename == "spacehound-duplicates.csv"
                    duplicate_web_csv = Path(duplicate_download.path()).read_text(
                        encoding="utf-8-sig"
                    )
                    assert duplicate_web_csv == duplicate_cli_csv
                    duplicate_rows = list(csv.DictReader(io.StringIO(duplicate_web_csv)))
                    expected_duplicate_paths = {
                        str(files[name])
                        for name in (
                            "alpha_one",
                            "alpha_two",
                            "beta_one",
                            "beta_two",
                            "beta_three",
                            "gamma_one",
                            "gamma_two",
                            "large_one",
                            "large_hard_link",
                            "large_identical_copy",
                        )
                    }
                    assert {row["文件路径"] for row in duplicate_rows} == expected_duplicate_paths
                    large_csv_row = next(
                        row for row in duplicate_rows if row["文件路径"] == str(files["large_one"])
                    )
                    assert large_csv_row["文件数"] == "3"
                    assert large_csv_row["文件占用合计_字节"] == "750"
                    assert large_csv_row["可释放空间_字节"] == "250"
                    assert "硬链接：本组内 2 个路径指向同一文件" in large_csv_row["硬链接关系"]

                    page.locator("#snapshot-old").select_option("browser-old")
                    page.locator("#snapshot-new").select_option("browser-new")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.locator("#snapshot-comparison button[type=submit]").click()
                    assert page.locator("#snapshot-old").input_value() == "browser-old"
                    assert page.locator("#snapshot-new").input_value() == "browser-new"
                    assert "增长与缩减" in page.locator("body").inner_text()
                    growth_section = page.get_by_role(
                        "heading", name="增长与缩减"
                    ).locator("xpath=..")
                    all_file_change_rows = growth_section.locator(
                        "table tbody tr"
                    ).all_text_contents()
                    assert any(
                        str(added_growth) in row and "37 字节" in row
                        for row in all_file_change_rows
                    )
                    assert any(
                        str(resized_growth) in row
                        and "11 字节" in row
                        and "29 字节" in row
                        and "+18 字节" in row
                        for row in all_file_change_rows
                    )
                    assert any(
                        str(resized_shrink) in row
                        and "23 字节" in row
                        and "7 字节" in row
                        and "−16 字节" in row
                        for row in all_file_change_rows
                    )
                    assert any(
                        str(deleted_shrink) in row
                        and "19 字节" in row
                        and "−19 字节" in row
                        for row in all_file_change_rows
                    )

                    added_table = growth_section.get_by_role(
                        "heading", name="新增大文件"
                    ).locator("xpath=following-sibling::table[1]")
                    added_sort = added_table.locator(".sort-by-delta")
                    assert [
                        int(value)
                        for value in added_table.locator("tbody tr").evaluate_all(
                            "rows => rows.map(row => row.dataset.delta)"
                        )
                    ] == [41, 37]
                    added_sort.click()
                    assert [
                        int(value)
                        for value in added_table.locator("tbody tr").evaluate_all(
                            "rows => rows.map(row => row.dataset.delta)"
                        )
                    ] == [37, 41]
                    assert added_sort.inner_text() == "变化字节 ↑"
                    added_sort.click()
                    assert [
                        int(value)
                        for value in added_table.locator("tbody tr").evaluate_all(
                            "rows => rows.map(row => row.dataset.delta)"
                        )
                    ] == [41, 37]
                    assert added_sort.inner_text() == "变化字节 ↓"

                    resized_table = growth_section.get_by_role(
                        "heading", name="大小发生变化的文件"
                    ).locator("xpath=following-sibling::table[1]")
                    resized_sort = resized_table.locator(".sort-by-delta")
                    assert [
                        int(value)
                        for value in resized_table.locator("tbody tr").evaluate_all(
                            "rows => rows.map(row => row.dataset.delta)"
                        )
                    ] == [18, -16]
                    resized_sort.click()
                    assert [
                        int(value)
                        for value in resized_table.locator("tbody tr").evaluate_all(
                            "rows => rows.map(row => row.dataset.delta)"
                        )
                    ] == [-16, 18]
                    assert resized_sort.inner_text() == "变化字节 ↑"
                    resized_sort.click()
                    assert [
                        int(value)
                        for value in resized_table.locator("tbody tr").evaluate_all(
                            "rows => rows.map(row => row.dataset.delta)"
                        )
                    ] == [18, -16]
                    assert resized_sort.inner_text() == "变化字节 ↓"

                    with page.expect_download() as csv_download_info:
                        growth_section.locator('a[href^="/changes.csv"]').click()
                    csv_download = csv_download_info.value
                    csv_text = Path(csv_download.path()).read_text(encoding="utf-8-sig")
                    assert csv_download.suggested_filename == "spacehound-changes.csv"
                    assert csv_text == cli_csv
                    csv_rows = list(csv.DictReader(io.StringIO(csv_text)))
                    csv_changes = {row["路径"]: row for row in csv_rows}
                    assert set(csv_changes) == {
                        change["path"] for change in cli_json["file_changes"]
                    }
                    assert {
                        path: {
                            "type": row["变化类型"],
                            "path": path,
                            "previous_size": int(row["之前大小字节"])
                            if row["之前大小字节"]
                            else None,
                            "current_size": int(row["当前大小字节"])
                            if row["当前大小字节"]
                            else None,
                            "delta": int(row["变化字节"]),
                        }
                        for path, row in csv_changes.items()
                    } == {change["path"]: change for change in cli_json["file_changes"]}

                    with page.expect_download() as json_download_info:
                        growth_section.locator('a[href^="/changes.json"]').click()
                    json_download = json_download_info.value
                    assert json_download.suggested_filename == "spacehound-changes.json"
                    web_json = json.loads(
                        Path(json_download.path()).read_text(encoding="utf-8")
                    )
                    assert web_json == cli_json

                    page.locator("#change-direction").select_option("growth")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.locator("#change-direction").locator(
                            "xpath=ancestor::form"
                        ).locator("button[type=submit]").click()
                    assert page.locator("#snapshot-old").input_value() == "browser-old"
                    assert page.locator("#snapshot-new").input_value() == "browser-new"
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

                    page.locator("#change-path").fill(nested_growth_file.name)
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.locator("#change-path").locator(
                            "xpath=ancestor::form"
                        ).locator("button[type=submit]").click()
                    assert page.locator("#change-path").input_value() == nested_growth_file.name
                    assert any(
                        str(nested_growth_file) in row
                        for row in growth_section.locator("table tbody tr").all_text_contents()
                    )

                    growth_directory_rows = growth_section.locator(
                        ".change-grid > section"
                    ).first.locator("table.growth-directory-table tbody tr").all()
                    nested_growth_rows = [
                        row
                        for row in growth_directory_rows
                        if row.locator("td.path > a.location-link").inner_text()
                        == str(nested_growth_root)
                    ]
                    assert len(nested_growth_rows) == 1
                    nested_growth_row = nested_growth_rows[0]
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        nested_growth_row.get_by_role("link", name="变化详情").click()
                    contribution = page.locator(".contribution-detail")
                    assert contribution.locator("summary .file").inner_text() == str(
                        nested_growth_root.relative_to(fixture_root)
                    )
                    first_level_row = contribution.locator("tbody tr").filter(
                        has_text=str(
                            (nested_growth_root / "一级").relative_to(fixture_root)
                        )
                    )
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        first_level_row.get_by_role("link", name="展开变化").click()
                    contribution = page.locator(".contribution-detail")
                    second_level_row = contribution.locator("tbody tr").filter(
                        has_text=str(
                            (nested_growth_root / "一级" / "二级").relative_to(
                                fixture_root
                            )
                        )
                    )
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        second_level_row.get_by_role("link", name="展开变化").click()
                    contribution = page.locator(".contribution-detail")
                    assert str(
                        nested_growth_file.relative_to(fixture_root)
                    ) in contribution.inner_text()
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        contribution.get_by_role("link", name="返回增长结果").click()
                    restored_url = urlsplit(page.url)
                    restored_query = parse_qs(restored_url.query)
                    assert restored_url.fragment == "growth-results"
                    assert restored_query["old"] == ["browser-old"]
                    assert restored_query["new"] == ["browser-new"]
                    assert restored_query["change_path"] == [nested_growth_file.name]
                    assert restored_query["change_direction"] == ["growth"]
                    assert page.locator("#snapshot-old").input_value() == "browser-old"
                    assert page.locator("#snapshot-new").input_value() == "browser-new"
                    assert page.locator("#change-path").input_value() == nested_growth_file.name
                    assert page.locator("#change-direction").input_value() == "growth"
                    print("网页变化详情完成两级下钻，并返回原快照、筛选及增长结果位置。")

                    page.locator("#change-path").fill("")
                    page.locator("#change-direction").select_option("all")
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        page.locator("#change-direction").locator(
                            "xpath=ancestor::form"
                        ).locator("button[type=submit]").click()

                    comparison_rows = growth_section.locator(
                        ".growth-directory-table tbody tr"
                    ).all()
                    comparison_row = next(
                        row
                        for row in comparison_rows
                        if row.locator("td.path").inner_text().startswith(
                            str(comparison_dir)
                        )
                    )
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        comparison_row.get_by_role("link", name="变化详情").click()
                    contribution = page.locator(".contribution-detail")
                    contribution_rows = contribution.locator("tbody tr").all()
                    unchanged_row = next(
                        row
                        for row in contribution_rows
                        if row.locator("td.path").inner_text()
                        == str(unchanged_file.relative_to(fixture_root))
                    )
                    assert unchanged_row.locator("td").nth(1).inner_text() == "未变化"
                    shrinking_row = next(
                        row
                        for row in contribution_rows
                        if row.locator("td.path").inner_text()
                        == str(resized_shrink.relative_to(fixture_root))
                    )
                    assert shrinking_row.locator("td").nth(1).inner_text() == "修改"
                    assert "23 字节" in shrinking_row.inner_text()
                    assert "7 字节" in shrinking_row.inner_text()
                    assert "−16 字节" in shrinking_row.inner_text()
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        contribution.get_by_role("link", name="返回增长结果").click()

                    historical_rows = growth_section.locator(
                        ".growth-directory-table tbody tr"
                    ).all()
                    historical_row = next(
                        row
                        for row in historical_rows
                        if row.locator("td.path").inner_text().startswith(
                            str(historical_directory)
                        )
                        and row.locator("td").nth(0).inner_text() == "消失"
                    )
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        historical_row.get_by_role("link", name="变化详情").click()
                    contribution = page.locator(".contribution-detail")
                    assert contribution.locator("summary").inner_text().endswith(
                        "浏览器历史目录"
                    )
                    historical_child_row = contribution.locator("tbody tr").filter(
                        has_text="一级"
                    )
                    assert historical_child_row.count() == 1
                    assert "历史目录，当前扫描中已不存在" in historical_child_row.inner_text()
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        historical_child_row.get_by_role(
                            "link", name="展开变化"
                        ).click()
                    contribution = page.locator(".contribution-detail")
                    assert contribution.locator("summary").inner_text().endswith(
                        "浏览器历史目录/一级"
                    )
                    historical_file_row = contribution.locator("tbody tr").filter(
                        has_text="旧文件.bin"
                    )
                    assert historical_file_row.count() == 1
                    assert historical_file_row.locator("td").nth(1).inner_text() == "删除"
                    assert "浏览器历史目录/一级/旧文件.bin" in historical_file_row.inner_text()
                    screenshot_path = os.environ.get(
                        "SPACEHOUND_GROWTH_DRILLDOWN_SCREENSHOT"
                    )
                    if screenshot_path:
                        Path(screenshot_path).parent.mkdir(parents=True, exist_ok=True)
                        page.screenshot(path=screenshot_path, full_page=True)
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        contribution.get_by_role("link", name="返回增长结果").click()
                    print("网页变化详情可从历史快照逐层展开已消失的目录。")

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
                    page.locator("#large-filter").fill("huge-one.bin")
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

                    large_one_path = str(files["large_one"])
                    large_one_row = page.locator(".large-row").filter(
                        has=page.locator(
                            f'.large-select[value="{large_one_path}"]'
                        )
                    )
                    hardlink_link = large_one_row.get_by_role(
                        "link", name="查看硬链接"
                    )
                    hardlink_href = hardlink_link.get_attribute("href")
                    assert hardlink_href is not None
                    with page.expect_navigation(wait_until="domcontentloaded"):
                        hardlink_link.click()
                    detail_text = page.locator("body").inner_text()
                    assert "硬链接路径" in detail_text
                    assert str(files["large_one"]) in detail_text
                    assert str(files["large_hard_link"]) in detail_text
                    assert "系统链接数（可能包含扫描目录外的路径）：3" in detail_text
                    assert "扫描目录内匹配的路径" in detail_text
                    matching_paths = page.locator(".path-list").inner_text()
                    assert str(files["large_one"]) in matching_paths
                    assert str(files["large_hard_link"]) in matching_paths
                    assert str(files["large_outside_link"]) not in detail_text
                    if "large_symbolic_link" in files:
                        assert str(files["large_symbolic_link"]) not in detail_text
                    assert str(files["large_identical_copy"]) not in detail_text
                    assert "系统链接数中未在扫描目录内定位的数量：1" in detail_text
                    assert "扫描不会跟随符号链接" in detail_text
                    assert "内容相同但属于独立文件的副本不属于硬链接" in detail_text
                    assert "删除所选路径只会删除这个路径名" in detail_text
                    assert "其他硬链接仍可访问同一文件数据" in detail_text
                    assert "数据空间通常要等最后一个硬链接删除且文件不再打开后才释放" in detail_text
                    screenshot_path = os.environ.get("SPACEHOUND_HARDLINK_SCREENSHOT")
                    if screenshot_path:
                        page.screenshot(path=screenshot_path, full_page=True)

                    files["large_one"].unlink()
                    assert files["large_hard_link"].read_bytes() == b"1" * 250
                    assert files["large_outside_link"].read_bytes() == b"1" * 250
                    page.goto(
                        f"http://{address}/hardlinks?path={quote(str(files['large_hard_link']), safe='')}"
                    )
                    remaining_detail_text = page.locator("body").inner_text()
                    assert str(files["large_hard_link"]) in remaining_detail_text
                    assert str(files["large_one"]) not in remaining_detail_text
                    assert str(files["large_outside_link"]) not in remaining_detail_text
                    assert "系统链接数（可能包含扫描目录外的路径）：2" in remaining_detail_text
                    assert "系统链接数中未在扫描目录内定位的数量：1" in remaining_detail_text
                    files["large_outside_link"].unlink()
                    assert files["large_hard_link"].read_bytes() == b"1" * 250
                    page.goto(
                        f"http://{address}/hardlinks?path={quote(str(files['large_hard_link']), safe='')}"
                    )
                    last_link_detail_text = page.locator("body").inner_text()
                    assert str(files["large_hard_link"]) in last_link_detail_text
                    assert "系统链接数（可能包含扫描目录外的路径）：1" in last_link_detail_text
                    assert "系统链接数中未在扫描目录内定位的数量：0" in last_link_detail_text
                    assert "数据空间通常要等最后一个硬链接删除且文件不再打开后才释放" in last_link_detail_text
                    assert not page_errors, f"browser page errors: {page_errors}"
                    assert not console_errors, f"browser console errors: {console_errors}"
                    assert not http_errors, f"HTTP 5xx responses: {http_errors}"
                    browser.close()

                assert not files["large_one"].exists()
                assert files["large_hard_link"].read_bytes() == b"1" * 250
                assert not files["large_outside_link"].exists()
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
        "Playwright Chromium: CLI/browser comparison parity, all change directions, "
        "CSV/JSON exports, sorting, filtering, selection, hard-link inspection and "
        "deletion behavior passed"
    )
