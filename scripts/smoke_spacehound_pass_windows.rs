use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn main() -> Result<(), Box<dyn Error>> {
    let repository_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let executable = spacehound_executable(repository_root)?;
    let input = repository_root.join("examples/pass_windows/targets.json");
    if !input.is_file() {
        return Err(format!(
            "offline pass-window fixture is missing: {}",
            input.display()
        )
        .into());
    }

    let overlap = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "--from",
        "2026-12-23T10:04:00Z",
        "--to",
        "2026-12-23T10:12:00Z",
    )?;
    ensure_success(&overlap, "overlapping pass-window query")?;
    let overlap_stdout = String::from_utf8(overlap.stdout)?;
    ensure_contains(
        &overlap_stdout,
        &[
            "查询位置：35, 139",
            "查询时间：2026-12-23T10:04:00Z 至 2026-12-23T10:12:00Z",
            "demo-alpha\t示例阿尔法\t2026-12-23T10:00:00Z\t2026-12-23T10:08:00Z\t64.2",
            "demo-beta\t示例贝塔\t2026-12-23T10:08:00Z\t2026-12-23T10:16:00Z\t38.5",
        ],
        "overlapping pass-window query",
    )?;
    ensure_target_rows(&overlap_stdout, &["demo-alpha", "demo-beta"], 2)?;

    let boundary = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "--start",
        "2026-12-23T10:08:00Z",
        "--end",
        "2026-12-23T10:08:00Z",
    )?;
    ensure_success(&boundary, "inclusive boundary pass-window query")?;
    let boundary_stdout = String::from_utf8(boundary.stdout)?;
    ensure_contains(
        &boundary_stdout,
        &[
            "查询时间：2026-12-23T10:08:00Z 至 2026-12-23T10:08:00Z",
            "demo-alpha\t示例阿尔法\t2026-12-23T10:00:00Z\t2026-12-23T10:08:00Z",
            "demo-beta\t示例贝塔\t2026-12-23T10:08:00Z\t2026-12-23T10:16:00Z",
        ],
        "inclusive boundary pass-window query",
    )?;
    ensure_target_rows(&boundary_stdout, &["demo-alpha", "demo-beta"], 2)?;

    let no_match = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "--from",
        "2026-12-23T13:00:00Z",
        "--to",
        "2026-12-23T13:10:00Z",
    )?;
    ensure_success(&no_match, "no-match pass-window query")?;
    let no_match_stdout = String::from_utf8(no_match.stdout)?;
    ensure_contains(
        &no_match_stdout,
        &["无匹配过境窗口"],
        "no-match pass-window query",
    )?;
    ensure_target_rows(&no_match_stdout, &[], 0)?;

    println!(
        "PASS: pass-windows returns both overlapping targets, keeps the inclusive boundary, and reports no matches"
    );
    Ok(())
}

fn run_pass_windows(
    executable: &Path,
    working_directory: &Path,
    input: &Path,
    start_flag: &str,
    start: &str,
    end_flag: &str,
    end: &str,
) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(executable)
        .current_dir(working_directory)
        .arg("pass-windows")
        .arg(input)
        .args([
            "--latitude",
            "35",
            "--longitude",
            "139",
            start_flag,
            start,
            end_flag,
            end,
        ])
        .output()?)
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

fn ensure_contains(output: &str, expected: &[&str], operation: &str) -> Result<(), Box<dyn Error>> {
    for expected in expected {
        if !output.contains(expected) {
            return Err(format!("{operation} output is missing {expected:?}: {output}").into());
        }
    }
    Ok(())
}

fn ensure_target_rows(
    output: &str,
    expected_ids: &[&str],
    expected_count: usize,
) -> Result<(), Box<dyn Error>> {
    let rows = output
        .lines()
        .filter(|line| {
            line.split_once('\t')
                .is_some_and(|(id, _)| id.starts_with("demo-"))
        })
        .collect::<Vec<_>>();
    if rows.len() != expected_count {
        return Err(format!(
            "pass-window target row count mismatch: expected {expected_count}, got {}: {output}",
            rows.len()
        )
        .into());
    }
    let actual_ids = rows
        .iter()
        .filter_map(|line| line.split_once('\t').map(|(id, _)| id))
        .collect::<Vec<_>>();
    if actual_ids != expected_ids {
        return Err(format!(
            "pass-window target IDs mismatch: expected {expected_ids:?}, got {actual_ids:?}: {output}"
        )
        .into());
    }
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
