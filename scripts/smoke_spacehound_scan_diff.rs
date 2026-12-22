use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct TemporaryDirectory(PathBuf);

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let repository_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let executable = spacehound_executable(repository_root)?;
    let temporary_root = std::env::temp_dir().join(format!(
        "spacehound-target-scan-diff-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&temporary_root)?;
    let temporary_directory = TemporaryDirectory(temporary_root);
    let before = repository_root.join("examples/scan_diff/before.json");
    let after = repository_root.join("examples/scan_diff/after.json");
    let comparison_output = temporary_directory.0.join("comparison.json");

    let json_output = Command::new(&executable)
        .arg("scan-diff")
        .arg(&before)
        .arg(&after)
        .args(["--format", "json", "--output"])
        .arg(&comparison_output)
        .output()?;
    ensure_success(&json_output, "execute scan-diff JSON output")?;

    let report: serde_json::Value = serde_json::from_slice(&fs::read(&comparison_output)?)?;
    ensure_target_ids(&report, "added", &["target-3003"])?;
    ensure_target_ids(&report, "removed", &["target-2002"])?;
    let expected_changed = serde_json::json!([{
        "id": "target-1001",
        "parameters": [
            {"name": "eccentricity", "before": 0.001, "after": 0.0015},
            {"name": "inclination_deg", "before": 51.6, "after": 51.62},
            {"name": "raan_deg", "before": 120.0, "after": 120.4},
            {"name": "semi_major_axis_km", "before": 7000.0, "after": 7005.0}
        ]
    }]);
    if report["changed"] != expected_changed {
        return Err(format!(
            "scan-diff orbital changes mismatch: expected {expected_changed}, got {}",
            report["changed"]
        )
        .into());
    }

    let table_output = Command::new(&executable)
        .arg("scan-diff")
        .arg(&before)
        .arg(&after)
        .output()?;
    ensure_success(&table_output, "execute scan-diff table output")?;
    let table = String::from_utf8(table_output.stdout)?;
    let expected_table = concat!(
        "变化\t目标ID\t参数\t之前\t之后\n",
        "新增\ttarget-3003\t-\t-\t-\n",
        "移除\ttarget-2002\t-\t-\t-\n",
        "变化\ttarget-1001\teccentricity\t0.001\t0.0015\n",
        "变化\ttarget-1001\tinclination_deg\t51.6\t51.62\n",
        "变化\ttarget-1001\traan_deg\t120.0\t120.4\n",
        "变化\ttarget-1001\tsemi_major_axis_km\t7000.0\t7005.0\n",
    );
    if table != expected_table {
        return Err(format!(
            "scan-diff table output mismatch: expected {expected_table:?}, got {table:?}"
        )
        .into());
    }

    println!("PASS: scan-diff reports target additions, removals, and exact orbital changes");
    Ok(())
}

fn spacehound_executable(repository_root: &Path) -> Result<PathBuf, Box<dyn Error>> {
    if let Some(executable) = option_env!("CARGO_BIN_EXE_spacehound") {
        let executable = PathBuf::from(executable);
        if executable.is_file() {
            return Ok(executable);
        }
    }
    if let Some(executable) = std::env::var_os("CARGO_BIN_EXE_spacehound") {
        let executable = PathBuf::from(executable);
        if executable.is_file() {
            return Ok(executable);
        }
    }

    let adjacent_executable = std::env::current_exe()?
        .parent()
        .ok_or("cannot determine smoke binary directory")?
        .join(format!("spacehound{}", std::env::consts::EXE_SUFFIX));
    if adjacent_executable.is_file() {
        return Ok(adjacent_executable);
    }

    let build = Command::new("cargo")
        .args(["build", "--locked", "--bin", "spacehound"])
        .current_dir(repository_root)
        .status()?;
    if !build.success() {
        return Err("failed to build the spacehound CLI".into());
    }
    if adjacent_executable.is_file() {
        Ok(adjacent_executable)
    } else {
        Err(format!(
            "spacehound CLI was not found at {} after build",
            adjacent_executable.display()
        )
        .into())
    }
}

fn ensure_target_ids(
    report: &serde_json::Value,
    category: &str,
    expected: &[&str],
) -> Result<(), Box<dyn Error>> {
    let entries = report[category]
        .as_array()
        .ok_or_else(|| format!("scan-diff JSON field {category:?} is missing or not an array"))?;
    let actual = entries
        .iter()
        .map(|target| {
            target["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("scan-diff {category} entry is missing a string id"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let expected = expected
        .iter()
        .map(|id| (*id).to_owned())
        .collect::<Vec<_>>();
    if actual != expected {
        return Err(format!(
            "scan-diff {category} target IDs mismatch: expected {expected:?}, got {actual:?}"
        )
        .into());
    }
    Ok(())
}

fn ensure_success(output: &Output, operation: &str) -> Result<(), Box<dyn Error>> {
    if !output.status.success() {
        return Err(format!(
            "{operation} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(())
}
