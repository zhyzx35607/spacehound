#!/usr/bin/env python3
import argparse
import os
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
FIXTURE = REPOSITORY_ROOT / "examples" / "pass_calendar" / "targets.json"


def run_pass_windows(binary, time_range, calendar_path=None):
    command = [
        str(binary),
        "pass-windows",
        str(FIXTURE),
        "--latitude",
        "35",
        "--longitude",
        "139",
        "--start",
        time_range[0],
        "--end",
        time_range[1],
    ]
    if calendar_path is not None:
        command.extend(("--ics", str(calendar_path)))

    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        encoding="utf-8",
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"Spacehound exited with status {result.returncode}: {result.stderr.strip()}"
        )
    return result


def read_calendar(path, expected_events, operation):
    calendar_bytes = path.read_bytes()
    if not calendar_bytes.startswith(b"BEGIN:VCALENDAR\r\n"):
        raise AssertionError(f"{operation} does not start with CRLF-delimited VCALENDAR")
    if not calendar_bytes.endswith(b"END:VCALENDAR\r\n"):
        raise AssertionError(f"{operation} does not end with CRLF-delimited VCALENDAR")
    if b"\n" in calendar_bytes.replace(b"\r\n", b""):
        raise AssertionError(f"{operation} contains a line ending other than CRLF")

    calendar = calendar_bytes.decode("utf-8")
    for expected in ("BEGIN:VCALENDAR", "VERSION:2.0", "END:VCALENDAR"):
        if expected not in calendar:
            raise AssertionError(f"{operation} is missing {expected!r}: {calendar}")

    event_count = calendar.splitlines().count("BEGIN:VEVENT")
    if event_count != expected_events:
        raise AssertionError(
            f"{operation} expected {expected_events} event(s), got {event_count}"
        )
    return calendar


def calendar_uids(calendar):
    return [
        line.removeprefix("UID:")
        for line in calendar.splitlines()
        if line.startswith("UID:")
    ]


def ensure_contains(text, expected, operation):
    for value in expected:
        if value not in text:
            raise AssertionError(f"{operation} is missing {value!r}: {text}")


def ensure_file_export_output(result, operation, expected_notices):
    if result.stdout:
        raise AssertionError(f"{operation} wrote unexpected stdout: {result.stdout!r}")
    ensure_contains(result.stderr, expected_notices, operation)


def main():
    parser = argparse.ArgumentParser(
        description="验证离线过境日历导出和空日历行为"
    )
    parser.add_argument(
        "--binary",
        type=Path,
        help="指定 Spacehound 可执行文件；默认使用 Cargo 调试构建产物",
    )
    args = parser.parse_args()

    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    if not target_dir.is_absolute():
        target_dir = REPOSITORY_ROOT / target_dir
    binary = (args.binary or target_dir / "debug" / "spacehound").resolve()
    if not binary.is_file():
        parser.error(f"未找到 Spacehound 可执行文件：{binary}")
    if not FIXTURE.is_file():
        parser.error(f"未找到离线过境日历样例：{FIXTURE}")

    cross_day_range = (
        "2026-12-23T23:50:00Z",
        "2026-12-24T00:10:00Z",
    )
    empty_range = (
        "2026-12-24T13:00:00Z",
        "2026-12-24T13:10:00Z",
    )
    changed_bounds_range = (
        "2026-12-23T23:56:00Z",
        "2026-12-24T00:00:00Z",
    )

    query = run_pass_windows(binary, cross_day_range)
    ensure_contains(
        query.stdout,
        (
            "查询时间：2026-12-23T23:50:00Z 至 2026-12-24T00:10:00Z",
            "demo-alpha\t示例阿尔法\t2026-12-23T23:55:00Z"
            "\t2026-12-24T00:05:00Z",
        ),
        "跨日过境查询",
    )

    with TemporaryDirectory(prefix="spacehound pass calendar ") as directory:
        scratch = Path(directory)
        first_path = scratch / "first.ics"
        second_path = scratch / "second.ics"
        changed_bounds_path = scratch / "changed-bounds.ics"
        empty_path = scratch / "empty.ics"

        first_export = run_pass_windows(binary, cross_day_range, first_path)
        ensure_file_export_output(
            first_export,
            "跨日日历导出",
            ("过境窗口日历已写入：",),
        )
        first_calendar = read_calendar(first_path, 1, "跨日日历导出")
        ensure_contains(
            first_calendar,
            (
                "DTSTART:20261223T235500Z",
                "DTEND:20261224T000500Z",
                "SUMMARY:过境：示例阿尔法",
                "DESCRIPTION:示例阿尔法\\n观测35，139\\n最大仰角25°",
                "\\n目标ID：",
            ),
            "跨日日历导出",
        )

        second_export = run_pass_windows(binary, cross_day_range, second_path)
        ensure_file_export_output(
            second_export,
            "重复日历导出",
            ("过境窗口日历已写入：",),
        )
        second_calendar = read_calendar(second_path, 1, "重复日历导出")
        first_uids = calendar_uids(first_calendar)
        second_uids = calendar_uids(second_calendar)
        if len(first_uids) != 1 or first_uids != second_uids:
            raise AssertionError(
                f"重复导出的 UID 不稳定：first={first_uids!r}, second={second_uids!r}"
            )

        changed_bounds_export = run_pass_windows(
            binary, changed_bounds_range, changed_bounds_path
        )
        ensure_file_export_output(
            changed_bounds_export,
            "变更查询范围后的日历导出",
            ("过境窗口日历已写入：",),
        )
        changed_bounds_calendar = read_calendar(
            changed_bounds_path, 1, "变更查询范围后的日历导出"
        )
        changed_bounds_uids = calendar_uids(changed_bounds_calendar)
        if first_uids != changed_bounds_uids:
            raise AssertionError(
                "查询范围变化后 UID 不稳定："
                f"first={first_uids!r}, changed_bounds={changed_bounds_uids!r}"
            )

        empty = run_pass_windows(binary, empty_range, empty_path)
        ensure_file_export_output(
            empty,
            "无匹配查询",
            ("无匹配过境窗口", "过境窗口日历已写入："),
        )
        empty_calendar = read_calendar(empty_path, 0, "空日历导出")
        if calendar_uids(empty_calendar):
            raise AssertionError("空日历导出包含事件 UID")

    print("PASS: cross-day pass calendar, Chinese summary, stable UIDs, and empty calendar")


if __name__ == "__main__":
    main()
