use std::error::Error;
use std::path::Path;
use std::process::{Command, Output};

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
    let help_output = run_cli(&executable, repository_root, &["scan", "--help"])?;
    if !help_output.status.success() {
        return Err(format!(
            "读取 scan 帮助失败：{}",
            String::from_utf8_lossy(&help_output.stderr)
        )
        .into());
    }

    let help = String::from_utf8(help_output.stdout)?;
    for option in ["--files", "--sort-by", "--limit"] {
        if option_help(&help, option).is_none() {
            return Err(format!("scan 帮助缺少参数 {option}：{help}").into());
        }
    }
    let sort_by_help = option_help(&help, "--sort-by").expect("已确认 --sort-by 存在");
    let normalized_sort_by_help = sort_by_help
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !normalized_sort_by_help.contains("--sort-by <方式>")
        || !normalized_sort_by_help.contains("possible values: size, modified, path")
    {
        return Err(format!(
            "scan 帮助未将 size/modified/path 列为 --sort-by 的选项：{sort_by_help}"
        )
        .into());
    }
    let limit_help = option_help(&help, "--limit").expect("已确认 --limit 存在");
    if !limit_help.contains("--limit <数量>") {
        return Err(format!("scan 帮助未显示 --limit 的数量参数：{limit_help}").into());
    }

    let scan_output = run_cli(
        &executable,
        repository_root,
        &[
            "scan",
            "examples/ranked_targets",
            "--files",
            "--sort-by",
            "size",
            "--limit",
            "2",
        ],
    )?;
    if !scan_output.status.success() {
        return Err(format!(
            "正式 CLI 排序扫描失败：{}",
            String::from_utf8_lossy(&scan_output.stderr)
        )
        .into());
    }

    let stdout = String::from_utf8(scan_output.stdout)?;
    let sort_header = "按文件大小从高到低排序，显示前 2 项";
    if !stdout.contains(sort_header) {
        return Err(format!("扫描输出未说明 size 排序依据：{stdout}").into());
    }

    let listing_start = stdout.find(sort_header).ok_or("排序清单标题丢失")?;
    let listing = stdout[listing_start..]
        .lines()
        .skip(1)
        .take_while(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let listing_rows = listing.lines().skip(1).count();
    if listing_rows != 2 {
        return Err(
            format!("应显示恰好两条目标记录，实际显示 {listing_rows} 条：{listing}").into(),
        );
    }
    let expected_names = ["Target-Delta-04.json", "Target-Gamma-03.json"];
    let visible_target_names: Vec<_> = listing
        .lines()
        .flat_map(|line| {
            [
                "Target-Alpha-01.json",
                "Target-Beta-02.json",
                "Target-Gamma-03.json",
                "Target-Delta-04.json",
            ]
            .into_iter()
            .filter(move |name| line.contains(name))
        })
        .collect();
    if visible_target_names != expected_names {
        return Err(format!(
            "应仅按降序显示 Delta、Gamma 两个最大目标记录，实际为 {visible_target_names:?}：{listing}"
        )
        .into());
    }

    print!("{stdout}");
    println!("PASS: CLI 帮助包含 size 排序参数，扫描仅按大小降序显示前两条目标记录");
    Ok(())
}

fn option_help(help: &str, option: &str) -> Option<String> {
    let mut block = String::new();
    let mut found = false;
    for line in help.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("--") {
            if found {
                break;
            }
            found = trimmed.split_whitespace().next() == Some(option);
        }
        if found {
            block.push_str(line);
            block.push('\n');
        }
    }
    found.then_some(block)
}

fn run_cli(
    executable: &Path,
    working_directory: &Path,
    arguments: &[&str],
) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(executable)
        .current_dir(working_directory)
        .args(arguments)
        .output()?)
}
