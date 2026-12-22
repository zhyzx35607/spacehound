use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
    let scan_root = repository_root.join("examples/object_search");
    let temporary_root = std::env::temp_dir().join(format!(
        "spacehound-object-search-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&temporary_root)?;
    let temporary_directory = TemporaryDirectory(temporary_root);
    let export_path = temporary_directory.0.join("匹配结果.csv");

    let output = Command::new(executable)
        .arg("scan")
        .arg(&scan_root)
        .args(["--path-contains", "TaRgEt", "--export-filtered-csv"])
        .arg(&export_path)
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "正式 CLI 执行失败：{}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }

    let stdout = String::from_utf8(output.stdout)?;
    let csv = fs::read_to_string(&export_path)?;
    let matching_paths = [
        scan_root.join("目标/Alpha-Target-01.json"),
        scan_root.join("目标/target-orbit-02.txt"),
    ];
    let unmatched_path = scan_root.join("参考/说明.txt");

    if !stdout.contains("匹配文件：2 个") {
        return Err(format!("筛选结果数量不符：{stdout}").into());
    }
    for path in matching_paths {
        let path = path.to_string_lossy();
        if !stdout.contains(path.as_ref()) || !csv.contains(path.as_ref()) {
            return Err(format!("筛选结果或 CSV 缺少命中路径：{path}").into());
        }
    }
    if stdout.contains(&unmatched_path.to_string_lossy() as &str)
        || csv.contains(&unmatched_path.to_string_lossy() as &str)
        || csv.lines().count() != 3
    {
        return Err(format!("CSV 未严格对应两条匹配结果：{csv}").into());
    }

    println!("PASS: CLI 名称片段筛选与导出均返回两条匹配路径，且排除未命中项");
    Ok(())
}
