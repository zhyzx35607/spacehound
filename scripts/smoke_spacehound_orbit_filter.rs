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
        .ok_or("无法确定冒烟程序所在目录")?
        .join(executable_name);

    let temporary_root = std::env::temp_dir().join(format!(
        "spacehound-orbit-filter-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&temporary_root)?;
    let temporary_directory = TemporaryDirectory(temporary_root);
    let input = temporary_directory.0.join("targets.json");
    fs::write(
        &input,
        include_str!("../examples/orbit_filter/targets.json"),
    )?;

    let default_output = run_targets(&executable, repository_root, &input, &[])?;
    ensure_output(
        default_output,
        &[
            "捕获时间：2026-12-22T12:00:00Z",
            "高度范围（km）：不限",
            "倾角范围（°）：不限",
            "匹配目标：8 / 8",
            "target-no-altitude\t仅有半长轴的目标\t-\t51.62",
            "target-no-orbit-values\t轨道数值缺失目标\t-\t-",
        ],
        &[
            "target-boundary-high",
            "target-inclination-alias",
            "target-low",
            "target-middle",
            "target-no-altitude",
            "target-no-orbit-values",
            "target-outside-altitude",
            "target-outside-inclination",
        ],
        "默认目标扫描输出",
    )?;

    let filtered_output = run_targets(
        &executable,
        repository_root,
        &input,
        &[
            "--min-altitude-km",
            "200",
            "--max-altitude-km",
            "400",
            "--min-inclination-deg",
            "30",
            "--max-inclination-deg",
            "60",
        ],
    )?;
    ensure_output(
        filtered_output,
        &[
            "捕获时间：2026-12-22T12:00:00Z",
            "高度范围（km）：200–400",
            "倾角范围（°）：30–60",
            "匹配目标：4 / 8",
        ],
        &[
            "target-boundary-high",
            "target-inclination-alias",
            "target-low",
            "target-middle",
        ],
        "带范围的目标筛选输出",
    )?;

    let invalid_output = run_targets(
        &executable,
        repository_root,
        &input,
        &["--min-altitude-km", "400", "--max-altitude-km", "200"],
    )?;
    if invalid_output.status.success() {
        return Err("反向高度范围应失败，但正式 CLI 返回成功".into());
    }
    let invalid_stderr = String::from_utf8_lossy(&invalid_output.stderr);
    let invalid_stdout = String::from_utf8_lossy(&invalid_output.stdout);
    let invalid_message = format!("{invalid_stderr}\n{invalid_stdout}");
    if !invalid_message.contains("高度范围无效") {
        return Err(format!("反向范围错误未包含中文范围提示：{invalid_message}").into());
    }

    println!("PASS: targets 默认扫描、轨道范围筛选和反向范围错误均通过正式 spacehound CLI 验证");
    Ok(())
}

fn run_targets(
    executable: &Path,
    working_directory: &Path,
    input: &Path,
    arguments: &[&str],
) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(executable)
        .current_dir(working_directory)
        .arg("targets")
        .arg("--input")
        .arg(input)
        .args(arguments)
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
