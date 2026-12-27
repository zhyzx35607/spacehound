use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "spacehound-pointing-guide-cli-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    fn catalog(&self, contents: &str) -> PathBuf {
        let path = self.0.join("离线目标.json");
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_query(input: &Path, start: &str, end: &str, arguments: &[&str]) -> Output {
    run_query_at(input, "0", "0", start, end, arguments, None)
}

fn run_query_at(
    input: &Path,
    latitude: &str,
    longitude: &str,
    start: &str,
    end: &str,
    arguments: &[&str],
    timezone: Option<&str>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_spacehound"));
    command
        .arg("pass-windows")
        .arg(input)
        .args([
            "--latitude",
            latitude,
            "--longitude",
            longitude,
            "--start",
            start,
            "--end",
            end,
        ])
        .args(arguments);
    if let Some(timezone) = timezone {
        command.env("TZ", timezone);
    }
    command.output().unwrap()
}

fn successful_stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn legacy_catalog() -> &'static str {
    r#"{
        "captured_at":"2026-12-23T00:00:00Z",
        "targets":[{
            "id":"guide",
            "name":"离线指引星",
            "orbit":{},
            "pass_windows":[{
                "start":"2026-12-23T10:00:00Z",
                "end":"2026-12-23T10:02:00Z",
                "latitude_deg":0,
                "longitude_deg":0,
                "max_elevation_deg":89
            }]
        }]
    }"#
}

fn equatorial_trajectory_catalog() -> &'static str {
    r#"{
        "captured_at":"2026-12-23T00:00:00Z",
        "targets":[{
            "id":"guide-track",
            "name":"带轨迹指引星",
            "orbit":{},
            "pass_windows":[{
                "start":"2026-12-23T10:00:00Z",
                "end":"2026-12-23T10:03:00Z",
                "latitude_deg":0,
                "longitude_deg":0,
                "max_elevation_deg":89,
                "track":[
                    {"time":"2026-12-23T10:00:00Z","x_km":6878.137,"y_km":-500,"z_km":500},
                    {"time":"2026-12-23T10:03:00Z","x_km":6878.137,"y_km":1500,"z_km":500}
                ]
            }]
        }]
    }"#
}

fn non_equatorial_trajectory_catalog() -> &'static str {
    r#"{
        "captured_at":"2026-12-23T00:00:00Z",
        "targets":[{
            "id":"guide-non-equatorial",
            "name":"非赤道指引星",
            "orbit":{},
            "pass_windows":[{
                "start":"2026-12-23T10:00:00Z",
                "end":"2026-12-23T10:03:00Z",
                "latitude_deg":45,
                "longitude_deg":90,
                "max_elevation_deg":89,
                "track":[
                    {"time":"2026-12-23T10:00:00Z","x_km":500,"y_km":4517.590878848931,"z_km":5194.455190052468},
                    {"time":"2026-12-23T10:03:00Z","x_km":-1500,"y_km":4517.590878848931,"z_km":5194.455190052468}
                ]
            }]
        }]
    }"#
}

fn offset_trajectory_catalog() -> &'static str {
    r#"{
        "captured_at":"2026-12-23T08:00:00+08:00",
        "targets":[{
            "id":"guide-track",
            "name":"带轨迹指引星",
            "orbit":{},
            "pass_windows":[{
                "start":"2026-12-23T18:00:00+08:00",
                "end":"2026-12-23T18:03:00+08:00",
                "latitude_deg":0,
                "longitude_deg":0,
                "max_elevation_deg":89,
                "track":[
                    {"time":"2026-12-23T18:00:00+08:00","x_km":6878.137,"y_km":-500,"z_km":500},
                    {"time":"2026-12-23T18:03:00+08:00","x_km":6878.137,"y_km":1500,"z_km":500}
                ]
            }]
        }]
    }"#
}

fn pointing_rows(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter(|line| {
            line.starts_with("起点\t")
                || line.starts_with("最高点\t")
                || line.starts_with("逐分钟\t")
                || line.starts_with("终点\t")
        })
        .collect()
}

#[test]
fn ordinary_query_preserves_the_existing_table_and_calendar_outputs() {
    let temp = TempDir::new();
    let input = temp.catalog(legacy_catalog());
    let output = run_query(&input, "2026-12-23T10:00:00Z", "2026-12-23T10:02:00Z", &[]);
    assert!(
        output.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table = successful_stdout(output);
    assert_eq!(
        table,
        concat!(
            "捕获时间：2026-12-23T00:00:00Z\n",
            "查询位置：0, 0\n",
            "查询时间：2026-12-23T10:00:00Z 至 2026-12-23T10:02:00Z\n",
            "目标ID\t目标名称\t开始\t结束\t峰值仰角(°)\t距离(km)\n",
            "guide\t离线指引星\t2026-12-23T10:00:00Z\t2026-12-23T10:02:00Z\t89\t0\n"
        )
    );

    let calendar = successful_stdout(run_query(
        &input,
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:02:00Z",
        &["--ics"],
    ));
    assert!(calendar.starts_with("BEGIN:VCALENDAR\r\n"), "{calendar}");
    assert_eq!(calendar.matches("BEGIN:VEVENT\r\n").count(), 1);
    assert!(
        calendar.contains("DTSTART:20261223T100000Z\r\n"),
        "{calendar}"
    );
    assert!(
        calendar.contains("DTEND:20261223T100200Z\r\n"),
        "{calendar}"
    );
    let unfolded_calendar = calendar.replace("\r\n ", "");
    assert!(
        unfolded_calendar
            .contains("方向指引：窗口未提供轨迹，无法计算起点、最高点与终点的方位角和仰角。"),
        "{unfolded_calendar}"
    );
    assert!(
        !unfolded_calendar.contains("起点（UTC）："),
        "{unfolded_calendar}"
    );
    assert!(
        !unfolded_calendar.contains("最高点（UTC）："),
        "{unfolded_calendar}"
    );
    assert!(
        !unfolded_calendar.contains("终点（UTC）："),
        "{unfolded_calendar}"
    );
}

#[test]
fn pointing_without_trajectory_explains_the_missing_data_instead_of_guessing() {
    let temp = TempDir::new();
    let input = temp.catalog(legacy_catalog());
    let output = run_query(
        &input,
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:02:00Z",
        &["--pointing"],
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let diagnostic = format!("{stdout}\n{stderr}");

    assert!(!output.status.success(), "{diagnostic}");
    assert!(diagnostic.contains("轨迹"), "{diagnostic}");
    assert!(
        diagnostic.contains("缺少") || diagnostic.contains("未提供"),
        "{diagnostic}"
    );
    assert!(!stdout.contains("89"), "{stdout}");
    assert!(!stdout.contains("NaN"), "{stdout}");
}

#[test]
fn pointing_with_track_reports_independent_angles_peak_and_minute_samples() {
    let temp = TempDir::new();
    let input = temp.catalog(equatorial_trajectory_catalog());
    let before = fs::read(&input).unwrap();
    let stdout = successful_stdout(run_query(
        &input,
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:03:00Z",
        &["--pointing"],
    ));
    let after = fs::read(&input).unwrap();

    assert_eq!(before, after);
    assert!(
        stdout.contains("目标ID：guide-track\t目标名称：带轨迹指引星"),
        "{stdout}"
    );
    assert!(
        stdout.contains("窗口：2026-12-23T10:00:00Z 至 2026-12-23T10:03:00Z"),
        "{stdout}"
    );
    assert!(!stdout.contains("89"), "{stdout}");
    assert_eq!(stdout.matches("最高点\t").count(), 1, "{stdout}");
    assert_eq!(
        pointing_rows(&stdout),
        vec![
            "起点\t2026-12-23T10:00:00Z\t西北\t315.00\t35.26",
            "最高点\t2026-12-23T10:00:45Z\t北\t0.00\t45.00",
            "逐分钟\t2026-12-23T10:01:00Z\t北东北\t18.43\t43.49",
            "逐分钟\t2026-12-23T10:02:00Z\t东东北\t59.04\t27.23",
            "终点\t2026-12-23T10:03:00Z\t东东北\t71.57\t17.55",
        ]
    );
}

#[test]
fn pointing_uses_wgs84_reference_coordinates_at_non_equatorial_location() {
    let temp = TempDir::new();
    let input = temp.catalog(non_equatorial_trajectory_catalog());
    let stdout = successful_stdout(run_query_at(
        &input,
        "45",
        "90",
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:03:00Z",
        &["--pointing"],
        None,
    ));

    assert!(stdout.contains("查询位置：45, 90"), "{stdout}");
    assert_eq!(
        pointing_rows(&stdout),
        vec![
            "起点\t2026-12-23T10:00:00Z\t西北\t315.00\t35.26",
            "最高点\t2026-12-23T10:00:45Z\t北\t0.00\t45.00",
            "逐分钟\t2026-12-23T10:01:00Z\t北东北\t18.43\t43.49",
            "逐分钟\t2026-12-23T10:02:00Z\t东东北\t59.04\t27.23",
            "终点\t2026-12-23T10:03:00Z\t东东北\t71.57\t17.55",
        ]
    );
}

#[test]
fn pointing_keeps_start_peak_and_end_for_a_window_shorter_than_one_minute() {
    let temp = TempDir::new();
    let input = temp.catalog(
        &equatorial_trajectory_catalog()
            .replace("10:03:00", "10:00:10")
            .replace("1500", "500"),
    );
    let stdout = successful_stdout(run_query(
        &input,
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:00:10Z",
        &["--pointing"],
    ));

    assert_eq!(
        pointing_rows(&stdout),
        vec![
            "起点\t2026-12-23T10:00:00Z\t西北\t315.00\t35.26",
            "最高点\t2026-12-23T10:00:05Z\t北\t0.00\t45.00",
            "终点\t2026-12-23T10:00:10Z\t东北\t45.00\t35.26",
        ]
    );
    assert!(!stdout.contains("逐分钟\t"), "{stdout}");
}

#[test]
fn pointing_normalizes_offsets_and_ignores_the_host_timezone() {
    let temp = TempDir::new();
    let z_input = temp.catalog(equatorial_trajectory_catalog());
    let z_honolulu = successful_stdout(run_query_at(
        &z_input,
        "0",
        "0",
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:03:00Z",
        &["--pointing"],
        Some("Pacific/Honolulu"),
    ));
    let z_tokyo = successful_stdout(run_query_at(
        &z_input,
        "0",
        "0",
        "2026-12-23T10:00:00Z",
        "2026-12-23T10:03:00Z",
        &["--pointing"],
        Some("Asia/Tokyo"),
    ));

    let offset_input = temp.catalog(offset_trajectory_catalog());
    let offset = successful_stdout(run_query_at(
        &offset_input,
        "0",
        "0",
        "2026-12-23T18:00:00+08:00",
        "2026-12-23T18:03:00+08:00",
        &["--pointing"],
        Some("Asia/Tokyo"),
    ));

    assert_eq!(pointing_rows(&z_honolulu), pointing_rows(&z_tokyo));
    assert_eq!(pointing_rows(&z_honolulu), pointing_rows(&offset));
    assert_eq!(
        pointing_rows(&offset)[1],
        "最高点\t2026-12-23T10:00:45Z\t北\t0.00\t45.00"
    );
}

#[test]
fn pointing_with_no_matching_pass_is_a_successful_empty_result() {
    let temp = TempDir::new();
    let input = temp.catalog(legacy_catalog());
    let stdout = successful_stdout(run_query(
        &input,
        "2026-12-24T10:00:00Z",
        "2026-12-24T10:02:00Z",
        &["--pointing"],
    ));

    assert!(stdout.contains("无匹配过境窗口"), "{stdout}");
    assert!(!stdout.contains("guide\t"), "{stdout}");
    assert!(!stdout.contains("NaN"), "{stdout}");
}
