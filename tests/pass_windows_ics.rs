use spacehound::pass_windows::{parse_catalog, pointing_guide, query, render_ics, PassQuery};

fn report_with_window() -> spacehound::pass_windows::PassReport {
    report_with_settings(
        "2026-12-23T00:00:00Z",
        "2026-12-22T00:00:00Z",
        "2026-12-24T00:00:00Z",
        10.0,
        42.5,
        None,
    )
}

fn report_with_settings(
    captured_at: &str,
    query_start: &str,
    query_end: &str,
    window_radius: f64,
    max_elevation: f64,
    radius_override: Option<f64>,
) -> spacehound::pass_windows::PassReport {
    let catalog = parse_catalog(&format!(
        r#"{{
            "captured_at":"{captured_at}",
            "targets":[{{
                "id":"iss",
                "name":"国际空间站",
                "orbit":{{}},
                "pass_windows":[{{
                    "start":"2026-12-23T09:00:00+08:00",
                    "end":"2026-12-23T09:15:30+08:00",
                    "latitude_deg":31.2304,
                    "longitude_deg":121.4737,
                    "radius_km":{window_radius},
                    "max_elevation_deg":{max_elevation}
                }}]
            }}]
        }}"#
    ))
    .unwrap();
    query(
        &catalog,
        &PassQuery {
            latitude_deg: 31.2304,
            longitude_deg: 121.4737,
            start: query_start.to_owned(),
            end: query_end.to_owned(),
            target_id: None,
            radius_km: radius_override,
        },
    )
    .unwrap()
}

fn report_with_track() -> spacehound::pass_windows::PassReport {
    let catalog = parse_catalog(
        r#"{
            "captured_at":"2026-12-23T00:00:00Z",
            "targets":[{
                "id":"iss",
                "name":"带轨迹目标",
                "orbit":{},
                "pass_windows":[{
                    "start":"2026-12-23T18:00:00+08:00",
                    "end":"2026-12-23T18:03:00+08:00",
                    "latitude_deg":0,
                    "longitude_deg":0,
                    "radius_km":10,
                    "max_elevation_deg":45,
                    "track":[
                        {"time":"2026-12-23T18:00:00+08:00","x_km":6878.137,"y_km":-500,"z_km":500},
                        {"time":"2026-12-23T18:03:00+08:00","x_km":6878.137,"y_km":1500,"z_km":500}
                    ]
                }]
            }]
        }"#,
    )
    .unwrap();
    query(
        &catalog,
        &PassQuery {
            latitude_deg: 0.0,
            longitude_deg: 0.0,
            start: "2026-12-23T10:00:00Z".to_owned(),
            end: "2026-12-23T10:03:00Z".to_owned(),
            target_id: None,
            radius_km: None,
        },
    )
    .unwrap()
}

fn report_with_long_track() -> spacehound::pass_windows::PassReport {
    let catalog = parse_catalog(
        r#"{
            "captured_at":"2026-12-23T00:00:00Z",
            "targets":[{
                "id":"long-window",
                "name":"长窗口目标",
                "orbit":{},
                "pass_windows":[{
                    "start":"2026-12-23T00:00:00Z",
                    "end":"2027-03-03T00:00:00Z",
                    "latitude_deg":0,
                    "longitude_deg":0,
                    "radius_km":10,
                    "max_elevation_deg":45,
                    "track":[
                        {"time":"2026-12-23T00:00:00Z","x_km":6878.137,"y_km":-500,"z_km":500},
                        {"time":"2027-03-03T00:00:00Z","x_km":6878.137,"y_km":1500,"z_km":500}
                    ]
                }]
            }]
        }"#,
    )
    .unwrap();
    query(
        &catalog,
        &PassQuery {
            latitude_deg: 0.0,
            longitude_deg: 0.0,
            start: "2026-12-23T00:00:00Z".to_owned(),
            end: "2027-03-03T00:00:00Z".to_owned(),
            target_id: None,
            radius_km: None,
        },
    )
    .unwrap()
}

fn description_text(calendar: &str) -> String {
    let unfolded = calendar.replace("\r\n ", "");
    unfolded
        .lines()
        .find_map(|line| line.strip_prefix("DESCRIPTION:"))
        .expect("VEVENT should include a DESCRIPTION")
        .replace("\\n", "\n")
}

fn uid_lines(calendar: &str) -> Vec<&str> {
    calendar
        .lines()
        .filter(|line| line.starts_with("UID:"))
        .collect()
}

#[test]
fn renders_utc_event_fields_and_chinese_pass_details() {
    let calendar = render_ics(&report_with_window()).unwrap();

    assert!(calendar.starts_with("BEGIN:VCALENDAR\r\n"), "{calendar:?}");
    assert!(calendar.ends_with("END:VCALENDAR\r\n"), "{calendar:?}");
    assert!(
        !calendar.replace("\r\n", "").contains('\n'),
        "ICS output must use CRLF line endings: {calendar:?}"
    );
    assert!(calendar.contains("VERSION:2.0\r\n"), "{calendar:?}");
    assert!(
        calendar.contains("DTSTART:20261223T010000Z\r\n"),
        "offset timestamp should be normalized to UTC: {calendar:?}"
    );
    assert!(
        calendar.contains("DTEND:20261223T011530Z\r\n"),
        "offset timestamp should be normalized to UTC: {calendar:?}"
    );

    let description = description_text(&calendar);
    assert!(description.contains("国际空间站"), "{description}");
    assert!(description.contains("31.2304"), "{description}");
    assert!(description.contains("121.4737"), "{description}");
    assert!(description.contains("42.5"), "{description}");
    assert!(
        description.contains("窗口：2026-12-23T01:00:00Z 至 2026-12-23T01:15:30Z"),
        "window description should use UTC: {description}"
    );
    assert!(
        description
            .contains("方向指引：窗口未提供轨迹，无法计算起点、最高点与终点的方位角和仰角。"),
        "missing trajectories should be explained without blocking export: {description}"
    );
}

#[test]
fn description_includes_start_peak_and_end_pointing_details_in_utc() {
    let calendar = render_ics(&report_with_track()).unwrap();
    let description = description_text(&calendar);

    assert!(
        description.contains("方向约定：真北为0°，向东顺时针；地平线仰角0°，天顶90°。"),
        "description should define angle conventions: {description}"
    );
    assert!(
        description.contains("窗口：2026-12-23T10:00:00Z 至 2026-12-23T10:03:00Z"),
        "window description should use UTC: {description}"
    );
    assert!(
        description
            .contains("起点（UTC）：2026-12-23T10:00:00Z，西北，方位角 315.00°，仰角 35.26°"),
        "description should include the starting direction: {description}"
    );
    assert!(
        description.contains("最高点（UTC）：2026-12-23T10:00:45Z，北，方位角 0.00°，仰角 45.00°"),
        "description should include the peak direction: {description}"
    );
    assert!(
        description
            .contains("终点（UTC）：2026-12-23T10:03:00Z，东东北，方位角 71.57°，仰角 17.55°"),
        "description should include the ending direction: {description}"
    );
    assert!(
        !description.contains("逐分钟"),
        "calendar details should only include the three requested stages: {description}"
    );
}

#[test]
fn long_calendar_windows_only_sample_the_three_pointing_stages() {
    let report = report_with_long_track();
    assert!(
        pointing_guide(
            &report.windows[0],
            report.query.latitude_deg,
            report.query.longitude_deg
        )
        .unwrap_err()
        .contains("逐分钟方向采样不能超过 100000 条"),
        "the interactive minute-by-minute guide should retain its sample limit"
    );

    let calendar = render_ics(&report).unwrap();
    let description = description_text(&calendar);
    assert!(description.contains("起点（UTC）："), "{description}");
    assert!(description.contains("最高点（UTC）："), "{description}");
    assert!(description.contains("终点（UTC）："), "{description}");
}

#[test]
fn event_uid_is_stable_for_the_same_report() {
    let first = render_ics(&report_with_window()).unwrap();
    let second = render_ics(&report_with_window()).unwrap();
    assert_eq!(uid_lines(&first), uid_lines(&second));
    assert_eq!(uid_lines(&first).len(), 1, "one UID is expected per event");
    assert!(!uid_lines(&first)[0].trim_start_matches("UID:").is_empty());
}

#[test]
fn duplicate_pass_windows_are_rejected_before_export() {
    let mut report = report_with_window();
    report.windows.push(report.windows[0].clone());

    let error = render_ics(&report).unwrap_err();

    assert!(
        error.contains("UID 重复，已中止日历导出"),
        "unexpected error: {error}"
    );
}

#[test]
fn event_uid_ignores_capture_time_query_bounds_and_display_metadata() {
    let baseline = render_ics(&report_with_window()).unwrap();
    let baseline_uid = uid_lines(&baseline);

    let changed_capture_time = render_ics(&report_with_settings(
        "2026-12-24T08:00:00Z",
        "2026-12-22T00:00:00Z",
        "2026-12-24T00:00:00Z",
        10.0,
        42.5,
        None,
    ))
    .unwrap();
    assert_eq!(uid_lines(&changed_capture_time), baseline_uid);

    let changed_query_bounds = render_ics(&report_with_settings(
        "2026-12-23T00:00:00Z",
        "2026-12-23T00:00:00Z",
        "2026-12-23T02:00:00Z",
        10.0,
        42.5,
        None,
    ))
    .unwrap();
    assert_eq!(uid_lines(&changed_query_bounds), baseline_uid);

    let changed_display_metadata = render_ics(&report_with_settings(
        "2026-12-23T00:00:00Z",
        "2026-12-22T00:00:00Z",
        "2026-12-24T00:00:00Z",
        75.0,
        8.0,
        Some(20.0),
    ))
    .unwrap();
    assert_eq!(uid_lines(&changed_display_metadata), baseline_uid);
}

#[test]
fn event_uid_distinguishes_subsecond_timestamps() {
    let mut baseline = report_with_window();
    let mut equivalent_utc = baseline.clone();
    equivalent_utc.windows[0].start = "2026-12-23T01:00:00Z".to_owned();
    equivalent_utc.windows[0].end = "2026-12-23T01:15:30Z".to_owned();
    assert_eq!(
        uid_lines(&render_ics(&baseline).unwrap()),
        uid_lines(&render_ics(&equivalent_utc).unwrap()),
        "equivalent offset representations should have the same UID"
    );

    baseline.windows[0].start = "2026-12-23T01:00:00.100Z".to_owned();
    let mut different_fraction = baseline.clone();
    different_fraction.windows[0].start = "2026-12-23T01:00:00.900Z".to_owned();
    let first_calendar = render_ics(&baseline).unwrap();
    let second_calendar = render_ics(&different_fraction).unwrap();

    assert_ne!(uid_lines(&first_calendar), uid_lines(&second_calendar));
    assert!(
        first_calendar.contains("DTSTART:20261223T010000Z\r\n"),
        "fractional input should still render a whole-second RFC 5545 date-time"
    );
    assert!(
        second_calendar.contains("DTSTART:20261223T010000Z\r\n"),
        "fractional input should still render a whole-second RFC 5545 date-time"
    );
}

#[test]
fn empty_report_renders_a_valid_empty_calendar() {
    let catalog = parse_catalog(
        r#"{
            "captured_at":"2026-12-23T00:00:00Z",
            "targets":[{"id":"no-pass","name":"无窗口目标","orbit":{}}]
        }"#,
    )
    .unwrap();
    let report = query(
        &catalog,
        &PassQuery {
            latitude_deg: 0.0,
            longitude_deg: 0.0,
            start: "2026-12-23T00:00:00Z".to_owned(),
            end: "2026-12-23T01:00:00Z".to_owned(),
            target_id: None,
            radius_km: None,
        },
    )
    .unwrap();
    let calendar = render_ics(&report).unwrap();

    assert!(calendar.starts_with("BEGIN:VCALENDAR\r\n"), "{calendar:?}");
    assert!(calendar.ends_with("END:VCALENDAR\r\n"), "{calendar:?}");
    assert!(!calendar.contains("BEGIN:VEVENT"), "{calendar:?}");
    assert!(!calendar.contains("END:VEVENT"), "{calendar:?}");
}

#[test]
fn rejects_timestamps_outside_the_rfc5545_utc_year_range() {
    for timestamp in [
        "0000-01-01T00:00:00Z",
        "0001-01-01T00:00:00+23:00",
        "9999-12-31T23:59:59-23:00",
    ] {
        let catalog = format!(
            r#"{{
                "captured_at":"2026-12-23T00:00:00Z",
                "targets":[{{
                    "id":"iss",
                    "name":"国际空间站",
                    "orbit":{{}},
                    "pass_windows":[{{
                        "start":"{timestamp}",
                        "end":"{timestamp}",
                        "latitude_deg":0,
                        "longitude_deg":0
                    }}]
                }}]
            }}"#
        );
        assert!(
            parse_catalog(&catalog).is_err(),
            "timestamp should be rejected: {timestamp}"
        );
    }
}

#[test]
fn rejects_invalid_capture_time_before_rendering_dtstamp() {
    let catalog = parse_catalog(
        r#"{
            "captured_at":"0001-01-01T00:00:00+23:00",
            "targets":[]
        }"#,
    )
    .unwrap();
    let result = query(
        &catalog,
        &PassQuery {
            latitude_deg: 0.0,
            longitude_deg: 0.0,
            start: "2026-12-23T00:00:00Z".to_owned(),
            end: "2026-12-23T01:00:00Z".to_owned(),
            target_id: None,
            radius_km: None,
        },
    );

    assert!(result.is_err());
}

#[test]
fn renderer_returns_an_error_for_malformed_public_reports() {
    let mut invalid_capture_time = report_with_window();
    invalid_capture_time.captured_at = "not a timestamp".to_owned();
    assert!(render_ics(&invalid_capture_time).is_err());

    let mut invalid_window_time = report_with_window();
    invalid_window_time.windows[0].end = "not a timestamp".to_owned();
    assert!(render_ics(&invalid_window_time).is_err());
}
