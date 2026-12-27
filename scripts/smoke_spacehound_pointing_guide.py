#!/usr/bin/env python3
import argparse
import copy
import json
import math
import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
PASS_CALENDAR_SCRIPT = REPOSITORY_ROOT / "scripts" / "smoke_spacehound_pass_calendar.py"
PASS_CALENDAR_FIXTURE = REPOSITORY_ROOT / "examples" / "pass_calendar" / "targets.json"
LATITUDE_DEG = 35.0
LONGITUDE_DEG = 139.0
LONG_QUERY = ("2026-12-23T10:00:00Z", "2026-12-23T10:15:00Z")
FULL_QUERY = ("2026-12-23T10:00:00Z", "2026-12-23T10:25:00Z")
SHORT_QUERY = ("2026-12-23T10:10:00Z", "2026-12-23T10:10:30Z")
NO_TRACK_QUERY = ("2026-12-23T10:20:00Z", "2026-12-23T10:24:00Z")
EMPTY_QUERY = ("2026-12-24T00:00:00Z", "2026-12-24T00:05:00Z")


def observer_ecef(latitude_deg, longitude_deg):
    flattening = 1.0 / 298.257223563
    eccentricity_squared = flattening * (2.0 - flattening)
    latitude = math.radians(latitude_deg)
    longitude = math.radians(longitude_deg)
    normal_radius = 6378.137 / math.sqrt(
        1.0 - eccentricity_squared * math.sin(latitude) ** 2
    )
    return (
        normal_radius * math.cos(latitude) * math.cos(longitude),
        normal_radius * math.cos(latitude) * math.sin(longitude),
        normal_radius * (1.0 - eccentricity_squared) * math.sin(latitude),
    )


def enu_to_ecef(east_km, north_km, up_km):
    latitude = math.radians(LATITUDE_DEG)
    longitude = math.radians(LONGITUDE_DEG)
    observer = observer_ecef(LATITUDE_DEG, LONGITUDE_DEG)
    delta = (
        -math.sin(longitude) * east_km
        - math.sin(latitude) * math.cos(longitude) * north_km
        + math.cos(latitude) * math.cos(longitude) * up_km,
        math.cos(longitude) * east_km
        - math.sin(latitude) * math.sin(longitude) * north_km
        + math.cos(latitude) * math.sin(longitude) * up_km,
        math.cos(latitude) * north_km + math.sin(latitude) * up_km,
    )
    return {
        "x_km": observer[0] + delta[0],
        "y_km": observer[1] + delta[1],
        "z_km": observer[2] + delta[2],
    }


def track_point(timestamp, east_km, north_km, up_km):
    point = {"time": timestamp}
    point.update(enu_to_ecef(east_km, north_km, up_km))
    return point


def window(start, end, track=None):
    value = {
        "start": start,
        "end": end,
        "latitude_deg": LATITUDE_DEG,
        "longitude_deg": LONGITUDE_DEG,
        "max_elevation_deg": 1,
    }
    if track is not None:
        value["track"] = track
    return value


def build_catalog():
    short_start = "2026-12-23T10:10:00Z"
    short_end = "2026-12-23T10:10:30Z"
    long_start = "2026-12-23T10:00:15Z"
    long_end = "2026-12-23T10:04:45Z"
    return {
        "captured_at": "2026-12-23T00:00:00Z",
        "targets": [
            {
                "id": "guide-short",
                "name": "短线指引星",
                "orbit": {},
                "pass_windows": [
                    window(
                        short_start,
                        short_end,
                        [
                            track_point(short_start, -1000, 0, 100),
                            track_point("2026-12-23T10:10:11Z", -1000, 0, 3000),
                            track_point(short_end, -1000, 0, 200),
                        ],
                    )
                ],
            },
            {
                "id": "guide-long",
                "name": "长线指引星",
                "orbit": {},
                "pass_windows": [
                    window(
                        long_start,
                        long_end,
                        [
                            track_point(long_start, -600, 100, 500),
                            track_point(long_end, 1200, 100, 500),
                        ],
                    )
                ],
            },
            {
                "id": "guide-no-track",
                "name": "无轨迹指引星",
                "orbit": {},
                "pass_windows": [
                    window(
                        "2026-12-23T10:20:00Z",
                        "2026-12-23T10:24:00Z",
                    )
                ],
            },
        ],
    }


def write_catalog(path, catalog):
    serialized = json.dumps(catalog, ensure_ascii=False, indent=2) + "\n"
    path.write_text(serialized, encoding="utf-8")


def command_environment():
    environment = os.environ.copy()
    environment["TZ"] = "UTC"
    return environment


def run_command(command, operation, expect_success=True):
    result = subprocess.run(
        command,
        cwd=REPOSITORY_ROOT,
        env=command_environment(),
        capture_output=True,
    )
    if (result.returncode == 0) != expect_success:
        stdout = result.stdout.decode("utf-8", errors="replace")
        stderr = result.stderr.decode("utf-8", errors="replace")
        raise AssertionError(
            f"{operation} returned unexpected status {result.returncode}: stdout={stdout!r} stderr={stderr!r}"
        )
    return result


def run_cli(
    binary,
    input_path,
    time_range,
    operation,
    pointing=False,
    ics_path=None,
    target_id=None,
    expect_success=True,
):
    if pointing and ics_path is not None:
        raise AssertionError("pointing and ICS cannot be requested together")
    command = [
        str(binary),
        "pass-windows",
        str(input_path),
        "--latitude",
        "35",
        "--longitude",
        "139",
        "--start",
        time_range[0],
        "--end",
        time_range[1],
    ]
    if target_id is not None:
        command.extend(("--target-id", target_id))
    if pointing:
        command.append("--pointing")
    if ics_path is not None:
        command.extend(("--ics", str(ics_path)))
    return run_command(command, operation, expect_success=expect_success)


def decode_stdout(result):
    return result.stdout.decode("utf-8")


def require_contains(text, values, operation):
    for value in values:
        if value not in text:
            raise AssertionError(f"{operation} is missing {value!r}: {text}")


def pointing_rows(output, target_id):
    marker = f"目标ID：{target_id}\t"
    start = output.find(marker)
    if start < 0:
        raise AssertionError(f"pointing output is missing target section {target_id!r}")
    next_target = output.find("目标ID：", start + len(marker))
    section = output[start:] if next_target < 0 else output[start:next_target]
    return [
        line
        for line in section.splitlines()
        if line.startswith(("起点\t", "最高点\t", "逐分钟\t", "终点\t"))
    ]


def reference_row(stage, timestamp, direction, east_km, north_km, up_km):
    azimuth = math.degrees(math.atan2(east_km, north_km)) % 360.0
    elevation = math.degrees(math.atan2(up_km, math.hypot(east_km, north_km)))
    return f"{stage}\t{timestamp}\t{direction}\t{azimuth:.2f}\t{elevation:.2f}"


def verify_pointing_output(output):
    require_contains(
        output,
        (
            "查询位置：35, 139",
            "方向约定：真北为 0°，向东顺时针；地平线为仰角 0°，天顶为 90°。",
            "阶段\t时间（UTC）\t中文方位\t方位角(°)\t仰角(°)",
            "目标ID：guide-long\t目标名称：长线指引星",
            "窗口：2026-12-23T10:00:15Z 至 2026-12-23T10:04:45Z",
            "目标ID：guide-short\t目标名称：短线指引星",
            "窗口：2026-12-23T10:10:00Z 至 2026-12-23T10:10:30Z",
        ),
        "pointing query",
    )
    long_rows = pointing_rows(output, "guide-long")
    short_rows = pointing_rows(output, "guide-short")
    expected_long = [
        reference_row(*sample)
        for sample in (
            ("起点", "2026-12-23T10:00:15Z", "西", -600, 100, 500),
            ("逐分钟", "2026-12-23T10:01:15Z", "西西北", -200, 100, 500),
            ("最高点", "2026-12-23T10:01:45Z", "北", 0, 100, 500),
            ("逐分钟", "2026-12-23T10:02:15Z", "东东北", 200, 100, 500),
            ("逐分钟", "2026-12-23T10:03:15Z", "东", 600, 100, 500),
            ("逐分钟", "2026-12-23T10:04:15Z", "东", 1000, 100, 500),
            ("终点", "2026-12-23T10:04:45Z", "东", 1200, 100, 500),
        )
    ]
    expected_short = [
        reference_row(*sample)
        for sample in (
            ("起点", "2026-12-23T10:10:00Z", "西", -1000, 0, 100),
            ("最高点", "2026-12-23T10:10:11Z", "西", -1000, 0, 3000),
            ("终点", "2026-12-23T10:10:30Z", "西", -1000, 0, 200),
        )
    ]
    if long_rows != expected_long:
        raise AssertionError(f"long pointing rows differ: {long_rows!r}")
    if short_rows != expected_short:
        raise AssertionError(f"short pointing rows differ: {short_rows!r}")
    if output.index("目标ID：guide-long\t") > output.index("目标ID：guide-short\t"):
        raise AssertionError("pointing windows are not sorted by window start")
    return long_rows, short_rows


def verify_calendar(path, expected_events, operation):
    calendar_bytes = path.read_bytes()
    if not calendar_bytes.startswith(b"BEGIN:VCALENDAR\r\n"):
        raise AssertionError(f"{operation} does not start with CRLF-delimited VCALENDAR")
    if not calendar_bytes.endswith(b"END:VCALENDAR\r\n"):
        raise AssertionError(f"{operation} does not end with CRLF-delimited VCALENDAR")
    if b"\n" in calendar_bytes.replace(b"\r\n", b""):
        raise AssertionError(f"{operation} contains a line ending other than CRLF")
    calendar = calendar_bytes.decode("utf-8")
    event_count = calendar.splitlines().count("BEGIN:VEVENT")
    if event_count != expected_events:
        raise AssertionError(
            f"{operation} expected {expected_events} event(s), got {event_count}"
        )
    require_contains(
        calendar,
        ("BEGIN:VCALENDAR", "VERSION:2.0", "END:VCALENDAR"),
        operation,
    )
    return calendar_bytes


def parse_calendar_events(calendar_bytes, operation):
    logical_lines = []
    for line in calendar_bytes.decode("utf-8").split("\r\n")[:-1]:
        if line.startswith((" ", "\t")):
            if not logical_lines:
                raise AssertionError(f"{operation} starts with a folded line")
            logical_lines[-1] += line[1:]
        else:
            logical_lines.append(line)

    events = []
    event = None
    for line in logical_lines:
        if line == "BEGIN:VEVENT":
            if event is not None:
                raise AssertionError(f"{operation} contains a nested VEVENT")
            event = {}
        elif line == "END:VEVENT":
            if event is None:
                raise AssertionError(f"{operation} closes a missing VEVENT")
            events.append(event)
            event = None
        elif event is not None:
            name, separator, value = line.partition(":")
            if not separator:
                raise AssertionError(f"{operation} contains a malformed event property")
            name = name.split(";", 1)[0].upper()
            if name in event:
                raise AssertionError(f"{operation} contains duplicate {name} properties")
            event[name] = value
    if event is not None:
        raise AssertionError(f"{operation} leaves a VEVENT open")
    return events


def resolve_binary(binary_argument):
    if binary_argument is not None:
        binary = binary_argument.resolve()
        if not binary.is_file():
            raise AssertionError(f"未找到 Spacehound 可执行文件：{binary}")
        return binary
    target_dir_value = os.environ.get("CARGO_TARGET_DIR")
    run_command(
        ["cargo", "build", "--locked", "--offline", "--bin", "spacehound"],
        "离线 Cargo 构建",
    )
    target_dir = Path(target_dir_value) if target_dir_value else REPOSITORY_ROOT / "target"
    if not target_dir.is_absolute():
        target_dir = REPOSITORY_ROOT / target_dir
    binary = (target_dir / "debug" / "spacehound").resolve()
    if not binary.is_file():
        raise AssertionError(f"构建后未找到 Spacehound 可执行文件：{binary}")
    return binary


def main():
    parser = argparse.ArgumentParser(description="验证 Spacehound 观测方向指引")
    parser.add_argument(
        "--binary",
        type=Path,
        help="指定 Spacehound 可执行文件；默认离线构建 debug/spacehound",
    )
    args = parser.parse_args()
    binary = resolve_binary(args.binary)

    temporary_root = os.environ.get("TMPDIR")
    with TemporaryDirectory(prefix="spacehound pointing guide ", dir=temporary_root) as directory:
        scratch = Path(directory)
        fixture_path = scratch / "离线 指引目标.json"
        no_track_path = scratch / "仅无轨迹 指引目标.json"
        removed_track_path = scratch / "移除轨迹 指引目标.json"
        first_calendar_path = scratch / "完整 fixture 日历.ics"
        second_calendar_path = scratch / "移除轨迹 fixture 日历.ics"

        catalog = build_catalog()
        write_catalog(fixture_path, catalog)
        snapshots = {
            fixture_path: fixture_path.read_bytes(),
            PASS_CALENDAR_FIXTURE: PASS_CALENDAR_FIXTURE.read_bytes(),
        }

        pointing = run_cli(
            binary,
            fixture_path,
            LONG_QUERY,
            "pointing query",
            pointing=True,
        )
        long_rows, combined_short_rows = verify_pointing_output(decode_stdout(pointing))

        short = run_cli(
            binary,
            fixture_path,
            SHORT_QUERY,
            "short pointing query",
            pointing=True,
            target_id="guide-short",
        )
        short_output = decode_stdout(short)
        short_rows = pointing_rows(short_output, "guide-short")
        if short_rows != combined_short_rows:
            raise AssertionError(f"short pointing rows differ: {short_output}")

        empty = run_cli(
            binary,
            fixture_path,
            EMPTY_QUERY,
            "empty pointing query",
            pointing=True,
        )
        empty_output = decode_stdout(empty)
        require_contains(empty_output, ("无匹配过境窗口",), "empty pointing query")
        empty_message = next(
            line for line in empty_output.splitlines() if "无匹配过境窗口" in line
        )
        if any(
            line.startswith(("起点\t", "最高点\t", "逐分钟\t", "终点\t"))
            for line in empty_output.splitlines()
        ):
            raise AssertionError(f"empty pointing query contains pointing rows: {empty_output}")

        no_track_catalog = {
            "captured_at": catalog["captured_at"],
            "targets": [copy.deepcopy(catalog["targets"][2])],
        }
        write_catalog(no_track_path, no_track_catalog)
        snapshots[no_track_path] = no_track_path.read_bytes()
        missing = run_cli(
            binary,
            no_track_path,
            NO_TRACK_QUERY,
            "missing-track pointing query",
            pointing=True,
            expect_success=False,
        )
        missing_diagnostic = (
            missing.stdout.decode("utf-8", errors="replace")
            + "\n"
            + missing.stderr.decode("utf-8", errors="replace")
        )
        require_contains(
            missing_diagnostic,
            ("guide-no-track", "轨迹"),
            "missing-track pointing query",
        )
        if "未提供" not in missing_diagnostic and "缺少" not in missing_diagnostic:
            raise AssertionError(f"missing-track pointing query lacks missing-track diagnosis: {missing_diagnostic}")

        removed_catalog = copy.deepcopy(catalog)
        for target in removed_catalog["targets"]:
            for pass_window in target["pass_windows"]:
                pass_window.pop("track", None)
        write_catalog(removed_track_path, removed_catalog)
        snapshots[removed_track_path] = removed_track_path.read_bytes()

        complete_table = run_cli(
            binary,
            fixture_path,
            FULL_QUERY,
            "complete ordinary table",
        )
        removed_table = run_cli(
            binary,
            removed_track_path,
            FULL_QUERY,
            "track-free ordinary table",
        )
        if complete_table.stdout != removed_table.stdout:
            raise AssertionError("ordinary table output changed after removing all tracks")
        require_contains(
            decode_stdout(complete_table),
            ("guide-long", "guide-short", "guide-no-track"),
            "ordinary table output",
        )

        complete_ics = run_cli(
            binary,
            fixture_path,
            FULL_QUERY,
            "complete ICS export",
            ics_path=first_calendar_path,
        )
        removed_ics = run_cli(
            binary,
            removed_track_path,
            FULL_QUERY,
            "track-free ICS export",
            ics_path=second_calendar_path,
        )
        if complete_ics.stdout or removed_ics.stdout:
            raise AssertionError("ICS path export wrote unexpected stdout")
        require_contains(
            complete_ics.stderr.decode("utf-8"),
            ("过境窗口日历已写入：",),
            "complete ICS export",
        )
        first_calendar = verify_calendar(first_calendar_path, 3, "complete ICS export")
        second_calendar = verify_calendar(second_calendar_path, 3, "track-free ICS export")
        first_events = parse_calendar_events(first_calendar, "complete ICS export")
        second_events = parse_calendar_events(second_calendar, "track-free ICS export")
        for operation, events in (
            ("complete ICS export", first_events),
            ("track-free ICS export", second_events),
        ):
            if any(not event.get(name) for event in events for name in ("UID", "DTSTART", "DTEND")):
                raise AssertionError(f"{operation} contains an event without identity or times")
        first_identity = [
            (event["UID"], event["DTSTART"], event["DTEND"]) for event in first_events
        ]
        second_identity = [
            (event["UID"], event["DTSTART"], event["DTEND"]) for event in second_events
        ]
        if first_identity != second_identity:
            raise AssertionError("track removal changed event identity or UTC times")

        tracked_description = "\n".join(event.get("DESCRIPTION", "") for event in first_events)
        require_contains(
            tracked_description,
            ("方向约定：", "起点（UTC）：", "最高点（UTC）：", "终点（UTC）：", "方位角", "仰角"),
            "tracked ICS export",
        )
        track_free_description = "\n".join(
            event.get("DESCRIPTION", "") for event in second_events
        )
        require_contains(
            track_free_description,
            ("方向指引：窗口未提供轨迹，无法计算起点、最高点与终点的方位角和仰角。",),
            "track-free ICS export",
        )
        if any(
            role in track_free_description
            for role in ("起点（UTC）：", "最高点（UTC）：", "终点（UTC）：")
        ):
            raise AssertionError("track-free ICS export contains invented direction details")

        run_command(
            [sys.executable, str(PASS_CALENDAR_SCRIPT), "--binary", str(binary)],
            "pass calendar smoke",
        )

        for input_path, original_bytes in snapshots.items():
            if input_path.read_bytes() != original_bytes:
                raise AssertionError(f"CLI input fixture changed during smoke test: {input_path}")

    print(f"长窗口方向（exit={pointing.returncode}）：")
    print("\n".join(long_rows))
    print(f"短窗口三角色（exit={short.returncode}）：")
    print("\n".join(short_rows))
    print(f"无过境（exit={empty.returncode}）：{empty_message}")
    print(f"缺轨迹（exit={missing.returncode}）：{missing_diagnostic.strip()}")
    print(
        "PASS: ENU reference geometry, sorting, missing tracks, ordinary tables, "
        f"CRLF ICS, and {len(snapshots)} unchanged input fixtures"
    )


if __name__ == "__main__":
    main()
