use clap::{Parser, Subcommand};
use std::error::Error;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Parser)]
#[command(
    name = "spacehound",
    version,
    about = "本地磁盘空间侦察与安全去重工作台",
    long_about = "递归统计目录占用、定位大文件和重复内容。重复文件扫描只读取文件；网页用于浏览重复组、复制路径和导出 CSV，人工核对清单后再自行清理。"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 扫描目录并显示空间统计、大文件和重复组
    Scan {
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
    },
    /// 按内容查找重复文件并显示副本占用与可释放空间
    #[command(alias = "dupes")]
    Duplicates {
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
    },
    /// 生成待人工确认的重复文件候选清单（不会删除文件）
    Candidates {
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 将清单写入指定文件；省略时输出到终端
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 启动本地 Web 检查界面
    Web {
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 本地监听地址
        #[arg(long, default_value = "127.0.0.1:7878", value_name = "地址")]
        bind: String,
    },
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    match args.command {
        Command::Scan { path } => {
            let report = spacehound::scan(&path)?;
            print_scan_report(&report);
        }
        Command::Duplicates { path } => {
            let report = spacehound::scan(&path)?;
            print_duplicates(&report);
        }
        Command::Candidates { path, output } => {
            let report = spacehound::scan(&path)?;
            let manifest = candidate_manifest(&report);
            if let Some(output) = output {
                fs::write(&output, manifest)?;
                println!("候选清单已写入：{}", output.display());
            } else {
                print!("{manifest}");
                io::stdout().flush()?;
            }
        }
        Command::Web { path, bind } => spacehound::web::serve(&path, &bind)?,
    }
    Ok(())
}

fn print_scan_report(report: &spacehound::ScanReport) {
    println!("Spacehound 扫描结果：{}", report.root.display());
    println!(
        "总占用 {} · {} 个文件 · {} 个目录",
        format_bytes(report.total_bytes),
        report.files.len(),
        report.directories.len()
    );

    println!("\n目录占用排行：");
    let mut directories: Vec<_> = report.dir_sizes.iter().collect();
    directories.sort_by(|(path_a, size_a), (path_b, size_b)| {
        size_b.cmp(size_a).then_with(|| path_a.cmp(path_b))
    });
    if directories.is_empty() {
        println!("  （没有可统计的子目录）");
    } else {
        for (path, size) in directories.into_iter().take(10) {
            println!("  {:>10}  {}", format_bytes(*size), path.display());
        }
    }

    println!("\n大文件排行：");
    if report.largest_files.is_empty() {
        println!("  （没有文件）");
    } else {
        for file in &report.largest_files {
            println!("  {:>10}  {}", format_bytes(file.size), file.path.display());
        }
    }

    println!("\n文件类型分布：");
    if report.type_stats.is_empty() {
        println!("  （没有文件）");
    } else {
        for (kind, stats) in &report.type_stats {
            println!(
                "  {:>10}  {:>6} 个文件  {}",
                format_bytes(stats.bytes),
                stats.files,
                kind
            );
        }
    }

    println!(
        "\n重复文件：{} 组，可释放空间 {}",
        report.duplicate_groups.len(),
        format_bytes(
            report
                .duplicate_groups
                .iter()
                .map(|group| group.reclaimable_bytes)
                .sum()
        )
    );
    if !report.duplicate_groups.is_empty() {
        println!(
            "运行 `spacehound duplicates {}` 查看详情。",
            report.root.display()
        );
    }
}

fn print_duplicates(report: &spacehound::ScanReport) {
    let duplicate_occupied: u64 = report
        .duplicate_groups
        .iter()
        .map(|group| group.duplicate_bytes)
        .sum();
    let reclaimable: u64 = report
        .duplicate_groups
        .iter()
        .map(|group| group.reclaimable_bytes)
        .sum();
    println!(
        "重复文件扫描：{} · {} 组 · 重复文件占用 {} · 可释放空间 {}",
        report.root.display(),
        report.duplicate_groups.len(),
        format_bytes(duplicate_occupied),
        format_bytes(reclaimable)
    );
    if report.duplicate_groups.is_empty() {
        println!("没有发现内容完全相同的重复文件。");
        return;
    }

    for (index, group) in report.duplicate_groups.iter().enumerate() {
        println!(
            "\n第 {} 组：{} 个文件 · 单个 {} · 文件占用合计 {} · 可释放 {}",
            index + 1,
            group.files.len(),
            format_bytes(group.size),
            format_bytes(group.duplicate_bytes),
            format_bytes(group.reclaimable_bytes)
        );
        for file in &group.files {
            println!("  {}", file.path.display());
        }
    }
    println!(
        "\n可用 `spacehound candidates {}` 生成供人工检查的清单；本命令不会修改或删除文件。",
        report.root.display()
    );
}

fn candidate_manifest(report: &spacehound::ScanReport) -> String {
    let candidate_count: usize = report
        .duplicate_groups
        .iter()
        .map(|group| group.files.len().saturating_sub(1))
        .sum();
    let mut manifest = String::new();
    let _ = writeln!(
        manifest,
        "# Spacehound 重复文件候选清单\n# 根目录：{}\n# 候选文件：{} 个\n# 规则：每组保留排序后的第一个路径，其余路径列为候选；此清单不会执行删除。",
        escaped_path(&report.root),
        candidate_count
    );
    for (index, group) in report.duplicate_groups.iter().enumerate() {
        let _ = writeln!(
            manifest,
            "\n# 第 {} 组：每个文件 {}，组内可释放 {}",
            index + 1,
            format_bytes(group.size),
            format_bytes(group.reclaimable_bytes)
        );
        if let Some(keep) = group.files.first() {
            let _ = writeln!(manifest, "保留\t{}", escaped_path(&keep.path));
        }
        for candidate in group.files.iter().skip(1) {
            let _ = writeln!(manifest, "候选\t{}", escaped_path(&candidate.path));
        }
    }
    manifest
}

fn escaped_path(path: &Path) -> String {
    path.to_string_lossy().escape_debug().to_string()
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
