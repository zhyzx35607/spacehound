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
    let input = repository_root.join("examples/pass_windows/targets.json");
    if !input.is_file() {
        return Err(format!(
            "offline pass-window fixture is missing: {}",
            input.display()
        )
        .into());
    }
    let temporary_directory = temporary_directory()?;
    let first_calendar = temporary_directory.0.join("cross-day-first.ics");
    let second_calendar = temporary_directory.0.join("cross-day-second.ics");
    let empty_calendar = temporary_directory.0.join("empty.ics");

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

    let cross_day_query = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "--start",
        "2026-12-23T23:50:00Z",
        "--end",
        "2026-12-24T00:10:00Z",
    )?;
    ensure_success(&cross_day_query, "cross-day pass-window query")?;
    let cross_day_stdout = String::from_utf8(cross_day_query.stdout)?;
    ensure_contains(
        &cross_day_stdout,
        &[
            "查询时间：2026-12-23T23:50:00Z 至 2026-12-24T00:10:00Z",
            "demo-alpha\t示例阿尔法\t2026-12-23T23:55:00Z\t2026-12-24T00:05:00Z\t25",
        ],
        "cross-day pass-window query",
    )?;
    ensure_target_rows(&cross_day_stdout, &["demo-alpha"], 1)?;

    let cross_day_export = run_pass_windows_with_ics(
        &executable,
        repository_root,
        &input,
        [
            "--start",
            "2026-12-23T23:50:00Z",
            "--end",
            "2026-12-24T00:10:00Z",
        ],
        Some(&first_calendar),
    )?;
    ensure_success(&cross_day_export, "cross-day ICS export")?;
    ensure_empty_stdout(&cross_day_export, "cross-day ICS export")?;
    ensure_contains(
        &String::from_utf8(cross_day_export.stderr)?,
        &["过境窗口日历已写入："],
        "cross-day ICS export notice",
    )?;
    let first_calendar_text = read_calendar(&first_calendar, 1, "cross-day ICS export")?;
    ensure_contains(
        &first_calendar_text,
        &[
            "DTSTART:20261223T235500Z",
            "DTEND:20261224T000500Z",
            "示例阿尔法",
        ],
        "cross-day ICS export",
    )?;

    let duplicate_export = run_pass_windows_with_ics(
        &executable,
        repository_root,
        &input,
        [
            "--start",
            "2026-12-23T23:50:00Z",
            "--end",
            "2026-12-24T00:10:00Z",
        ],
        Some(&second_calendar),
    )?;
    ensure_success(&duplicate_export, "duplicate cross-day ICS export")?;
    ensure_empty_stdout(&duplicate_export, "duplicate cross-day ICS export")?;
    let second_calendar_text =
        read_calendar(&second_calendar, 1, "duplicate cross-day ICS export")?;
    let first_uids = calendar_uids(&first_calendar_text);
    let second_uids = calendar_uids(&second_calendar_text);
    if first_uids != second_uids {
        return Err(format!(
            "ICS UID is not stable across duplicate exports: first {first_uids:?}, second {second_uids:?}"
        )
        .into());
    }

    let empty_export = run_pass_windows_with_ics(
        &executable,
        repository_root,
        &input,
        [
            "--start",
            "2026-12-24T13:00:00Z",
            "--end",
            "2026-12-24T13:10:00Z",
        ],
        Some(&empty_calendar),
    )?;
    ensure_success(&empty_export, "empty pass-window ICS export")?;
    ensure_empty_stdout(&empty_export, "empty pass-window ICS export")?;
    let empty_stderr = String::from_utf8(empty_export.stderr)?;
    ensure_contains(
        &empty_stderr,
        &["无匹配过境窗口", "过境窗口日历已写入："],
        "empty pass-window ICS export notices",
    )?;
    let empty_calendar_text = read_calendar(&empty_calendar, 0, "empty pass-window ICS export")?;
    if !calendar_uids(&empty_calendar_text).is_empty() {
        return Err("empty pass-window ICS export unexpectedly contains an event UID".into());
    }

    println!(
        "PASS: pass-windows validates overlap, inclusive boundaries, cross-day ICS times, stable UIDs, and empty calendars"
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
    run_pass_windows_with_ics(
        executable,
        working_directory,
        input,
        [start_flag, start, end_flag, end],
        None,
    )
}

fn run_pass_windows_with_ics(
    executable: &Path,
    working_directory: &Path,
    input: &Path,
    time_args: [&str; 4],
    ics: Option<&Path>,
) -> Result<Output, Box<dyn Error>> {
    let mut command = Command::new(executable);
    command
        .current_dir(working_directory)
        .arg("pass-windows")
        .arg(input)
        .args(["--latitude", "35", "--longitude", "139"]);
    command.args(time_args);
    if let Some(ics) = ics {
        command.arg("--ics").arg(ics);
    }
    Ok(command.output()?)
}

fn temporary_directory() -> Result<TemporaryDirectory, Box<dyn Error>> {
    let suffix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = std::env::temp_dir().join(format!(
        "spacehound-pass-windows-smoke-{}-{suffix}",
        std::process::id()
    ));
    fs::create_dir(&path)?;
    Ok(TemporaryDirectory(path))
}

fn read_calendar(
    path: &Path,
    expected_events: usize,
    operation: &str,
) -> Result<String, Box<dyn Error>> {
    let calendar = fs::read_to_string(path).map_err(|error| {
        format!(
            "{operation} did not create a readable ICS file {}: {error}",
            path.display()
        )
    })?;
    ensure_contains(
        &calendar,
        &["BEGIN:VCALENDAR", "VERSION:2.0", "END:VCALENDAR"],
        operation,
    )?;
    let event_count = calendar
        .lines()
        .filter(|line| *line == "BEGIN:VEVENT")
        .count();
    if event_count != expected_events {
        return Err(format!(
            "{operation} event count mismatch: expected {expected_events}, got {event_count}: {calendar}"
        )
        .into());
    }
    Ok(calendar)
}

fn calendar_uids(calendar: &str) -> Vec<String> {
    calendar
        .lines()
        .filter_map(|line| line.strip_prefix("UID:"))
        .map(str::to_owned)
        .collect()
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

fn ensure_empty_stdout(output: &Output, operation: &str) -> Result<(), Box<dyn Error>> {
    if !output.stdout.is_empty() {
        return Err(format!(
            "{operation} unexpectedly wrote to stdout: {}",
            String::from_utf8_lossy(&output.stdout)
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
