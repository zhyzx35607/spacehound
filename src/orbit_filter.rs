//! Filtering helpers for target scans by orbital altitude and inclination.
//!
//! Target scan files use the schema parsed by [`crate::target_scan_diff`].  The
//! filter intentionally keeps the parser and its validation in one place so a
//! scan accepted by `scan-diff` is interpreted the same way here.

use crate::target_scan_diff::{parse_scan, Target, TargetScan};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// Inclusive ranges used when selecting targets from a scan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OrbitFilter {
    pub min_altitude_km: Option<f64>,
    pub max_altitude_km: Option<f64>,
    pub min_inclination_deg: Option<f64>,
    pub max_inclination_deg: Option<f64>,
}

/// A target in a filtered report.  Missing orbital values remain `None` when
/// the corresponding field was not needed by the filter.
#[derive(Clone, Debug, PartialEq)]
pub struct FilteredTarget {
    pub id: String,
    pub name: String,
    pub altitude_km: Option<f64>,
    pub inclination_deg: Option<f64>,
}

/// The stable, renderable result of applying an [`OrbitFilter`].
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub captured_at: String,
    pub total: usize,
    pub targets: Vec<FilteredTarget>,
    pub filter: OrbitFilter,
}

impl OrbitFilter {
    /// Validate finite bounds and make sure each lower bound is no greater
    /// than its matching upper bound.
    pub fn validate(&self) -> Result<(), String> {
        validate_range(self.min_altitude_km, self.max_altitude_km, "高度")?;
        validate_range(self.min_inclination_deg, self.max_inclination_deg, "倾角")?;
        Ok(())
    }

    /// Return true when a target satisfies this filter.  A field required by a
    /// specified bound must be present and finite for that target to match.
    pub fn matches(&self, target: &Target) -> bool {
        let altitude = orbital_number(target, "altitude_km");
        let inclination = inclination(target);

        if (self.min_altitude_km.is_some() || self.max_altitude_km.is_some())
            && !matches_range(altitude, self.min_altitude_km, self.max_altitude_km)
        {
            return false;
        }
        if (self.min_inclination_deg.is_some() || self.max_inclination_deg.is_some())
            && !matches_range(
                inclination,
                self.min_inclination_deg,
                self.max_inclination_deg,
            )
        {
            return false;
        }
        true
    }
}

/// Read and parse a target scan JSON file.
pub fn load_scan(path: impl AsRef<Path>) -> Result<TargetScan, String> {
    let path = path.as_ref();
    let input = fs::read_to_string(path)
        .map_err(|error| format!("无法读取目标扫描文件 {}：{error}", path.display()))?;
    parse_scan(&input)
}

/// Apply a filter and retain the values used by the output table.
pub fn filter(scan: &TargetScan, criteria: &OrbitFilter) -> Result<Report, String> {
    criteria.validate()?;
    let targets = scan
        .targets
        .values()
        .filter(|target| criteria.matches(target))
        .map(filtered_target)
        .collect();
    Ok(Report {
        captured_at: scan.captured_at.clone(),
        total: scan.targets.len(),
        targets,
        filter: criteria.clone(),
    })
}

/// Render a report as a small tab-separated table suitable for terminal output.
pub fn render(report: &Report) -> String {
    let mut output = String::new();
    writeln!(output, "捕获时间：{}", table_text(&report.captured_at)).unwrap();
    writeln!(
        output,
        "高度范围（km）：{}",
        render_range(report.filter.min_altitude_km, report.filter.max_altitude_km)
    )
    .unwrap();
    writeln!(
        output,
        "倾角范围（°）：{}",
        render_range(
            report.filter.min_inclination_deg,
            report.filter.max_inclination_deg
        )
    )
    .unwrap();
    writeln!(
        output,
        "匹配目标：{} / {}",
        report.targets.len(),
        report.total
    )
    .unwrap();
    output.push_str("目标ID\t名称\t高度(km)\t倾角(°)\n");
    for target in &report.targets {
        writeln!(
            output,
            "{}\t{}\t{}\t{}",
            table_text(&target.id),
            table_text(&target.name),
            render_optional(target.altitude_km),
            render_optional(target.inclination_deg),
        )
        .unwrap();
    }
    if report.targets.is_empty() {
        output.push_str("无匹配目标\n");
    }
    output
}

fn validate_range(minimum: Option<f64>, maximum: Option<f64>, label: &str) -> Result<(), String> {
    if minimum.is_some_and(|value| !value.is_finite()) {
        return Err(format!("{label}范围的最小值必须是有限数字"));
    }
    if maximum.is_some_and(|value| !value.is_finite()) {
        return Err(format!("{label}范围的最大值必须是有限数字"));
    }
    if let (Some(minimum), Some(maximum)) = (minimum, maximum) {
        if minimum > maximum {
            return Err(format!("{label}范围无效：最小值不能大于最大值"));
        }
    }
    Ok(())
}

fn matches_range(value: Option<f64>, minimum: Option<f64>, maximum: Option<f64>) -> bool {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        return false;
    };
    minimum.is_none_or(|minimum| value >= minimum) && maximum.is_none_or(|maximum| value <= maximum)
}

fn orbital_number(target: &Target, parameter: &str) -> Option<f64> {
    target
        .orbit
        .get(parameter)
        .and_then(|number| number.as_f64())
        .filter(|value| value.is_finite())
}

fn inclination(target: &Target) -> Option<f64> {
    orbital_number(target, "inclination_deg").or_else(|| orbital_number(target, "inclination"))
}

fn filtered_target(target: &Target) -> FilteredTarget {
    FilteredTarget {
        id: target.id.clone(),
        name: target.name.clone(),
        altitude_km: orbital_number(target, "altitude_km"),
        inclination_deg: inclination(target),
    }
}

fn render_range(minimum: Option<f64>, maximum: Option<f64>) -> String {
    match (minimum, maximum) {
        (None, None) => "不限".to_owned(),
        (Some(minimum), None) => format!("≥ {}", render_number(minimum)),
        (None, Some(maximum)) => format!("≤ {}", render_number(maximum)),
        (Some(minimum), Some(maximum)) => {
            format!("{}–{}", render_number(minimum), render_number(maximum))
        }
    }
}

fn render_optional(value: Option<f64>) -> String {
    value.map(render_number).unwrap_or_else(|| "-".to_owned())
}

fn render_number(value: f64) -> String {
    value.to_string()
}

fn table_text(value: &str) -> String {
    value.replace(['\t', '\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(targets: &str) -> TargetScan {
        parse_scan(&format!(
            r#"{{"captured_at":"2026-12-22T12:00:00Z","targets":[{targets}]}}"#
        ))
        .unwrap()
    }

    #[test]
    fn uses_explicit_altitude_and_inclusive_bounds() {
        let scan = scan(
            r#"{"id":"first","name":"First","orbit":{"altitude_km":200,"semi_major_axis_km":999,"inclination_deg":30}},
               {"id":"alias","name":"Alias","orbit":{"altitude_km":300,"inclination":45}},
               {"id":"semi-major-only","name":"Semi Major Only","orbit":{"semi_major_axis_km":250,"inclination_deg":40}},
               {"id":"outside","name":"Outside","orbit":{"altitude_km":301,"inclination_deg":45}}"#,
        );
        let report = filter(
            &scan,
            &OrbitFilter {
                min_altitude_km: Some(200.0),
                max_altitude_km: Some(300.0),
                min_inclination_deg: Some(30.0),
                max_inclination_deg: Some(45.0),
            },
        )
        .unwrap();
        assert_eq!(
            report
                .targets
                .iter()
                .map(|target| target.id.as_str())
                .collect::<Vec<_>>(),
            ["alias", "first"]
        );
        assert_eq!(report.targets[0].altitude_km, Some(300.0));
        assert!(render(&report).contains("300"));
    }

    #[test]
    fn missing_field_is_allowed_without_bound_and_rendered_as_dash() {
        let scan = scan(
            r#"{"id":"missing","name":"Missing","orbit":{}},
               {"id":"with-inclination","name":"Inclination","orbit":{"inclination_deg":10}}"#,
        );
        let report = filter(&scan, &OrbitFilter::default()).unwrap();
        assert_eq!(report.targets.len(), 2);
        assert!(render(&report).contains("missing\tMissing\t-\t-"));
    }

    #[test]
    fn preserves_decimal_equality_at_range_boundaries() {
        let scan = scan(
            r#"{"id":"precise","name":"Precise","orbit":{"altitude_km":115.72285435470491,"inclination_deg":115.72285435470491}}"#,
        );
        let boundary = "115.72285435470491".parse::<f64>().unwrap();
        let report = filter(
            &scan,
            &OrbitFilter {
                min_altitude_km: Some(boundary),
                max_altitude_km: Some(boundary),
                min_inclination_deg: Some(boundary),
                max_inclination_deg: Some(boundary),
            },
        )
        .unwrap();
        assert_eq!(report.targets.len(), 1);
        assert_eq!(report.targets[0].inclination_deg, Some(boundary));
    }

    #[test]
    fn supports_independent_one_sided_ranges_and_empty_results() {
        let scan = scan(
            r#"{"id":"high","name":"High","orbit":{"altitude_km":400}},
               {"id":"inclined","name":"Inclined","orbit":{"inclination_deg":60}}"#,
        );
        let altitude_report = filter(
            &scan,
            &OrbitFilter {
                min_altitude_km: Some(400.0),
                ..OrbitFilter::default()
            },
        )
        .unwrap();
        assert_eq!(altitude_report.targets.len(), 1);
        assert_eq!(altitude_report.targets[0].id, "high");
        assert!(render(&altitude_report).contains("高度范围（km）：≥ 400"));

        let inclination_report = filter(
            &scan,
            &OrbitFilter {
                max_inclination_deg: Some(60.0),
                ..OrbitFilter::default()
            },
        )
        .unwrap();
        assert_eq!(inclination_report.targets.len(), 1);
        assert_eq!(inclination_report.targets[0].id, "inclined");
        assert!(render(&inclination_report).contains("倾角范围（°）：≤ 60"));

        let empty_report = filter(
            &scan,
            &OrbitFilter {
                max_altitude_km: Some(399.0),
                ..OrbitFilter::default()
            },
        )
        .unwrap();
        assert!(render(&empty_report).contains("匹配目标：0 / 2"));
        assert!(render(&empty_report).contains("无匹配目标"));
    }

    #[test]
    fn missing_field_is_excluded_when_its_bound_is_set() {
        let scan = scan(r#"{"id":"missing","name":"Missing","orbit":{}}"#);
        let report = filter(
            &scan,
            &OrbitFilter {
                min_altitude_km: Some(1.0),
                ..OrbitFilter::default()
            },
        )
        .unwrap();
        assert!(report.targets.is_empty());
    }

    #[test]
    fn rejects_nonfinite_and_reversed_ranges() {
        let scan = scan(r#"{"id":"one","name":"One","orbit":{}}"#);
        let reversed = OrbitFilter {
            min_altitude_km: Some(2.0),
            max_altitude_km: Some(1.0),
            ..OrbitFilter::default()
        };
        assert!(filter(&scan, &reversed).unwrap_err().contains("范围"));
        let nonfinite = OrbitFilter {
            min_inclination_deg: Some(f64::NAN),
            ..OrbitFilter::default()
        };
        assert!(filter(&scan, &nonfinite).unwrap_err().contains("有限"));
    }
}
