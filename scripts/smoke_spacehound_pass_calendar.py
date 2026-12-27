#!/usr/bin/env python3
import argparse
import json
import os
import shlex
import subprocess
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "examples" / "pass_calendar" / "targets.json"
LATITUDE = "35"
LONGITUDE = "139"
CROSS_DAY_RANGE = ("2026-12-23T23:50:00Z", "2026-12-24T00:10:00Z")
EMPTY_RANGE = ("2026-12-24T13:00:00Z", "2026-12-24T13:10:00Z")


def run(command, label):
    print(f"$ {shlex.join(map(str, command))}", flush=True)
    result = subprocess.run(command, cwd=ROOT, capture_output=True, encoding="utf-8")
    print(f"[{label}] exit={result.returncode}", flush=True)
    if result.returncode:
        raise RuntimeError(
            f"{label} failed: stdout={result.stdout!r} stderr={result.stderr!r}"
        )
    return result


def resolve_binary(argument):
    if argument is not None:
        binary = argument.resolve()
        if not binary.is_file():
            raise FileNotFoundError(f"未找到 Spacehound 可执行文件：{binary}")
        return binary

    run(["cargo", "build", "--locked", "--offline", "--bin", "spacehound"], "build")
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    if not target.is_absolute():
        target = ROOT / target
    binary = (target / "debug" / "spacehound").resolve()
    if not binary.is_file():
        raise FileNotFoundError(f"未找到已构建的 Spacehound 可执行文件：{binary}")
    return binary


def command_for(binary, time_range, calendar=None):
    command = [
        str(binary), "pass-windows", str(FIXTURE),
        "--latitude", LATITUDE, "--longitude", LONGITUDE,
        "--start", time_range[0], "--end", time_range[1],
    ]
    if calendar is not None:
        command.extend(("--ics", str(calendar)))
    return command


def parse_rows(output):
    lines = output.splitlines()
    header = "目标ID\t目标名称\t开始\t结束\t峰值仰角(°)\t距离(km)"
    if lines.count(header) != 1:
        raise AssertionError(f"missing unique query header: {output!r}")
    rows = []
    for line in lines[lines.index(header) + 1 :]:
        if not line or line == "无匹配过境窗口":
            continue
        fields = line.split("\t")
        if len(fields) != 6:
            raise AssertionError(f"malformed query row: {line!r}")
        rows.append(tuple(fields))
    if not rows and "无匹配过境窗口" not in lines:
        raise AssertionError("empty query omitted its no-match notice")
    return rows


def parse_ics(path):
    raw = path.read_bytes()
    if not raw.startswith(b"BEGIN:VCALENDAR\r\n") or not raw.endswith(b"END:VCALENDAR\r\n"):
        raise AssertionError("calendar is missing CRLF-delimited VCALENDAR boundaries")
    stripped = raw.replace(b"\r\n", b"")
    if b"\r" in stripped or b"\n" in stripped:
        raise AssertionError("calendar contains a non-CRLF line ending")

    logical = []
    for line in raw.decode("utf-8").split("\r\n")[:-1]:
        if line.startswith((" ", "\t")):
            if not logical:
                raise AssertionError("calendar starts with an orphan folded line")
            logical[-1] += line[1:]
        else:
            logical.append(line)
    if not logical or logical[0] != "BEGIN:VCALENDAR":
        raise AssertionError("invalid VCALENDAR opening")
    events = []
    event = None
    closed = False
    for line in logical[1:]:
        if closed:
            raise AssertionError("content follows END:VCALENDAR")
        if line == "BEGIN:VEVENT":
            if event is not None:
                raise AssertionError("nested VEVENT")
            event = {}
        elif line == "END:VEVENT":
            if event is None:
                raise AssertionError("END:VEVENT without BEGIN:VEVENT")
            events.append(event)
            event = None
        elif line == "END:VCALENDAR":
            if event is not None:
                raise AssertionError("VCALENDAR ended inside VEVENT")
            closed = True
        elif line.startswith(("BEGIN:", "END:")):
            raise AssertionError(f"unsupported component line: {line!r}")
        elif event is not None:
            name, separator, value = line.partition(":")
            if not separator:
                raise AssertionError(f"malformed content line: {line!r}")
            name = name.split(";", 1)[0].upper()
            if not name or name in event:
                raise AssertionError(f"empty or duplicate event property: {line!r}")
            event[name] = value
    if not closed or "VERSION:2.0" not in logical:
        raise AssertionError("calendar is missing END:VCALENDAR or VERSION:2.0")
    return events


def unescape_text(value):
    output = []
    index = 0
    while index < len(value):
        if value[index] == "\\" and index + 1 < len(value):
            next_char = value[index + 1]
            output.append("\n" if next_char in "nN" else next_char)
            index += 2
        else:
            output.append(value[index])
            index += 1
    return "".join(output)


def ics_time(value):
    normalized = value[:-1] + "+00:00" if value.endswith("Z") else value
    timestamp = datetime.fromisoformat(normalized)
    if timestamp.tzinfo is None:
        raise AssertionError(f"timestamp is not timezone-aware: {value!r}")
    return timestamp.astimezone(timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def verify_export(calendar, rows, captured_at, require_directions=False):
    events = parse_ics(calendar)
    if len(events) != len(rows):
        raise AssertionError(f"ICS event count {len(events)} != query row count {len(rows)}")
    rows_by_key = {(row[0], row[2], row[3]): row for row in rows}
    if len(rows_by_key) != len(rows):
        raise AssertionError("query contains duplicate pass identities")
    uids = {}
    for event in events:
        required = ("UID", "DTSTAMP", "DTSTART", "DTEND", "SUMMARY", "DESCRIPTION")
        if any(name not in event for name in required):
            raise AssertionError(f"event is missing a required property: {event!r}")
        lines = unescape_text(event["DESCRIPTION"]).split("\n")
        target = next((line.removeprefix("目标ID：") for line in lines if line.startswith("目标ID：")), None)
        window = next((line.removeprefix("窗口：") for line in lines if line.startswith("窗口：")), None)
        if target is None or window is None:
            raise AssertionError("event description is missing pass identity")
        start, separator, end = window.partition(" 至 ")
        key = (target, start, end)
        row = rows_by_key.get(key)
        if not separator or row is None:
            raise AssertionError(f"ICS contains an unexpected pass: {key!r}")
        if event["DTSTAMP"] != ics_time(captured_at):
            raise AssertionError(f"incorrect UTC DTSTAMP for {key!r}")
        if event["DTSTART"] != ics_time(row[2]) or event["DTEND"] != ics_time(row[3]):
            raise AssertionError(f"incorrect UTC DTSTART/DTEND for {key!r}")
        if not event["DTSTART"].endswith("Z") or not event["DTEND"].endswith("Z"):
            raise AssertionError(f"non-UTC DTSTART/DTEND for {key!r}")
        if unescape_text(event["SUMMARY"]) != f"过境：{row[1]}":
            raise AssertionError(f"incorrect summary for {key!r}")
        if not event["UID"] or key in uids:
            raise AssertionError(f"empty UID or duplicate event: {key!r}")
        if require_directions:
            if start[:10] == end[:10]:
                raise AssertionError("cross-day fixture window no longer crosses UTC midnight")
            if "方向约定：真北为0°，向东顺时针；地平线仰角0°，天顶90°。" not in lines:
                raise AssertionError("event is missing the direction convention")
            for role in ("起点", "最高点", "终点"):
                point = next((line for line in lines if line.startswith(f"{role}（UTC）：")), None)
                if point is None or "方位角 " not in point or "仰角 " not in point:
                    raise AssertionError(f"event is missing {role} direction fields")
        uids[key] = event["UID"]
    if set(uids) != set(rows_by_key):
        raise AssertionError("ICS omitted one or more query rows")
    return uids


def exercise(binary, time_range, calendar, captured_at, require_directions=False):
    rows = parse_rows(run(command_for(binary, time_range), "query").stdout)
    export = run(command_for(binary, time_range, calendar), "ICS export")
    if export.stdout:
        raise AssertionError(f"ICS export unexpectedly wrote stdout: {export.stdout!r}")
    if "过境窗口日历已写入：" not in export.stderr:
        raise AssertionError(f"ICS export omitted its success notice: {export.stderr!r}")
    if not rows and "无匹配过境窗口" not in export.stderr:
        raise AssertionError("empty ICS export omitted its no-match notice")
    return rows, verify_export(calendar, rows, captured_at, require_directions)


def main():
    parser = argparse.ArgumentParser(description="验证离线过境窗口查询与 iCalendar 导出")
    parser.add_argument("--binary", type=Path, help="指定已构建的 Spacehound 可执行文件")
    args = parser.parse_args()
    fixture = json.loads(FIXTURE.read_text(encoding="utf-8"))
    binary = resolve_binary(args.binary)
    with TemporaryDirectory(prefix="spacehound pass calendar ") as directory:
        scratch = Path(directory)
        first = scratch / "first export.ics"
        repeated = scratch / "repeated export.ics"
        empty = scratch / "empty export.ics"
        rows, first_uids = exercise(binary, CROSS_DAY_RANGE, first, fixture["captured_at"], True)
        if len(rows) != 1 or rows[0][2:4] != (
            "2026-12-23T23:55:00Z", "2026-12-24T00:05:00Z"
        ):
            raise AssertionError(f"跨日样例未生成预期过境窗口：{rows!r}")
        _, repeated_uids = exercise(binary, CROSS_DAY_RANGE, repeated, fixture["captured_at"], True)
        if first_uids != repeated_uids:
            raise AssertionError("重复导出后日历事件 UID 不稳定")
        empty_rows, empty_uids = exercise(binary, EMPTY_RANGE, empty, fixture["captured_at"])
        if empty_rows or empty_uids or parse_ics(empty):
            raise AssertionError("无匹配查询意外导出了日历事件")
    print("通过：查询与日历逐项对应、UTC 跨日时间、三点方位、UID 稳定性及空日历")


if __name__ == "__main__":
    main()
