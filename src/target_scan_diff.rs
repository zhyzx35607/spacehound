use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub orbit: BTreeMap<String, Number>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TargetScan {
    pub captured_at: String,
    pub targets: BTreeMap<String, Target>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParameterChange {
    pub name: String,
    pub before: Option<Number>,
    pub after: Option<Number>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChangedTarget {
    pub id: String,
    pub parameters: Vec<ParameterChange>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TargetScanDiff {
    pub before_captured_at: String,
    pub after_captured_at: String,
    pub added: Vec<Target>,
    pub removed: Vec<Target>,
    pub changed: Vec<ChangedTarget>,
}

/// Parse a target scan and validate its required fields and unique target IDs.
pub fn parse_scan(input: &str) -> Result<TargetScan, String> {
    let value: Value = serde_json::from_str(input)
        .map_err(|error| format!("target scan JSON parse failed: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "target scan must be a JSON object".to_owned())?;
    let captured_at = required_string(object, "captured_at", "target scan")?.to_owned();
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
        let id = required_string(target_object, "id", &context)?.to_owned();
        if id.trim().is_empty() {
            return Err(format!("{context} field id must not be empty"));
        }
        let name = required_string(target_object, "name", &context)?.to_owned();
        let orbit_value = target_object
            .get("orbit")
            .ok_or_else(|| format!("{context} is missing field orbit"))?;
        let orbit_object = orbit_value
            .as_object()
            .ok_or_else(|| format!("{context} field orbit must be an object"))?;
        let mut orbit = BTreeMap::new();
        for (parameter, value) in orbit_object {
            let number = value.as_number().ok_or_else(|| {
                format!("{context} orbit parameter {parameter:?} must be numeric")
            })?;
            orbit.insert(parameter.clone(), number.clone());
        }
        let target = Target {
            id: id.clone(),
            name,
            orbit,
        };
        if parsed_targets.insert(id.clone(), target).is_some() {
            return Err(format!("duplicate target id {id:?}"));
        }
    }

    Ok(TargetScan {
        captured_at,
        targets: parsed_targets,
    })
}

/// Compare two parsed scans by stable target ID and orbit parameters.
pub fn compare(before: &TargetScan, after: &TargetScan) -> TargetScanDiff {
    let mut added = Vec::new();
    let mut changed = Vec::new();
    for (id, after_target) in &after.targets {
        match before.targets.get(id) {
            None => added.push(after_target.clone()),
            Some(before_target) => {
                let parameters = compare_parameters(&before_target.orbit, &after_target.orbit);
                if !parameters.is_empty() {
                    changed.push(ChangedTarget {
                        id: id.clone(),
                        parameters,
                    });
                }
            }
        }
    }
    let removed = before
        .targets
        .iter()
        .filter(|(id, _)| !after.targets.contains_key(*id))
        .map(|(_, target)| target.clone())
        .collect();

    TargetScanDiff {
        before_captured_at: before.captured_at.clone(),
        after_captured_at: after.captured_at.clone(),
        added,
        removed,
        changed,
    }
}

/// Parse and compare two target scan JSON records.
pub fn compare_json(before: &str, after: &str) -> Result<TargetScanDiff, String> {
    Ok(compare(&parse_scan(before)?, &parse_scan(after)?))
}

/// Render a stable JSON report, including null before/after values for added or removed params.
pub fn to_json(diff: &TargetScanDiff) -> String {
    let value = Value::Object(Map::from_iter([
        (
            "before_captured_at".to_owned(),
            Value::String(diff.before_captured_at.clone()),
        ),
        (
            "after_captured_at".to_owned(),
            Value::String(diff.after_captured_at.clone()),
        ),
        (
            "added".to_owned(),
            Value::Array(diff.added.iter().map(target_json).collect()),
        ),
        (
            "removed".to_owned(),
            Value::Array(diff.removed.iter().map(target_json).collect()),
        ),
        (
            "changed".to_owned(),
            Value::Array(
                diff.changed
                    .iter()
                    .map(|target| {
                        let parameters = target
                            .parameters
                            .iter()
                            .map(|parameter| {
                                Value::Object(Map::from_iter([
                                    ("name".to_owned(), Value::String(parameter.name.clone())),
                                    (
                                        "before".to_owned(),
                                        parameter
                                            .before
                                            .clone()
                                            .map(Value::Number)
                                            .unwrap_or(Value::Null),
                                    ),
                                    (
                                        "after".to_owned(),
                                        parameter
                                            .after
                                            .clone()
                                            .map(Value::Number)
                                            .unwrap_or(Value::Null),
                                    ),
                                ]))
                            })
                            .collect();
                        Value::Object(Map::from_iter([
                            ("id".to_owned(), Value::String(target.id.clone())),
                            ("parameters".to_owned(), Value::Array(parameters)),
                        ]))
                    })
                    .collect(),
            ),
        ),
    ]));
    serde_json::to_string_pretty(&value).expect("serializing a JSON value cannot fail")
}

/// Render one row per added/removed target or changed orbit parameter.
pub fn to_table(diff: &TargetScanDiff) -> String {
    let mut output = String::from("变化\t目标ID\t参数\t之前\t之后\n");
    for target in &diff.added {
        writeln!(output, "新增\t{}\t-\t-\t-", table_text(&target.id)).unwrap();
    }
    for target in &diff.removed {
        writeln!(output, "移除\t{}\t-\t-\t-", table_text(&target.id)).unwrap();
    }
    for target in &diff.changed {
        for parameter in &target.parameters {
            writeln!(
                output,
                "变化\t{}\t{}\t{}\t{}",
                table_text(&target.id),
                table_text(&parameter.name),
                parameter
                    .before
                    .as_ref()
                    .map(Number::to_string)
                    .unwrap_or_else(|| "-".to_owned()),
                parameter
                    .after
                    .as_ref()
                    .map(Number::to_string)
                    .unwrap_or_else(|| "-".to_owned()),
            )
            .unwrap();
        }
    }
    if diff.added.is_empty() && diff.removed.is_empty() && diff.changed.is_empty() {
        output.push_str("无变化\t-\t-\t-\t-\n");
    }
    output
}

fn compare_parameters(
    before: &BTreeMap<String, Number>,
    after: &BTreeMap<String, Number>,
) -> Vec<ParameterChange> {
    let mut parameter_names = before.keys().chain(after.keys()).collect::<Vec<_>>();
    parameter_names.sort();
    parameter_names.dedup();
    parameter_names
        .into_iter()
        .filter_map(|name| {
            let before_value = before.get(name);
            let after_value = after.get(name);
            if before_value
                .zip(after_value)
                .is_some_and(|(before, after)| numbers_equal(before, after))
                || (before_value.is_none() && after_value.is_none())
            {
                None
            } else {
                Some(ParameterChange {
                    name: name.clone(),
                    before: before_value.cloned(),
                    after: after_value.cloned(),
                })
            }
        })
        .collect()
}

fn numbers_equal(left: &Number, right: &Number) -> bool {
    if left == right {
        return true;
    }

    if left.is_f64() {
        return float_matches_integer(left, right);
    }
    if right.is_f64() {
        return float_matches_integer(right, left);
    }
    false
}

fn float_matches_integer(float: &Number, integer: &Number) -> bool {
    let Some(float_value) = float.as_f64() else {
        return false;
    };
    if !float_value.is_finite() || float_value.fract() != 0.0 {
        return false;
    }

    if let Some(integer_value) = integer.as_i64() {
        const I64_UPPER_BOUND: f64 = 9_223_372_036_854_775_808.0;
        if float_value < -I64_UPPER_BOUND || float_value >= I64_UPPER_BOUND {
            return false;
        }
        let float_as_integer = float_value as i64;
        float_as_integer == integer_value && float_as_integer as f64 == float_value
    } else if let Some(integer_value) = integer.as_u64() {
        const U64_UPPER_BOUND: f64 = 18_446_744_073_709_551_616.0;
        if !(0.0..U64_UPPER_BOUND).contains(&float_value) {
            return false;
        }
        let float_as_integer = float_value as u64;
        float_as_integer == integer_value && float_as_integer as f64 == float_value
    } else {
        false
    }
}

fn required_string<'a>(
    object: &'a Map<String, Value>,
    field: &str,
    context: &str,
) -> Result<&'a str, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{context} field {field} must be a string"))
}

fn target_json(target: &Target) -> Value {
    let mut orbit = Map::new();
    for (parameter, value) in &target.orbit {
        orbit.insert(parameter.clone(), Value::Number(value.clone()));
    }
    Value::Object(Map::from_iter([
        ("id".to_owned(), Value::String(target.id.clone())),
        ("name".to_owned(), Value::String(target.name.clone())),
        ("orbit".to_owned(), Value::Object(orbit)),
    ]))
}

fn table_text(value: &str) -> String {
    value.replace(['\t', '\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(captured_at: &str, targets: &str) -> String {
        format!(r#"{{"captured_at":"{captured_at}","targets":[{targets}]}}"#)
    }

    #[test]
    fn compares_added_removed_and_parameter_changes_in_stable_order() {
        let before = scan(
            "2026-01-01T00:00:00Z",
            r#"{"id":"z","name":"Old Z","orbit":{"x":1,"gone":4}},
               {"id":"a","name":"Old A","orbit":{"same":8}}"#,
        );
        let after = scan(
            "2026-01-02T00:00:00Z",
            r#"{"id":"z","name":"Renamed Z","orbit":{"x":2,"new":3}},
               {"id":"b","name":"New B","orbit":{"x":9}}"#,
        );

        let diff = compare_json(&before, &after).unwrap();
        assert_eq!(
            diff.added
                .iter()
                .map(|target| target.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        assert_eq!(
            diff.removed
                .iter()
                .map(|target| target.id.as_str())
                .collect::<Vec<_>>(),
            ["a"]
        );
        assert_eq!(
            diff.changed
                .iter()
                .map(|target| target.id.as_str())
                .collect::<Vec<_>>(),
            ["z"]
        );
        assert_eq!(
            diff.changed[0]
                .parameters
                .iter()
                .map(|change| change.name.as_str())
                .collect::<Vec<_>>(),
            ["gone", "new", "x"]
        );
        assert!(diff.changed[0].parameters[0].after.is_none());
        assert!(diff.changed[0].parameters[1].before.is_none());
        assert!(to_json(&diff).contains("\"before\": null"));
        assert!(to_table(&diff).contains("变化\tz\tnew\t-\t3"));
    }

    #[test]
    fn ignores_name_only_changes() {
        let before = scan("t1", r#"{"id":"one","name":"Old","orbit":{"x":1}}"#);
        let after = scan("t2", r#"{"id":"one","name":"New","orbit":{"x":1}}"#);

        let diff = compare_json(&before, &after).unwrap();
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert!(diff.changed.is_empty());
    }

    #[test]
    fn treats_integer_and_equivalent_float_parameters_as_equal() {
        let before = scan("t1", r#"{"id":"one","name":"One","orbit":{"x":1}}"#);
        let after = scan("t2", r#"{"id":"one","name":"One","orbit":{"x":1.0}}"#);

        let diff = compare_json(&before, &after).unwrap();
        assert!(diff.changed.is_empty());
    }

    #[test]
    fn rejects_duplicate_ids() {
        let input = scan(
            "t1",
            r#"{"id":"one","name":"A","orbit":{}},
               {"id":"one","name":"B","orbit":{}}"#,
        );
        assert!(parse_scan(&input)
            .unwrap_err()
            .contains("duplicate target id"));
    }

    #[test]
    fn rejects_malformed_records_and_non_numeric_parameters() {
        assert!(parse_scan("not JSON").is_err());
        assert!(parse_scan(r#"{"captured_at":"t1","targets":{}}"#).is_err());
        assert!(parse_scan(&scan("t1", r#"{"id":" ","name":"A","orbit":{}}"#)).is_err());
        assert!(parse_scan(&scan("t1", r#"{"id":"one","name":"A","orbit":{"x":"1"}}"#)).is_err());
    }
}
