//! Query precomputed satellite pass windows by observer location and time.
//!
//! A pass-window catalog has the same top-level shape as a target scan.  Each
//! target may additionally contain a `pass_windows` array.  `passes` is
//! accepted as a backwards-compatible alias for that array.  This module does
//! not propagate the pass-window fields into [`crate::target_scan_diff::Target`]
//! because the scan-diff command intentionally compares orbital parameters
//! only.

use crate::target_scan_diff::{parse_scan, Target};
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// One precomputed interval during which a target is visible from a location.
#[derive(Clone, Debug, PartialEq)]
pub struct PassWindow {
    /// Inclusive interval start in an ISO-8601 UTC representation.
    pub start: String,
    /// Inclusive interval end in an ISO-8601 UTC representation.
    pub end: String,
    /// Latitude associated with this window's observer location.
    pub latitude_deg: f64,
    /// Longitude associated with this window's observer location.
    pub longitude_deg: f64,
    /// Radius around the associated location for which this window is valid.
    pub radius_km: f64,
    /// Maximum elevation reached during the pass, when supplied.
    pub max_elevation_deg: Option<f64>,
    pub track: Vec<TrackPoint>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackPoint {
    pub time: String,
    pub x_km: f64,
    pub y_km: f64,
    pub z_km: f64,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PointingRole {
    Start,
    Peak,
    Minute,
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PointingSample {
    pub role: PointingRole,
    pub time: String,
    pub azimuth_deg: Option<f64>,
    pub elevation_deg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PointingGuide {
    pub samples: Vec<PointingSample>,
}

impl PassWindow {
    /// Compatibility accessors for callers that use the older `*_at` names.
    pub fn start_at(&self) -> &str {
        &self.start
    }

    /// Compatibility accessors for callers that use the older `*_at` names.
    pub fn end_at(&self) -> &str {
        &self.end
    }
}

/// A target and its precomputed pass windows.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogTarget {
    pub id: String,
    pub name: String,
    pub orbit: BTreeMap<String, Number>,
    pub windows: Vec<PassWindow>,
}

impl CatalogTarget {
    fn from_target(target: &Target, windows: Vec<PassWindow>) -> Self {
        Self {
            id: target.id.clone(),
            name: target.name.clone(),
            orbit: target.orbit.clone(),
            windows,
        }
    }
}

/// A target scan together with its optional pass-window records.
#[derive(Clone, Debug, PartialEq)]
pub struct PassCatalog {
    pub captured_at: String,
    pub targets: BTreeMap<String, CatalogTarget>,
}

/// Query constraints for [`query`].  Time bounds and the interval endpoints
/// in a catalog are inclusive.
#[derive(Clone, Debug, PartialEq)]
pub struct PassQuery {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub start: String,
    pub end: String,
    pub target_id: Option<String>,
    /// Override each window's radius when supplied.  Without an override the
    /// radius stored on each window is used.
    pub radius_km: Option<f64>,
}

/// A matching window with target identity and the computed observer distance.
#[derive(Clone, Debug, PartialEq)]
pub struct PassMatch {
    pub target_id: String,
    pub target_name: String,
    pub start: String,
    pub end: String,
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub radius_km: f64,
    pub max_elevation_deg: Option<f64>,
    pub distance_km: f64,
    pub track: Vec<TrackPoint>,
}

impl PassMatch {
    pub fn start_at(&self) -> &str {
        &self.start
    }

    pub fn end_at(&self) -> &str {
        &self.end
    }
}

/// Stable result of applying a [`PassQuery`] to a [`PassCatalog`].
#[derive(Clone, Debug, PartialEq)]
pub struct PassReport {
    pub captured_at: String,
    pub query: PassQuery,
    pub windows: Vec<PassMatch>,
}

/// Short aliases make the module convenient beside `orbit_filter`'s `Report`
/// type while retaining the more descriptive public names above.
pub type Catalog = PassCatalog;
pub type Query = PassQuery;
pub type Report = PassReport;

/// Read and parse a pass-window catalog JSON file.
pub fn load_catalog(path: impl AsRef<Path>) -> Result<PassCatalog, String> {
    let path = path.as_ref();
    let input = fs::read_to_string(path)
        .map_err(|error| format!("无法读取过境窗口文件 {}：{error}", path.display()))?;
    parse_catalog(&input)
}

/// Parse a pass-window catalog from JSON text.
pub fn parse_catalog(input: &str) -> Result<PassCatalog, String> {
    // Keep target schema validation in one place with scan-diff.  Parsing the
    // raw value a second time is necessary because scan-diff intentionally
    // ignores pass-window metadata.
    let scan = parse_scan(input)?;
    let value: Value = serde_json::from_str(input)
        .map_err(|error| format!("target scan JSON parse failed: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "target scan must be a JSON object".to_owned())?;
    let targets = object
        .get("targets")
        .and_then(Value::as_array)
        .ok_or_else(|| "target scan field targets must be an array".to_owned())?;

    let mut parsed_targets = BTreeMap::new();
    for (index, value) in targets.iter().enumerate() {
        let context = format!("targets[{index}]");
        let target_object = value
            .as_object()
            .ok_or_else(|| format!("{context} must be an object"))?;
        let id = target_object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{context} field id must be a string"))?;
        let target = scan
            .targets
            .get(id)
            .ok_or_else(|| format!("{context} target {id:?} was not parsed"))?;
        let windows = parse_target_windows(target_object, &context)?;
        parsed_targets.insert(id.to_owned(), CatalogTarget::from_target(target, windows));
    }

    Ok(PassCatalog {
        captured_at: scan.captured_at,
        targets: parsed_targets,
    })
}

/// Return all windows that overlap the query's inclusive interval and cover
/// its observer location.
pub fn query(catalog: &PassCatalog, criteria: &PassQuery) -> Result<PassReport, String> {
    parse_timestamp(&catalog.captured_at).map_err(|error| format!("捕获时间无效：{error}"))?;
    let query_start =
        parse_timestamp(&criteria.start).map_err(|error| format!("查询开始时间无效：{error}"))?;
    let query_end =
        parse_timestamp(&criteria.end).map_err(|error| format!("查询结束时间无效：{error}"))?;
    validate_query(criteria, query_start, query_end)?;

    let mut matches = Vec::new();
    for (target_id, target) in &catalog.targets {
        if criteria
            .target_id
            .as_deref()
            .is_some_and(|wanted| wanted != target_id)
        {
            continue;
        }
        for window in &target.windows {
            let window_start = parse_timestamp(&window.start)
                .map_err(|error| format!("目标 {target_id:?} 的开始时间无效：{error}"))?;
            let window_end = parse_timestamp(&window.end)
                .map_err(|error| format!("目标 {target_id:?} 的结束时间无效：{error}"))?;
            if window_end < query_start || window_start > query_end {
                continue;
            }
            let allowed_radius = criteria.radius_km.unwrap_or(window.radius_km);
            let distance_km = great_circle_distance_km(
                criteria.latitude_deg,
                criteria.longitude_deg,
                window.latitude_deg,
                window.longitude_deg,
            );
            if distance_km > allowed_radius {
                continue;
            }
            matches.push(PassMatch {
                target_id: target.id.clone(),
                target_name: target.name.clone(),
                start: window.start.clone(),
                end: window.end.clone(),
                latitude_deg: window.latitude_deg,
                longitude_deg: window.longitude_deg,
                radius_km: allowed_radius,
                max_elevation_deg: window.max_elevation_deg,
                distance_km,
                track: window.track.clone(),
            });
        }
    }
    matches.sort_by(|left, right| {
        parse_timestamp(&left.start)
            .expect("catalog timestamps are validated during parsing")
            .cmp(&parse_timestamp(&right.start).expect("catalog timestamps are validated"))
            .then_with(|| left.target_id.cmp(&right.target_id))
            .then_with(|| {
                parse_timestamp(&left.end)
                    .expect("catalog timestamps are validated")
                    .cmp(&parse_timestamp(&right.end).expect("catalog timestamps are validated"))
            })
    });

    Ok(PassReport {
        captured_at: catalog.captured_at.clone(),
        query: criteria.clone(),
        windows: matches,
    })
}

/// Alias for callers that use the filtering terminology used by
/// `orbit_filter`.
pub fn filter(catalog: &PassCatalog, criteria: &PassQuery) -> Result<PassReport, String> {
    query(catalog, criteria)
}

/// Render a report as a Chinese tab-separated table suitable for terminal
/// output and simple downstream processing.
pub fn render(report: &PassReport) -> String {
    let mut output = String::new();
    writeln!(output, "捕获时间：{}", table_text(&report.captured_at)).unwrap();
    writeln!(
        output,
        "查询位置：{}, {}",
        render_number(report.query.latitude_deg),
        render_number(report.query.longitude_deg)
    )
    .unwrap();
    writeln!(
        output,
        "查询时间：{} 至 {}",
        table_text(&report.query.start),
        table_text(&report.query.end)
    )
    .unwrap();
    output.push_str("目标ID\t目标名称\t开始\t结束\t峰值仰角(°)\t距离(km)\n");
    for window in &report.windows {
        writeln!(
            output,
            "{}\t{}\t{}\t{}\t{}\t{}",
            table_text(&window.target_id),
            table_text(&window.target_name),
            table_text(&window.start),
            table_text(&window.end),
            window
                .max_elevation_deg
                .map(render_number)
                .unwrap_or_else(|| "-".to_owned()),
            render_number(window.distance_km),
        )
        .unwrap();
    }
    if report.windows.is_empty() {
        output.push_str("无匹配过境窗口\n");
    }
    output
}

pub fn pointing_guide(
    window: &PassMatch,
    latitude_deg: f64,
    longitude_deg: f64,
) -> Result<Option<PointingGuide>, String> {
    pointing_guide_impl(window, latitude_deg, longitude_deg, true)
}

fn pointing_guide_impl(
    window: &PassMatch,
    latitude_deg: f64,
    longitude_deg: f64,
    include_minute_samples: bool,
) -> Result<Option<PointingGuide>, String> {
    validate_coordinates(latitude_deg, longitude_deg)
        .map_err(|error| format!("观测位置无效：{error}"))?;
    let start =
        parse_timestamp(&window.start).map_err(|error| format!("窗口开始时间无效：{error}"))?;
    let end = parse_timestamp(&window.end).map_err(|error| format!("窗口结束时间无效：{error}"))?;
    if start > end {
        return Err("窗口开始时间不能晚于结束时间".to_owned());
    }
    if window.track.is_empty() {
        return Ok(None);
    }

    let duration_nanos = timestamp_nanos(end) - timestamp_nanos(start);
    let minute_nanos = 60_000_000_000i128;
    let minute_count = if duration_nanos == 0 {
        0
    } else {
        (duration_nanos - 1) / minute_nanos
    };
    if include_minute_samples && minute_count > 100_000 {
        return Err("窗口过长，逐分钟方向采样不能超过 100000 条".to_owned());
    }

    let track = project_track(window, latitude_deg, longitude_deg, start, end)?;
    let peak = peak_timestamp(&track, start, end)?;
    let mut schedule = vec![
        (start, PointingRole::Start),
        (peak, PointingRole::Peak),
        (end, PointingRole::End),
    ];
    if include_minute_samples {
        for minute in 1..=minute_count {
            let timestamp = timestamp_from_nanos(timestamp_nanos(start) + minute * minute_nanos);
            if timestamp != peak {
                schedule.push((timestamp, PointingRole::Minute));
            }
        }
    }
    schedule.sort_unstable();
    let samples = schedule
        .into_iter()
        .map(|(timestamp, role)| {
            let (azimuth_deg, elevation_deg) = position_angles(position_at(&track, timestamp)?)?;
            Ok(PointingSample {
                role,
                time: format_pointing_timestamp(timestamp),
                azimuth_deg,
                elevation_deg,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Some(PointingGuide { samples }))
}

pub fn render_pointing(report: &PassReport) -> Result<String, String> {
    parse_timestamp(&report.captured_at).map_err(|error| format!("捕获时间无效：{error}"))?;
    let query_start = parse_timestamp(&report.query.start)
        .map_err(|error| format!("查询开始时间无效：{error}"))?;
    let query_end =
        parse_timestamp(&report.query.end).map_err(|error| format!("查询结束时间无效：{error}"))?;
    validate_query(&report.query, query_start, query_end)?;
    let guides = report
        .windows
        .iter()
        .map(|window| {
            pointing_guide(
                window,
                report.query.latitude_deg,
                report.query.longitude_deg,
            )
            .map_err(|error| format!("目标 {:?}：{error}", window.target_id))?
            .ok_or_else(|| format!("目标 {:?} 未提供轨迹，无法计算方向", window.target_id))
        })
        .collect::<Result<Vec<_>, String>>()?;

    let mut output = String::new();
    writeln!(output, "捕获时间：{}", table_text(&report.captured_at)).unwrap();
    writeln!(
        output,
        "查询位置：{}, {}",
        render_number(report.query.latitude_deg),
        render_number(report.query.longitude_deg)
    )
    .unwrap();
    writeln!(
        output,
        "查询时间：{} 至 {}",
        table_text(&report.query.start),
        table_text(&report.query.end)
    )
    .unwrap();
    output.push_str("方向约定：真北为 0°，向东顺时针；地平线为仰角 0°，天顶为 90°。\n");
    output.push_str(
        "计算依据：WGS84 观测海拔按 0 千米，地固坐标轨迹分段线性插值，不进行轨道传播。\n",
    );
    output
        .push_str("采样范围：完整匹配窗口，从起点每隔 60 秒采样，另保留起点、连续最高点和终点。\n");
    output.push_str(
        "可见性说明：负仰角表示地平线下；几何方向不保证肉眼可见，未计算光照、天气与遮挡。\n",
    );
    for (window, guide) in report.windows.iter().zip(guides) {
        writeln!(
            output,
            "目标ID：{}\t目标名称：{}",
            table_text(&window.target_id),
            table_text(&window.target_name)
        )
        .unwrap();
        writeln!(
            output,
            "窗口：{} 至 {}",
            table_text(&window.start),
            table_text(&window.end)
        )
        .unwrap();
        output.push_str("阶段\t时间（UTC）\t中文方位\t方位角(°)\t仰角(°)\n");
        for sample in guide.samples {
            let role = match sample.role {
                PointingRole::Start => "起点",
                PointingRole::Peak => "最高点",
                PointingRole::Minute => "逐分钟",
                PointingRole::End => "终点",
            };
            let (direction, azimuth) = match sample.azimuth_deg {
                Some(azimuth) => (compass_direction(azimuth), render_angle(azimuth, true)),
                None => ("未定义（天顶/天底）", "-".to_owned()),
            };
            writeln!(
                output,
                "{role}\t{}\t{direction}\t{azimuth}\t{}",
                sample.time,
                render_angle(sample.elevation_deg, false)
            )
            .unwrap();
        }
    }
    if report.windows.is_empty() {
        output.push_str("无匹配过境窗口\n");
    }
    Ok(output)
}

#[derive(Clone, Copy)]
struct TimedPosition {
    timestamp: Timestamp,
    position: [f64; 3],
}

fn project_track(
    window: &PassMatch,
    latitude_deg: f64,
    longitude_deg: f64,
    start: Timestamp,
    end: Timestamp,
) -> Result<Vec<TimedPosition>, String> {
    let latitude = latitude_deg.to_radians();
    let longitude = longitude_deg.to_radians();
    let (latitude_sine, latitude_cosine) = latitude.sin_cos();
    let (longitude_sine, longitude_cosine) = longitude.sin_cos();
    let flattening = 1.0 / 298.257_223_563;
    let eccentricity_squared = flattening * (2.0 - flattening);
    let normal_radius =
        6_378.137 / (1.0 - eccentricity_squared * latitude_sine * latitude_sine).sqrt();
    let observer = [
        normal_radius * latitude_cosine * longitude_cosine,
        normal_radius * latitude_cosine * longitude_sine,
        normal_radius * (1.0 - eccentricity_squared) * latitude_sine,
    ];
    let mut projected = Vec::with_capacity(window.track.len());
    for point in &window.track {
        let timestamp =
            parse_timestamp(&point.time).map_err(|error| format!("轨迹时间无效：{error}"))?;
        if projected
            .last()
            .is_some_and(|previous: &TimedPosition| previous.timestamp >= timestamp)
        {
            return Err("轨迹时间必须严格递增".to_owned());
        }
        if ![point.x_km, point.y_km, point.z_km]
            .iter()
            .all(|coordinate| coordinate.is_finite())
        {
            return Err("轨迹坐标必须是有限数字".to_owned());
        }
        let delta = [
            point.x_km - observer[0],
            point.y_km - observer[1],
            point.z_km - observer[2],
        ];
        let position = [
            -longitude_sine * delta[0] + longitude_cosine * delta[1],
            -latitude_sine * longitude_cosine * delta[0]
                - latitude_sine * longitude_sine * delta[1]
                + latitude_cosine * delta[2],
            latitude_cosine * longitude_cosine * delta[0]
                + latitude_cosine * longitude_sine * delta[1]
                + latitude_sine * delta[2],
        ];
        if !position.iter().all(|coordinate| coordinate.is_finite()) {
            return Err("轨迹坐标超出方向计算范围".to_owned());
        }
        projected.push(TimedPosition {
            timestamp,
            position,
        });
    }
    if start < end && projected.len() < 2 {
        return Err("非瞬时窗口的轨迹至少需要两条记录".to_owned());
    }
    if projected
        .first()
        .is_none_or(|point| point.timestamp > start)
        || projected.last().is_none_or(|point| point.timestamp < end)
    {
        return Err("轨迹必须覆盖整个窗口".to_owned());
    }
    Ok(projected)
}

fn interpolate_position(
    left: TimedPosition,
    right: TimedPosition,
    timestamp: Timestamp,
) -> [f64; 3] {
    let elapsed = timestamp_nanos(timestamp) - timestamp_nanos(left.timestamp);
    let duration = timestamp_nanos(right.timestamp) - timestamp_nanos(left.timestamp);
    let fraction = elapsed as f64 / duration as f64;
    std::array::from_fn(|axis| {
        left.position[axis] * (1.0 - fraction) + right.position[axis] * fraction
    })
}

fn position_at(track: &[TimedPosition], timestamp: Timestamp) -> Result<[f64; 3], String> {
    let index = track.partition_point(|point| point.timestamp < timestamp);
    if let Some(point) = track.get(index) {
        if point.timestamp == timestamp {
            return Ok(point.position);
        }
        if index > 0 {
            return Ok(interpolate_position(track[index - 1], *point, timestamp));
        }
    }
    Err("轨迹未覆盖方向采样时间".to_owned())
}

fn position_angles(position: [f64; 3]) -> Result<(Option<f64>, f64), String> {
    let [east, north, up] = position;
    let horizontal = east.hypot(north);
    let range = horizontal.hypot(up);
    if !range.is_finite() {
        return Err("轨迹坐标超出方向计算范围".to_owned());
    }
    if range <= 1e-9 {
        return Err("轨迹与观测者位置重合，无法定义观测方向".to_owned());
    }
    let azimuth = if horizontal <= range * 1e-12 {
        None
    } else {
        Some(east.atan2(north).to_degrees().rem_euclid(360.0))
    };
    let elevation = up.atan2(horizontal).to_degrees();
    Ok((azimuth, elevation))
}

fn peak_timestamp(
    track: &[TimedPosition],
    start: Timestamp,
    end: Timestamp,
) -> Result<Timestamp, String> {
    let mut peak = start;
    let mut peak_elevation = position_angles(position_at(track, start)?)?.1;
    for endpoints in track.windows(2) {
        let segment_start = endpoints[0].timestamp.max(start);
        let segment_end = endpoints[1].timestamp.min(end);
        if segment_start >= segment_end {
            continue;
        }
        let left = position_at(track, segment_start)?;
        let right = position_at(track, segment_end)?;
        let scale = left
            .iter()
            .chain(right.iter())
            .map(|coordinate| coordinate.abs())
            .fold(0.0f64, f64::max);
        if scale <= 1e-9 {
            return Err("轨迹与观测者位置重合，无法定义观测方向".to_owned());
        }
        let scaled_left: [f64; 3] = std::array::from_fn(|axis| left[axis] / scale);
        let velocity: [f64; 3] =
            std::array::from_fn(|axis| right[axis] / scale - scaled_left[axis]);
        let speed_squared = velocity
            .iter()
            .map(|component| component * component)
            .sum::<f64>();
        if speed_squared > 0.0 {
            let closest_fraction = (-scaled_left
                .iter()
                .zip(velocity.iter())
                .map(|(position, speed)| position * speed)
                .sum::<f64>()
                / speed_squared)
                .clamp(0.0, 1.0);
            let closest: [f64; 3] =
                std::array::from_fn(|axis| scaled_left[axis] + velocity[axis] * closest_fraction);
            if closest[0].hypot(closest[1]).hypot(closest[2]) <= 1e-9 / scale {
                return Err("轨迹与观测者位置重合，无法定义观测方向".to_owned());
            }
        }

        let horizontal_squared = scaled_left[0] * scaled_left[0] + scaled_left[1] * scaled_left[1];
        let horizontal_dot = scaled_left[0] * velocity[0] + scaled_left[1] * velocity[1];
        let horizontal_speed_squared = velocity[0] * velocity[0] + velocity[1] * velocity[1];
        let constant = velocity[2] * horizontal_squared - scaled_left[2] * horizontal_dot;
        let linear = velocity[2] * horizontal_dot - scaled_left[2] * horizontal_speed_squared;
        let mut candidates = vec![segment_start, segment_end];
        if linear != 0.0 {
            let fraction = -constant / linear;
            if fraction > 0.0 && fraction < 1.0 {
                let offset = ((timestamp_nanos(segment_end) - timestamp_nanos(segment_start))
                    as f64
                    * fraction)
                    .round() as i128;
                candidates.push(timestamp_from_nanos(
                    timestamp_nanos(segment_start) + offset,
                ));
            }
        }
        candidates.sort_unstable();
        for timestamp in candidates {
            let elevation = position_angles(position_at(track, timestamp)?)?.1;
            if elevation > peak_elevation {
                peak = timestamp;
                peak_elevation = elevation;
            }
        }
    }
    Ok(peak)
}

fn timestamp_nanos(timestamp: Timestamp) -> i128 {
    i128::from(timestamp.seconds) * 1_000_000_000 + i128::from(timestamp.nanos)
}

fn timestamp_from_nanos(nanos: i128) -> Timestamp {
    Timestamp {
        seconds: nanos.div_euclid(1_000_000_000) as i64,
        nanos: nanos.rem_euclid(1_000_000_000) as u32,
    }
}

fn format_pointing_timestamp(timestamp: Timestamp) -> String {
    let days = timestamp.seconds.div_euclid(86_400);
    let seconds_of_day = timestamp.seconds.rem_euclid(86_400);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    let fraction = if timestamp.nanos == 0 {
        String::new()
    } else {
        format!(".{:09}", timestamp.nanos)
            .trim_end_matches('0')
            .to_owned()
    };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{fraction}Z")
}

fn compass_direction(azimuth_deg: f64) -> &'static str {
    const DIRECTIONS: [&str; 16] = [
        "北",
        "北东北",
        "东北",
        "东东北",
        "东",
        "东东南",
        "东南",
        "南东南",
        "南",
        "南西南",
        "西南",
        "西西南",
        "西",
        "西西北",
        "西北",
        "北西北",
    ];
    DIRECTIONS[((azimuth_deg.rem_euclid(360.0) + 11.25) / 22.5).floor() as usize % 16]
}

fn render_angle(angle: f64, azimuth: bool) -> String {
    let rounded = (angle * 100.0).round() / 100.0;
    let normalized = if azimuth {
        rounded.rem_euclid(360.0)
    } else {
        rounded
    };
    format!("{:.2}", if normalized == 0.0 { 0.0 } else { normalized })
}

/// Render a pass report as an RFC 5545 iCalendar document.
///
/// Event timestamps are emitted in UTC using the basic iCalendar date-time
/// representation. Event UIDs are derived from the target, interval, window
/// location and query observer location, so display metadata and query bounds
/// do not change an event's identity. Fractional seconds remain part of UID
/// identity while emitted date-times use RFC 5545's whole-second precision.
pub fn render_ics(report: &PassReport) -> Result<String, String> {
    let mut output = String::new();
    append_ics_line(&mut output, "BEGIN:VCALENDAR");
    append_ics_line(&mut output, "VERSION:2.0");
    append_ics_line(&mut output, "PRODID:-//Spacehound//Pass Windows//EN");
    append_ics_line(&mut output, "CALSCALE:GREGORIAN");

    let captured_at =
        parse_timestamp(&report.captured_at).map_err(|error| format!("捕获时间无效：{error}"))?;
    let mut uids = HashSet::with_capacity(report.windows.len());
    for window in &report.windows {
        let start = parse_timestamp(&window.start)
            .map_err(|error| format!("目标 {:?} 的开始时间无效：{error}", window.target_id))?;
        let end = parse_timestamp(&window.end)
            .map_err(|error| format!("目标 {:?} 的结束时间无效：{error}", window.target_id))?;
        let pointing_details = ics_pointing_details(
            window,
            report.query.latitude_deg,
            report.query.longitude_deg,
        )?;
        let uid = pass_uid(report, window, start, end);
        if !uids.insert(uid.clone()) {
            return Err(format!(
                "目标 {:?} 的过境事件 UID 重复，已中止日历导出",
                window.target_id
            ));
        }
        append_ics_line(&mut output, "BEGIN:VEVENT");
        append_ics_property(&mut output, "UID", &uid);
        append_ics_property(&mut output, "DTSTAMP", &format_timestamp(captured_at));
        append_ics_property(&mut output, "DTSTART", &format_timestamp(start));
        append_ics_property(&mut output, "DTEND", &format_timestamp(end));

        let summary = format!("过境：{}", window.target_name);
        append_ics_property(&mut output, "SUMMARY", &summary);

        // Keep the principal Chinese details together at the start of the
        // description.  Additional event identity fields are encoded after a
        // newline so long target names still fold correctly.
        let elevation = window
            .max_elevation_deg
            .map(|value| format!("{}°", render_number(value)))
            .unwrap_or_else(|| "未知".to_owned());
        let description = format!(
            "{}\n观测{}，{}\n最大仰角{}\n目标ID：{}\n窗口：{} 至 {}\n距离：{} 千米\n{}",
            window.target_name,
            render_number(report.query.latitude_deg),
            render_number(report.query.longitude_deg),
            elevation,
            window.target_id,
            format_pointing_timestamp(start),
            format_pointing_timestamp(end),
            render_number(window.distance_km),
            pointing_details,
        );
        append_ics_property(&mut output, "DESCRIPTION", &description);

        append_ics_line(&mut output, "END:VEVENT");
    }
    append_ics_line(&mut output, "END:VCALENDAR");
    Ok(output)
}

fn ics_pointing_details(
    window: &PassMatch,
    latitude_deg: f64,
    longitude_deg: f64,
) -> Result<String, String> {
    let guide = pointing_guide_impl(window, latitude_deg, longitude_deg, false)
        .map_err(|error| format!("目标 {:?}：{error}", window.target_id))?;
    let Some(guide) = guide else {
        return Ok(
            "方向指引：窗口未提供轨迹，无法计算起点、最高点与终点的方位角和仰角。".to_owned(),
        );
    };

    let mut details = vec!["方向约定：真北为0°，向东顺时针；地平线仰角0°，天顶90°。".to_owned()];
    for sample in guide.samples.iter().filter(|sample| {
        matches!(
            sample.role,
            PointingRole::Start | PointingRole::Peak | PointingRole::End
        )
    }) {
        let role = match sample.role {
            PointingRole::Start => "起点",
            PointingRole::Peak => "最高点",
            PointingRole::Minute | PointingRole::End => "终点",
        };
        let direction = match sample.azimuth_deg {
            Some(azimuth) => format!(
                "{}，方位角 {}°",
                compass_direction(azimuth),
                render_angle(azimuth, true)
            ),
            None => "方位未定义（天顶/天底），方位角未定义".to_owned(),
        };
        details.push(format!(
            "{role}（UTC）：{}，{}，仰角 {}°",
            sample.time,
            direction,
            render_angle(sample.elevation_deg, false)
        ));
    }
    Ok(details.join("\n"))
}

fn append_ics_line(output: &mut String, line: &str) {
    fold_ics_line(output, line);
}

fn append_ics_property(output: &mut String, name: &str, value: &str) {
    let escaped = escape_ics_text(value);
    let line = format!("{name}:{escaped}");
    fold_ics_line(output, &line);
}

/// Escape a property value according to the RFC 5545 TEXT value rules.
fn escape_ics_text(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            ';' => escaped.push_str("\\;"),
            ',' => escaped.push_str("\\,"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                escaped.push_str("\\n");
            }
            '\n' => escaped.push_str("\\n"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Fold one iCalendar content line at 75 octets without splitting UTF-8.
fn fold_ics_line(output: &mut String, line: &str) {
    let mut remaining = line;
    let mut first = true;
    while !remaining.is_empty() {
        let budget = if first { 75 } else { 74 };
        let mut end = remaining.len().min(budget);
        while end > 0 && !remaining.is_char_boundary(end) {
            end -= 1;
        }
        if !first {
            output.push(' ');
        }
        output.push_str(&remaining[..end]);
        remaining = &remaining[end..];
        if !remaining.is_empty() {
            output.push_str("\r\n");
            first = false;
        }
    }
    output.push_str("\r\n");
}

fn pass_uid(report: &PassReport, window: &PassMatch, start: Timestamp, end: Timestamp) -> String {
    let mut hasher = blake3::Hasher::new();
    hash_uid_field(&mut hasher, "target", &window.target_id);
    hash_uid_timestamp(&mut hasher, "start", start);
    hash_uid_timestamp(&mut hasher, "end", end);
    hash_uid_field(
        &mut hasher,
        "window-latitude",
        &window.latitude_deg.to_bits().to_string(),
    );
    hash_uid_field(
        &mut hasher,
        "window-longitude",
        &window.longitude_deg.to_bits().to_string(),
    );
    hash_uid_field(
        &mut hasher,
        "observer-latitude",
        &report.query.latitude_deg.to_bits().to_string(),
    );
    hash_uid_field(
        &mut hasher,
        "observer-longitude",
        &report.query.longitude_deg.to_bits().to_string(),
    );
    format!("{}@spacehound.local", hasher.finalize().to_hex())
}

fn hash_uid_timestamp(hasher: &mut blake3::Hasher, name: &str, timestamp: Timestamp) {
    hash_uid_field(
        hasher,
        &format!("{name}-seconds"),
        &timestamp.seconds.to_string(),
    );
    hash_uid_field(
        hasher,
        &format!("{name}-nanos"),
        &timestamp.nanos.to_string(),
    );
}

fn hash_uid_field(hasher: &mut blake3::Hasher, name: &str, value: &str) {
    hasher.update(name.as_bytes());
    hasher.update(&[0]);
    hasher.update(value.as_bytes());
    hasher.update(&[0xff]);
}

fn format_timestamp(timestamp: Timestamp) -> String {
    const SECONDS_PER_DAY: i64 = 86_400;
    let days = timestamp.seconds.div_euclid(SECONDS_PER_DAY);
    let seconds_of_day = timestamp.seconds.rem_euclid(SECONDS_PER_DAY);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

// Inverse of `days_from_civil`, using the proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 {
        days / 146_097
    } else {
        (days - 146_096) / 146_097
    };
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = month_part + if month_part < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (year as i32, month as u32, day as u32)
}

fn parse_target_windows(
    target: &Map<String, Value>,
    context: &str,
) -> Result<Vec<PassWindow>, String> {
    let Some(value) = target.get("pass_windows").or_else(|| target.get("passes")) else {
        return Ok(Vec::new());
    };
    let windows = value
        .as_array()
        .ok_or_else(|| format!("{context} 字段 pass_windows 必须是数组"))?;
    windows
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let window_context = format!("{context}.pass_windows[{index}]");
            parse_window(value, &window_context)
        })
        .collect()
}

fn parse_window(value: &Value, context: &str) -> Result<PassWindow, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{context} 必须是对象"))?;
    let start = required_alias_string(object, &["start", "start_at"], context, "开始时间")?;
    let end = required_alias_string(object, &["end", "end_at"], context, "结束时间")?;
    let start_timestamp =
        parse_timestamp(start).map_err(|error| format!("{context} 开始时间无效：{error}"))?;
    let end_timestamp =
        parse_timestamp(end).map_err(|error| format!("{context} 结束时间无效：{error}"))?;
    if start_timestamp > end_timestamp {
        return Err(format!("{context} 开始时间不能晚于结束时间"));
    }

    let latitude_deg = required_alias_number(
        object,
        &["latitude_deg", "observer_latitude_deg"],
        context,
        "纬度",
    )?;
    let longitude_deg = required_alias_number(
        object,
        &["longitude_deg", "observer_longitude_deg"],
        context,
        "经度",
    )?;
    validate_coordinates(latitude_deg, longitude_deg)
        .map_err(|error| format!("{context} {error}"))?;

    let radius_km = optional_number(object, "radius_km", context)?.unwrap_or(0.0);
    if radius_km < 0.0 {
        return Err(format!("{context} 半径不能为负数"));
    }
    let max_elevation_deg = optional_number(object, "max_elevation_deg", context)?;
    if max_elevation_deg.is_some_and(|value| !(-90.0..=90.0).contains(&value)) {
        return Err(format!("{context} 最大仰角必须在 -90 到 90 度之间"));
    }
    let track = parse_track(object, context, start_timestamp, end_timestamp)?;
    Ok(PassWindow {
        start: start.to_owned(),
        end: end.to_owned(),
        latitude_deg,
        longitude_deg,
        radius_km,
        max_elevation_deg,
        track,
    })
}

fn parse_track(
    object: &Map<String, Value>,
    context: &str,
    window_start: Timestamp,
    window_end: Timestamp,
) -> Result<Vec<TrackPoint>, String> {
    let Some(value) = object.get("track") else {
        return Ok(Vec::new());
    };
    let values = value
        .as_array()
        .ok_or_else(|| format!("{context} 字段 track 必须是数组"))?;
    if values.is_empty() {
        return Err(format!("{context} 轨迹不能为空"));
    }

    let mut points = Vec::with_capacity(values.len());
    let mut previous_timestamp = None;
    for (index, value) in values.iter().enumerate() {
        let point_context = format!("{context}.track[{index}]");
        let point = value
            .as_object()
            .ok_or_else(|| format!("{point_context} 必须是对象"))?;
        let time = point
            .get("time")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{point_context} 缺少时间或时间必须是字符串"))?;
        let timestamp =
            parse_timestamp(time).map_err(|error| format!("{point_context} 时间无效：{error}"))?;
        if previous_timestamp.is_some_and(|previous| timestamp <= previous) {
            return Err(format!("{context} 轨迹时间必须严格递增"));
        }
        previous_timestamp = Some(timestamp);
        let x_km = required_track_number(point, "x_km", &point_context)?;
        let y_km = required_track_number(point, "y_km", &point_context)?;
        let z_km = required_track_number(point, "z_km", &point_context)?;
        points.push(TrackPoint {
            time: time.to_owned(),
            x_km,
            y_km,
            z_km,
        });
    }

    if window_start < window_end && points.len() < 2 {
        return Err(format!("{context} 非瞬时窗口的轨迹至少需要两条记录"));
    }
    let first_timestamp = parse_timestamp(&points[0].time)
        .map_err(|error| format!("{context} 轨迹起始时间无效：{error}"))?;
    let last_timestamp = parse_timestamp(&points[points.len() - 1].time)
        .map_err(|error| format!("{context} 轨迹结束时间无效：{error}"))?;
    if first_timestamp > window_start || last_timestamp < window_end {
        return Err(format!("{context} 轨迹必须覆盖整个窗口"));
    }
    Ok(points)
}

fn required_track_number(
    object: &Map<String, Value>,
    name: &str,
    context: &str,
) -> Result<f64, String> {
    let value = object
        .get(name)
        .ok_or_else(|| format!("{context} 缺少{name}"))?;
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{context} 字段 {name} 必须是数字"))?;
    if !number.is_finite() {
        return Err(format!("{context} 字段 {name} 必须是有限数字"));
    }
    Ok(number)
}

fn required_alias_string<'a>(
    object: &'a Map<String, Value>,
    names: &[&str],
    context: &str,
    label: &str,
) -> Result<&'a str, String> {
    for name in names {
        if let Some(value) = object.get(*name) {
            return value
                .as_str()
                .ok_or_else(|| format!("{context} 字段 {name} 必须是字符串"));
        }
    }
    Err(format!("{context} 缺少{label}"))
}

fn required_alias_number(
    object: &Map<String, Value>,
    names: &[&str],
    context: &str,
    label: &str,
) -> Result<f64, String> {
    for name in names {
        if let Some(value) = object.get(*name) {
            let number = value
                .as_f64()
                .ok_or_else(|| format!("{context} 字段 {name} 必须是数字"))?;
            if !number.is_finite() {
                return Err(format!("{context} {label}必须是有限数字"));
            }
            return Ok(number);
        }
    }
    Err(format!("{context} 缺少{label}"))
}

fn optional_number(
    object: &Map<String, Value>,
    name: &str,
    context: &str,
) -> Result<Option<f64>, String> {
    let Some(value) = object.get(name) else {
        return Ok(None);
    };
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{context} 字段 {name} 必须是数字"))?;
    if !number.is_finite() {
        return Err(format!("{context} 字段 {name} 必须是有限数字"));
    }
    Ok(Some(number))
}

fn validate_query(
    criteria: &PassQuery,
    query_start: Timestamp,
    query_end: Timestamp,
) -> Result<(), String> {
    validate_coordinates(criteria.latitude_deg, criteria.longitude_deg)
        .map_err(|error| format!("查询位置无效：{error}"))?;
    if query_start > query_end {
        return Err("查询开始时间不能晚于结束时间".to_owned());
    }
    if criteria.radius_km.is_some_and(|radius| radius < 0.0) {
        return Err("查询半径不能为负数".to_owned());
    }
    if criteria.radius_km.is_some_and(|radius| !radius.is_finite()) {
        return Err("查询半径必须是有限数字".to_owned());
    }
    if criteria
        .target_id
        .as_deref()
        .is_some_and(|target_id| target_id.trim().is_empty())
    {
        return Err("目标ID筛选值不能为空".to_owned());
    }
    Ok(())
}

fn validate_coordinates(latitude_deg: f64, longitude_deg: f64) -> Result<(), String> {
    if !latitude_deg.is_finite() || !(-90.0..=90.0).contains(&latitude_deg) {
        return Err("纬度必须在 -90 到 90 度之间".to_owned());
    }
    if !longitude_deg.is_finite() || !(-180.0..=180.0).contains(&longitude_deg) {
        return Err("经度必须在 -180 到 180 度之间".to_owned());
    }
    Ok(())
}

const EARTH_MEAN_RADIUS_KM: f64 = 6371.0088;

fn great_circle_distance_km(
    latitude_a_deg: f64,
    longitude_a_deg: f64,
    latitude_b_deg: f64,
    longitude_b_deg: f64,
) -> f64 {
    let latitude_a = latitude_a_deg.to_radians();
    let latitude_b = latitude_b_deg.to_radians();
    let delta_latitude = (latitude_b_deg - latitude_a_deg).to_radians();
    let delta_longitude = (longitude_b_deg - longitude_a_deg).to_radians();
    let haversine = (delta_latitude / 2.0).sin().powi(2)
        + latitude_a.cos() * latitude_b.cos() * (delta_longitude / 2.0).sin().powi(2);
    let central_angle = 2.0 * haversine.clamp(0.0, 1.0).sqrt().asin();
    EARTH_MEAN_RADIUS_KM * central_angle
}

fn render_number(value: f64) -> String {
    value.to_string()
}

fn table_text(value: &str) -> String {
    value.replace(['\t', '\n', '\r'], " ")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Timestamp {
    seconds: i64,
    nanos: u32,
}

fn parse_timestamp(value: &str) -> Result<Timestamp, String> {
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return Err("必须是完整的 ISO-8601 时间（例如 2026-12-23T00:00:00Z）".to_owned());
    }
    let year = parse_digits(bytes, 0, 4)? as i32;
    if year == 0 {
        return Err("年份必须在 0001 至 9999 之间".to_owned());
    }
    require_byte(bytes, 4, b'-')?;
    let month = parse_digits(bytes, 5, 2)? as u32;
    require_byte(bytes, 7, b'-')?;
    let day = parse_digits(bytes, 8, 2)? as u32;
    let separator = bytes[10];
    if separator != b'T' && separator != b't' && separator != b' ' {
        return Err("日期和时间之间必须使用 T".to_owned());
    }
    let hour = parse_digits(bytes, 11, 2)? as u32;
    require_byte(bytes, 13, b':')?;
    let minute = parse_digits(bytes, 14, 2)? as u32;
    require_byte(bytes, 16, b':')?;
    let second = parse_digits(bytes, 17, 2)? as u32;
    if !(1..=12).contains(&month) {
        return Err("月份超出范围".to_owned());
    }
    let days_this_month = days_in_month(year, month);
    if day == 0 || day > days_this_month {
        return Err("日期超出范围".to_owned());
    }
    if hour > 23 || minute > 59 || second > 59 {
        return Err("时间超出范围".to_owned());
    }

    let mut position = 19;
    let mut nanos = 0u32;
    if bytes.get(position) == Some(&b'.') {
        position += 1;
        let fraction_start = position;
        while bytes.get(position).is_some_and(u8::is_ascii_digit) {
            position += 1;
        }
        if position == fraction_start {
            return Err("小数点后必须有数字".to_owned());
        }
        let digits = position - fraction_start;
        if digits > 9 {
            return Err("小数秒最多支持 9 位".to_owned());
        }
        nanos = parse_digits(bytes, fraction_start, digits)? as u32;
        for _ in digits..9 {
            nanos *= 10;
        }
    }

    let offset_seconds = match bytes.get(position) {
        Some(b'Z') | Some(b'z') => {
            position += 1;
            0i64
        }
        Some(b'+') | Some(b'-') => {
            let negative = bytes[position] == b'-';
            position += 1;
            let offset_hour = parse_digits(bytes, position, 2)? as i64;
            position += 2;
            let colon = bytes.get(position) == Some(&b':');
            if colon {
                position += 1;
            }
            let offset_minute = parse_digits(bytes, position, 2)? as i64;
            position += 2;
            if offset_hour > 23 || offset_minute > 59 {
                return Err("时区偏移超出范围".to_owned());
            }
            let offset = offset_hour * 3600 + offset_minute * 60;
            if negative {
                -offset
            } else {
                offset
            }
        }
        _ => return Err("时间必须带有 UTC 时区（Z 或数值偏移）".to_owned()),
    };
    if position != bytes.len() {
        return Err("时间包含无法识别的尾随字符".to_owned());
    }

    let days = days_from_civil(year, month, day);
    let local_seconds = days
        .checked_mul(86_400)
        .and_then(|value| value.checked_add(i64::from(hour) * 3600))
        .and_then(|value| value.checked_add(i64::from(minute) * 60))
        .and_then(|value| value.checked_add(i64::from(second)))
        .ok_or_else(|| "时间超出可表示范围".to_owned())?;
    let seconds = local_seconds
        .checked_sub(offset_seconds)
        .ok_or_else(|| "时间超出可表示范围".to_owned())?;
    let minimum_utc_seconds = days_from_civil(1, 1, 1) * 86_400;
    let maximum_utc_seconds = days_from_civil(9999, 12, 31) * 86_400 + 86_399;
    if !(minimum_utc_seconds..=maximum_utc_seconds).contains(&seconds) {
        return Err("时间换算为 UTC 后年份必须在 0001 至 9999 之间".to_owned());
    }
    Ok(Timestamp { seconds, nanos })
}

fn parse_digits(bytes: &[u8], start: usize, count: usize) -> Result<u64, String> {
    let end = start
        .checked_add(count)
        .ok_or_else(|| "时间格式无效".to_owned())?;
    let slice = bytes
        .get(start..end)
        .ok_or_else(|| "时间格式无效".to_owned())?;
    if slice.is_empty() || !slice.iter().all(u8::is_ascii_digit) {
        return Err("时间格式无效".to_owned());
    }
    let mut value = 0u64;
    for digit in slice {
        value = value * 10 + u64::from(digit - b'0');
    }
    Ok(value)
}

fn require_byte(bytes: &[u8], index: usize, expected: u8) -> Result<(), String> {
    if bytes.get(index) == Some(&expected) {
        Ok(())
    } else {
        Err("时间格式无效".to_owned())
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// Days from 1970-01-01, using the proleptic Gregorian calendar.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointing_window(start: &str, end: &str, positions: &[(&str, [f64; 3])]) -> PassMatch {
        PassMatch {
            target_id: "guide".to_owned(),
            target_name: "测试方向星".to_owned(),
            start: start.to_owned(),
            end: end.to_owned(),
            latitude_deg: 0.0,
            longitude_deg: 0.0,
            radius_km: 0.0,
            max_elevation_deg: Some(12.0),
            distance_km: 0.0,
            track: positions
                .iter()
                .map(|(time, position)| TrackPoint {
                    time: (*time).to_owned(),
                    x_km: position[0],
                    y_km: position[1],
                    z_km: position[2],
                })
                .collect(),
        }
    }

    fn pointing_report(window: PassMatch) -> PassReport {
        PassReport {
            captured_at: "2026-12-23T00:00:00Z".to_owned(),
            query: PassQuery {
                latitude_deg: 0.0,
                longitude_deg: 0.0,
                start: window.start.clone(),
                end: window.end.clone(),
                target_id: None,
                radius_km: None,
            },
            windows: vec![window],
        }
    }

    fn guide(window: &PassMatch) -> PointingGuide {
        pointing_guide(window, 0.0, 0.0).unwrap().unwrap()
    }

    fn peak(guide: &PointingGuide) -> &PointingSample {
        guide
            .samples
            .iter()
            .find(|sample| sample.role == PointingRole::Peak)
            .unwrap()
    }

    fn assert_angle(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-8,
            "实际角度 {actual}，预期角度 {expected}"
        );
    }

    fn catalog(targets: &str) -> PassCatalog {
        parse_catalog(&format!(
            r#"{{"captured_at":"2026-12-23T00:00:00Z","targets":[{targets}]}}"#
        ))
        .unwrap()
    }

    fn make_query(start: &str, end: &str) -> PassQuery {
        PassQuery {
            latitude_deg: 35.0,
            longitude_deg: 139.0,
            start: start.to_owned(),
            end: end.to_owned(),
            target_id: None,
            radius_km: None,
        }
    }

    #[test]
    fn parses_aliases_and_matches_closed_time_and_distance_bounds() {
        let catalog = catalog(
            r#"{"id":"z","name":"Z","orbit":{},"passes":[
                {"start_at":"2026-12-23T01:00:00Z","end_at":"2026-12-23T02:00:00Z",
                 "observer_latitude_deg":35,"observer_longitude_deg":139,"radius_km":0,
                 "max_elevation_deg":42}
            ]},
            {"id":"a","name":"A","orbit":{},"pass_windows":[
                {"start":"2026-12-23T00:00:00Z","end":"2026-12-23T01:00:00Z",
                 "latitude_deg":35,"longitude_deg":139}
            ]}"#,
        );
        let report = query(
            &catalog,
            &make_query("2026-12-23T00:00:00Z", "2026-12-23T01:00:00Z"),
        )
        .unwrap();
        assert_eq!(report.windows.len(), 2);
        assert_eq!(report.windows[0].target_id, "a");
        assert_eq!(report.windows[1].target_id, "z");
        assert!(render(&report).contains("峰值仰角"));
    }

    #[test]
    fn radius_override_can_select_nearby_window() {
        let catalog = catalog(
            r#"{"id":"one","name":"One","orbit":{},"pass_windows":[
                {"start":"2026-12-23T01:00:00Z","end":"2026-12-23T02:00:00Z",
                 "latitude_deg":35.01,"longitude_deg":139}
            ]}"#,
        );
        let mut criteria = make_query("2026-12-23T01:00:00Z", "2026-12-23T02:00:00Z");
        assert!(query(&catalog, &criteria).unwrap().windows.is_empty());
        criteria.radius_km = Some(2.0);
        assert_eq!(query(&catalog, &criteria).unwrap().windows.len(), 1);
    }

    #[test]
    fn rejects_invalid_query_and_window_values() {
        let invalid = r#"{"captured_at":"2026-12-23T00:00:00Z","targets":[
            {"id":"one","name":"One","orbit":{},"pass_windows":[
                {"start":"2026-12-23T02:00:00Z","end":"2026-12-23T01:00:00Z",
                 "latitude_deg":0,"longitude_deg":0}
            ]}]}"#;
        assert!(parse_catalog(invalid).is_err());
        let catalog = catalog(r#"{"id":"one","name":"One","orbit":{}}"#);
        let mut criteria = make_query("2026-12-23T02:00:00Z", "2026-12-23T01:00:00Z");
        assert!(query(&catalog, &criteria).is_err());
        criteria.start = "bad".to_owned();
        assert!(query(&catalog, &criteria).is_err());
    }

    #[test]
    fn parses_fractional_and_offset_timestamps() {
        assert_eq!(
            parse_timestamp("2026-12-23T01:00:00Z"),
            parse_timestamp("2026-12-23T02:00:00+01:00")
        );
        assert!(parse_timestamp("2026-02-29T00:00:00Z").is_err());
        assert!(parse_timestamp("2024-02-29T00:00:00.123Z").is_ok());
    }

    #[test]
    fn equatorial_cardinal_and_vertical_directions_match_reference_geometry() {
        let timestamp = "2026-12-23T10:00:00Z";
        let cases = [
            ([6_378.137, 0.0, 500.0], Some(0.0), 0.0),
            ([6_378.137, 500.0, 0.0], Some(90.0), 0.0),
            ([6_378.137, 0.0, -500.0], Some(180.0), 0.0),
            ([6_378.137, -500.0, 0.0], Some(270.0), 0.0),
            ([6_878.137, 0.0, 0.0], None, 90.0),
            ([5_878.137, 0.0, 0.0], None, -90.0),
            ([5_878.137, 500.0, 0.0], Some(90.0), -45.0),
        ];
        for (position, expected_azimuth, expected_elevation) in cases {
            let window = pointing_window(timestamp, timestamp, &[(timestamp, position)]);
            let result = guide(&window);
            assert_eq!(result.samples.len(), 3);
            assert_eq!(
                result
                    .samples
                    .iter()
                    .map(|sample| sample.role)
                    .collect::<Vec<_>>(),
                vec![PointingRole::Start, PointingRole::Peak, PointingRole::End]
            );
            for sample in result.samples {
                assert_eq!(sample.azimuth_deg, expected_azimuth);
                assert_angle(sample.elevation_deg, expected_elevation);
            }
        }
    }

    #[test]
    fn pointing_uses_the_query_observer_and_wgs84_at_nonzero_coordinates() {
        let timestamp = "2026-12-23T10:00:00Z";
        let window = pointing_window(
            timestamp,
            timestamp,
            &[(
                timestamp,
                [1_000.0, 5_017.590_878_848_932, 4_987.348_408_865_919],
            )],
        );
        let result = pointing_guide(&window, 45.0, 90.0).unwrap().unwrap();
        assert_angle(result.samples[0].azimuth_deg.unwrap(), 270.0);
        assert_angle(result.samples[0].elevation_deg, 35.264_389_682_754_654);
        let catalog_observer = guide(&window);
        assert!(
            (catalog_observer.samples[0].elevation_deg - result.samples[0].elevation_deg).abs()
                > 1.0
        );
    }

    #[test]
    fn continuous_peak_is_not_limited_to_minute_samples() {
        let window = pointing_window(
            "2026-12-23T10:00:00Z",
            "2026-12-23T10:02:30Z",
            &[
                ("2026-12-23T10:00:00Z", [6_878.137, -300.0, 100.0]),
                ("2026-12-23T10:02:30Z", [6_878.137, 300.0, 100.0]),
            ],
        );
        let result = guide(&window);
        assert_eq!(result.samples.len(), 5);
        assert_eq!(peak(&result).time, "2026-12-23T10:01:15Z");
        assert_angle(peak(&result).elevation_deg, 78.690_067_525_979_79);
        assert_eq!(
            result
                .samples
                .iter()
                .filter(|sample| sample.role == PointingRole::Minute)
                .map(|sample| sample.time.as_str())
                .collect::<Vec<_>>(),
            vec!["2026-12-23T10:01:00Z", "2026-12-23T10:02:00Z"]
        );
    }

    #[test]
    fn short_fractional_pass_keeps_three_roles_and_nanosecond_utc_times() {
        let window = pointing_window(
            "2026-12-23T12:00:00.125000001+02:00",
            "2026-12-23T12:00:20.125000001+02:00",
            &[
                (
                    "2026-12-23T12:00:00.125000001+02:00",
                    [6_878.137, -205.0, 0.0],
                ),
                (
                    "2026-12-23T12:00:20.125000001+02:00",
                    [6_878.137, 295.0, 0.0],
                ),
            ],
        );
        let result = guide(&window);
        assert_eq!(result.samples.len(), 3);
        assert_eq!(result.samples[0].time, "2026-12-23T10:00:00.125000001Z");
        assert_eq!(peak(&result).time, "2026-12-23T10:00:08.325000001Z");
        assert_eq!(result.samples[2].time, "2026-12-23T10:00:20.125000001Z");
        assert_angle(peak(&result).elevation_deg, 90.0);
        assert_eq!(peak(&result).azimuth_deg, None);
    }

    #[test]
    fn minute_peak_is_not_duplicated_as_a_minute_row() {
        let window = pointing_window(
            "2026-12-23T10:00:00Z",
            "2026-12-23T10:02:00Z",
            &[
                ("2026-12-23T10:00:00Z", [6_878.137, -300.0, 0.0]),
                ("2026-12-23T10:02:00Z", [6_878.137, 300.0, 0.0]),
            ],
        );
        let result = guide(&window);
        assert_eq!(result.samples.len(), 3);
        assert_eq!(peak(&result).time, "2026-12-23T10:01:00Z");
        assert_eq!(peak(&result).azimuth_deg, None);
        let output = render_pointing(&pointing_report(window)).unwrap();
        assert!(output.contains("最高点\t2026-12-23T10:01:00Z\t未定义（天顶/天底）\t-\t90.00"));
        assert!(output.contains("西\t270.00"));
        assert!(output.contains("东\t90.00"));
    }

    #[test]
    fn peak_search_checks_track_vertices_and_clips_to_the_full_window() {
        let window = pointing_window(
            "2026-12-23T10:00:00Z",
            "2026-12-23T10:01:20Z",
            &[
                ("2026-12-23T09:59:00Z", [6_878.137, -800.0, 100.0]),
                ("2026-12-23T10:00:40Z", [7_078.137, 0.0, 100.0]),
                ("2026-12-23T10:02:00Z", [6_878.137, 800.0, 100.0]),
            ],
        );
        let result = guide(&window);
        assert_eq!(peak(&result).time, "2026-12-23T10:00:40Z");
        assert_eq!(result.samples[0].time, window.start);
        assert_eq!(result.samples.last().unwrap().time, window.end);
    }

    #[test]
    fn equal_or_endpoint_peak_times_do_not_remove_start_or_end_roles() {
        let mut window = pointing_window(
            "2026-12-23T10:00:00Z",
            "2026-12-23T10:00:20Z",
            &[
                ("2026-12-23T10:00:00Z", [6_878.137, 500.0, 0.0]),
                ("2026-12-23T10:00:20Z", [6_878.137, 500.0, 0.0]),
            ],
        );
        let result = guide(&window);
        assert_eq!(result.samples.len(), 3);
        assert_eq!(result.samples[0].time, result.samples[1].time);
        assert_eq!(result.samples[0].role, PointingRole::Start);
        assert_eq!(result.samples[1].role, PointingRole::Peak);
        window.track[1].x_km = 7_378.137;
        let result = guide(&window);
        assert_eq!(result.samples.len(), 3);
        assert_eq!(result.samples[1].time, result.samples[2].time);
        assert_eq!(result.samples[1].role, PointingRole::Peak);
        assert_eq!(result.samples[2].role, PointingRole::End);
    }

    #[test]
    fn missing_tracks_are_errors_only_for_pointing_rendering() {
        let window = pointing_window("2026-12-23T10:00:00Z", "2026-12-23T10:02:00Z", &[]);
        assert_eq!(pointing_guide(&window, 0.0, 0.0).unwrap(), None);
        let report = pointing_report(window);
        assert!(render_pointing(&report)
            .unwrap_err()
            .contains("未提供轨迹，无法计算方向"));
        assert!(render(&report).contains("\t12\t0\n"));
        assert!(render_ics(&report).unwrap().contains("BEGIN:VEVENT\r\n"));
        let mut empty = report;
        empty.windows.clear();
        assert!(render_pointing(&empty).unwrap().contains("无匹配过境窗口"));
    }

    #[test]
    fn track_parser_rejects_bad_shapes_times_coordinates_and_coverage() {
        let first = serde_json::json!({
            "time": "2026-12-23T10:00:00Z", "x_km": 6878.137, "y_km": -300, "z_km": 0
        });
        let last = serde_json::json!({
            "time": "2026-12-23T10:02:00Z", "x_km": 6878.137, "y_km": 300, "z_km": 0
        });
        let mut missing_coordinate = first.clone();
        missing_coordinate.as_object_mut().unwrap().remove("x_km");
        let mut string_coordinate = first.clone();
        string_coordinate["y_km"] = Value::String("300".to_owned());
        let mut bad_time = first.clone();
        bad_time["time"] = Value::String("错误时间".to_owned());
        let mut missing_time = first.clone();
        missing_time.as_object_mut().unwrap().remove("time");
        let mut late_start = first.clone();
        late_start["time"] = Value::String("2026-12-23T10:00:01Z".to_owned());
        let mut early_end = last.clone();
        early_end["time"] = Value::String("2026-12-23T10:01:59Z".to_owned());
        let invalid_tracks = vec![
            serde_json::json!([]),
            serde_json::json!({}),
            serde_json::json!([first.clone()]),
            serde_json::json!([Value::Null, last.clone()]),
            serde_json::json!([first.clone(), first.clone(), last.clone()]),
            serde_json::json!([last.clone(), first.clone()]),
            serde_json::json!([missing_coordinate, last.clone()]),
            serde_json::json!([string_coordinate, last.clone()]),
            serde_json::json!([bad_time, last.clone()]),
            serde_json::json!([missing_time, last.clone()]),
            serde_json::json!([late_start, last.clone()]),
            serde_json::json!([first.clone(), early_end]),
        ];
        for track in invalid_tracks {
            let input = serde_json::json!({
                "captured_at": "2026-12-23T00:00:00Z",
                "targets": [{"id": "guide", "name": "测试星", "orbit": {}, "pass_windows": [{
                    "start": "2026-12-23T10:00:00Z", "end": "2026-12-23T10:02:00Z",
                    "latitude_deg": 0, "longitude_deg": 0, "track": track
                }]}]
            });
            assert!(parse_catalog(&input.to_string()).is_err(), "{input}");
        }
    }

    #[test]
    fn manually_constructed_tracks_are_validated_and_observer_crossings_rejected() {
        let window = pointing_window(
            "2026-12-23T10:00:00Z",
            "2026-12-23T10:00:20Z",
            &[
                ("2026-12-23T10:00:00Z", [6_878.137, 0.0, 0.0]),
                ("2026-12-23T10:00:20Z", [5_878.137, 0.0, 0.0]),
            ],
        );
        assert!(pointing_guide(&window, 0.0, 0.0)
            .unwrap_err()
            .contains("重合"));
        let mut invalid = window.clone();
        invalid.track[1].time = invalid.track[0].time.clone();
        assert!(pointing_guide(&invalid, 0.0, 0.0)
            .unwrap_err()
            .contains("递增"));
        invalid = window.clone();
        invalid.track[0].x_km = f64::NAN;
        assert!(pointing_guide(&invalid, 0.0, 0.0)
            .unwrap_err()
            .contains("有限"));
        invalid = window;
        invalid.track[1].time = "2026-12-23T10:00:19Z".to_owned();
        assert!(pointing_guide(&invalid, 0.0, 0.0)
            .unwrap_err()
            .contains("覆盖"));
        assert!(pointing_guide(&invalid, 91.0, 0.0).is_err());
    }

    #[test]
    fn compass_direction_covers_sixteen_sectors_and_half_open_boundaries() {
        for (azimuth_deg, expected) in [
            (0.0, "北"),
            (22.5, "北东北"),
            (45.0, "东北"),
            (67.5, "东东北"),
            (90.0, "东"),
            (112.5, "东东南"),
            (135.0, "东南"),
            (157.5, "南东南"),
            (180.0, "南"),
            (202.5, "南西南"),
            (225.0, "西南"),
            (247.5, "西西南"),
            (270.0, "西"),
            (292.5, "西西北"),
            (315.0, "西北"),
            (337.5, "北西北"),
        ] {
            for sample_deg in [azimuth_deg - 11.25, azimuth_deg, azimuth_deg + 11.249999] {
                assert_eq!(compass_direction(sample_deg), expected, "{sample_deg}°");
            }
        }
        for azimuth_deg in [-360.0, 348.75, 360.0, 720.0] {
            assert_eq!(compass_direction(azimuth_deg), "北", "{azimuth_deg}°");
        }
    }

    #[test]
    fn pointing_angles_normalize_north_rounding_and_negative_zero() {
        assert_eq!(compass_direction(0.0), "北");
        assert_eq!(compass_direction(359.999), "北");
        assert_eq!(compass_direction(90.0), "东");
        assert_eq!(compass_direction(180.0), "南");
        assert_eq!(compass_direction(270.0), "西");
        assert_eq!(render_angle(359.999, true), "0.00");
        assert_eq!(render_angle(-0.0001, false), "0.00");
        assert_eq!(render_angle(-12.345, false), "-12.35");
    }

    #[test]
    fn pointing_timestamp_format_preserves_utc_fraction_and_dates_before_epoch() {
        for timestamp in [
            "0001-01-01T00:00:00.000000001Z",
            "1969-12-31T23:59:59.5Z",
            "2026-12-23T10:00:00.123456789Z",
            "9999-12-31T23:59:59.999999999Z",
        ] {
            let parsed = parse_timestamp(timestamp).unwrap();
            assert_eq!(format_pointing_timestamp(parsed), timestamp);
            assert_eq!(timestamp_from_nanos(timestamp_nanos(parsed)), parsed);
        }
    }
}
