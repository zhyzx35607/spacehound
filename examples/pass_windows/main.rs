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
    let build = Command::new("cargo")
        .args(["build", "--locked", "--bin", "spacehound"])
        .current_dir(repository_root)
        .status()?;
    if !build.success() {
        return Err("构建正式 spacehound CLI 失败".into());
    }

    let executable_name = format!("spacehound{}", std::env::consts::EXE_SUFFIX);
    let executable = std::env::current_exe()?
        .parent()
        .ok_or("无法确定示例程序所在目录")?
        .parent()
        .ok_or("无法确定 spacehound 二进制目录")?
        .join(executable_name);

    let temporary_root = std::env::temp_dir().join(format!(
        "spacehound-pass-windows-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&temporary_root)?;
    let temporary_directory = TemporaryDirectory(temporary_root);
    let input = temporary_directory.0.join("targets.json");
    fs::write(&input, include_str!("targets.json"))?;

    let overlap = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "2026-12-23T10:04:00Z",
        "2026-12-23T10:12:00Z",
    )?;
    ensure_output(
        overlap,
        &[
            "捕获时间：2026-12-23T00:00:00Z",
            "查询位置：35, 139",
            "查询时间：2026-12-23T10:04:00Z 至 2026-12-23T10:12:00Z",
            "demo-alpha\t示例阿尔法\t2026-12-23T10:00:00Z\t2026-12-23T10:08:00Z\t64.2\t0",
            "demo-beta\t示例贝塔\t2026-12-23T10:08:00Z\t2026-12-23T10:16:00Z\t38.5\t0",
        ],
        &["demo-alpha", "demo-beta"],
        "已有窗口查询",
    )?;

    let boundary = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "2026-12-23T10:08:00Z",
        "2026-12-23T10:08:00Z",
    )?;
    ensure_output(
        boundary,
        &[
            "查询时间：2026-12-23T10:08:00Z 至 2026-12-23T10:08:00Z",
            "demo-alpha\t示例阿尔法\t2026-12-23T10:00:00Z\t2026-12-23T10:08:00Z\t64.2\t0",
            "demo-beta\t示例贝塔\t2026-12-23T10:08:00Z\t2026-12-23T10:16:00Z\t38.5\t0",
        ],
        &["demo-alpha", "demo-beta"],
        "时间边界查询",
    )?;

    let no_match = run_pass_windows(
        &executable,
        repository_root,
        &input,
        "2026-12-23T13:00:00Z",
        "2026-12-23T13:10:00Z",
    )?;
    ensure_output(
        no_match,
        &[
            "查询时间：2026-12-23T13:00:00Z 至 2026-12-23T13:10:00Z",
            "无匹配过境窗口",
        ],
        &[],
        "无匹配窗口查询",
    )?;

    println!("PASS: pass-windows 已通过已有窗口、时间边界和无匹配窗口场景");
    Ok(())
}

fn run_pass_windows(
    executable: &Path,
    working_directory: &Path,
    input: &Path,
    start: &str,
    end: &str,
) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(executable)
        .current_dir(working_directory)
        .args([
            "pass-windows",
            "--input",
            input.to_str().ok_or("输入文件路径不是有效 UTF-8")?,
            "--latitude",
            "35",
            "--longitude",
            "139",
            "--start",
            start,
            "--end",
            end,
        ])
        .output()?)
}

fn ensure_output(
    output: Output,
    expected_lines: &[&str],
    expected_target_ids: &[&str],
    operation: &str,
) -> Result<(), Box<dyn Error>> {
    if !output.status.success() {
        return Err(format!(
            "{operation}失败：{}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let stdout = String::from_utf8(output.stdout)?;
    println!("\n--- {operation} ---\n{stdout}");
    for expected in expected_lines {
        if !stdout.lines().any(|line| line == *expected) {
            return Err(format!("{operation}缺少 {expected:?}：{stdout}").into());
        }
    }
    let target_ids = stdout
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(id, _)| id)
        .filter(|id| *id != "目标ID")
        .collect::<Vec<_>>();
    if target_ids != expected_target_ids {
        return Err(format!(
            "{operation}目标 ID 不匹配，预期 {expected_target_ids:?}，实际 {target_ids:?}"
        )
        .into());
    }
    Ok(())
}
