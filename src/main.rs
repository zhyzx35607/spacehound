use clap::{Parser, Subcommand};
use std::error::Error;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, clap::Args)]
struct HelpFlags {
    #[arg(short = 'h', long, action = clap::ArgAction::Help, help = "显示帮助信息")]
    _help: Option<bool>,
}

#[derive(Debug, Parser)]
#[command(
    name = "spacehound",
    version,
    disable_help_flag = true,
    disable_help_subcommand = true,
    disable_version_flag = true,
    about = "本地磁盘空间侦察与安全去重工作台",
    long_about = "递归统计目录占用、定位大文件和重复内容。重复文件扫描只读取文件；网页用于浏览重复组、复制路径和导出 CSV，人工核对清单后再自行清理。",
    help_template = "{before-help}{about-with-newline}用法：{usage}\n\n子命令：\n{subcommands}\n\n选项：\n{options}{after-help}"
)]
struct Args {
    #[command(flatten)]
    _help: HelpFlags,
    #[arg(short = 'V', long, action = clap::ArgAction::Version, help = "显示版本信息")]
    _version: Option<bool>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 扫描目录并显示空间统计、文件类型、大文件和重复组
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Scan {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
    },
    /// 扫描目录并按占用从大到小显示目录树
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Treemap {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
    },
    /// 按内容查找重复文件并显示副本占用与可释放空间
    #[command(
        alias = "dupes",
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Duplicates {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
    },
    /// 扫描目录并保存磁盘快照，供之后比较增长和缩减
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Snapshot {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 快照文件路径；省略时保存到扫描目录旁的隐藏文件
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 比较同一路径的两份快照，查看增长目录、缩减目录和新增文件
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Compare {
        #[command(flatten)]
        _help: HelpFlags,
        /// 较早的基线快照
        #[arg(value_name = "旧快照")]
        old_snapshot: PathBuf,
        /// 较新的当前快照
        #[arg(value_name = "新快照")]
        new_snapshot: PathBuf,
    },
    /// 生成待人工确认的重复文件候选清单（不会删除文件）
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Candidates {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 将清单写入指定文件；省略时输出到终端
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 按大小、目录和文件类型筛选大文件，可导出待人工确认的清理清单
    #[command(
        alias = "large",
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    LargeFiles {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 只显示不小于此大小的文件（字节）
        #[arg(long, default_value_t = 0, value_name = "字节")]
        min_size: u64,
        /// 只显示此目录及其子目录中的文件；可用相对扫描目录的路径
        #[arg(long, value_name = "目录")]
        directory: Option<PathBuf>,
        /// 只显示此扩展名的文件，例如 txt 或 .pdf；无扩展名可用 [无扩展名]
        #[arg(long = "type", value_name = "扩展名")]
        file_type: Option<String>,
        /// 将匹配结果导出为清理清单 CSV（不会删除文件）
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 启动本地 Web 检查界面
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Web {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 与当前扫描结果比较并在网页显示增长和缩减
        #[arg(long, value_name = "快照")]
        compare: Option<PathBuf>,
        /// 本地监听地址
        #[arg(long, default_value = "127.0.0.1:7878", value_name = "地址")]
        bind: String,
    },
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    match args.command {
        Command::Scan { path, .. } => {
            let report = spacehound::scan(&path)?;
            print_scan_report(&report);
        }
        Command::Treemap { path, .. } => {
            let report = spacehound::scan(&path)?;
            let tree = spacehound::folder_treemap::build(&report);
            print_treemap(&tree.root, "", true);
        }
        Command::Duplicates { path, .. } => {
            let report = spacehound::scan(&path)?;
            print_duplicates(&report);
        }
        Command::Snapshot { path, output, .. } => {
            let report = spacehound::scan(&path)?;
            let output = output.unwrap_or_else(|| default_snapshot_path(&report.root));
            let output = output_path_outside_root(&report.root, &output, "快照")?;
            spacehound::snapshots::save(&report, &output)?;
            println!("快照已保存：{}", output.display());
            println!(
                "扫描目录：{} · {} 个文件 · 当前总占用 {}",
                report.root.display(),
                report.files.len(),
                format_bytes(report.total_bytes)
            );
        }
        Command::Compare {
            old_snapshot,
            new_snapshot,
            ..
        } => {
            let old = spacehound::snapshots::load(&old_snapshot)?;
            let new = spacehound::snapshots::load(&new_snapshot)?;
            let comparison = spacehound::growth_compare::compare(&old, &new)?;
            print_growth_comparison(&comparison);
        }
        Command::Candidates { path, output, .. } => {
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
        Command::LargeFiles {
            path,
            min_size,
            directory,
            file_type,
            output,
            ..
        } => {
            let report = spacehound::scan(&path)?;
            let filters = spacehound::large_file_review::Filters {
                min_size,
                directory,
                file_type,
            };
            let files = spacehound::large_file_review::filter_files(&report, &filters);
            if let Some(output) = output {
                fs::write(
                    output_path_outside_root(&report.root, &output, "清理清单")?,
                    spacehound::large_file_review::cleaning_manifest(&files),
                )?;
                println!(
                    "清理候选清单已写入：{}（{} 个文件；不会删除文件，请人工确认后再自行清理）",
                    output.display(),
                    files.len(),
                );
            } else if files.is_empty() {
                println!("没有符合筛选条件的大文件。");
            } else {
                println!(
                    "{} 个符合条件的文件（按大小从大到小；不会删除文件）：",
                    files.len()
                );
                println!("{:>12}  {:<14}  文件路径", "大小", "类型");
                for file in files {
                    println!(
                        "{:>12}  {:<14}  {}",
                        format_bytes(file.size),
                        spacehound::large_file_review::file_type(&file.path),
                        file.path.display()
                    );
                }
            }
        }
        Command::Web {
            path,
            compare,
            bind,
            ..
        } => spacehound::web::serve_with_compare(&path, &bind, compare.as_deref())?,
    }
    Ok(())
}

fn output_path_outside_root(root: &Path, output: &Path, description: &str) -> io::Result<PathBuf> {
    let resolved = if output.exists() {
        fs::canonicalize(output)?
    } else {
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = fs::canonicalize(parent)?;
        let name = output.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "快照输出路径必须是文件路径")
        })?;
        parent.join(name)
    };
    if resolved.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{description}文件必须保存在扫描目录之外，否则会被计入后续扫描。请用 --output 指定目录外路径。"
            ),
        ));
    }
    Ok(resolved)
}

fn default_snapshot_path(root: &Path) -> PathBuf {
    let name = root
        .file_name()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| std::ffi::OsStr::new("root"));
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    root.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            ".{}.spacehound-{timestamp}.snapshot",
            name.to_string_lossy()
        ))
}

fn print_growth_comparison(report: &spacehound::growth_compare::GrowthReport) {
    println!("磁盘变化比较：{}", report.root.display());
    if let Some(root_change) = report
        .directories
        .iter()
        .find(|change| change.path == report.root)
    {
        println!(
            "扫描目录净变化：{} · 当前总占用 {}",
            signed_bytes(root_change.delta),
            format_bytes(root_change.current_size)
        );
    }

    println!("\n增长最多的目录：");
    let growth = report
        .directories
        .iter()
        .filter(|change| change.path != report.root && change.delta > 0)
        .collect::<Vec<_>>();
    if growth.is_empty() {
        println!("  （没有增长的子目录）");
    } else {
        for change in growth {
            println!(
                "  {:>10}  当前 {:>10}  {}",
                signed_bytes(change.delta),
                format_bytes(change.current_size),
                change.path.display()
            );
        }
    }

    println!("\n缩减最多的目录：");
    let shrink = report
        .directories
        .iter()
        .filter(|change| change.path != report.root && change.delta < 0)
        .collect::<Vec<_>>();
    if shrink.is_empty() {
        println!("  （没有缩减的子目录）");
    } else {
        for change in shrink {
            println!(
                "  {:>10}  当前 {:>10}  {}",
                signed_bytes(change.delta),
                format_bytes(change.current_size),
                change.path.display()
            );
        }
    }

    println!("\n新增大文件：");
    if report.new_files.is_empty() {
        println!("  （没有新增文件）");
    } else {
        for file in &report.new_files {
            println!("  {:>10}  {}", format_bytes(file.size), file.path.display());
        }
    }
}

fn signed_bytes(bytes: i128) -> String {
    let sign = if bytes >= 0 { "+" } else { "−" };
    format!("{sign}{}", format_bytes(bytes.unsigned_abs() as u64))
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

    println!("\n文件类型汇总（按占用从高到低）：");
    let type_summary = spacehound::filetype_map::summarize(&report.files);
    if report.files.is_empty() {
        println!("  （没有文件）");
    } else {
        for category in type_summary {
            println!(
                "  {:<6} {:>6} 个文件  {:>10}  {:>5.1}%",
                category.category.label(),
                category.files,
                format_bytes(category.bytes),
                category.percent
            );
            for extension in category.extensions {
                println!(
                    "    {:<14} {:>6} 个文件  {:>10}  {:>5.1}%",
                    extension.extension,
                    extension.files,
                    format_bytes(extension.bytes),
                    extension.percent
                );
            }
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

fn print_treemap(entry: &spacehound::folder_treemap::TreemapEntry, prefix: &str, is_root: bool) {
    use spacehound::folder_treemap::EntryKind;

    if is_root {
        println!("目录树状图（按大小从大到小）：");
        println!("{} ({} B)", entry.path.display(), entry.size);
    }

    for (index, child) in entry.children.iter().enumerate() {
        let is_last = index + 1 == entry.children.len();
        let connector = if is_last { "└── " } else { "├── " };
        let kind = match child.kind {
            EntryKind::Directory => "目录",
            EntryKind::File => "文件",
        };
        println!(
            "{prefix}{connector}{}  {} ({} B)",
            child.path.display(),
            kind,
            child.size
        );
        let child_prefix = format!("{prefix}{}", if is_last { "    " } else { "│   " });
        print_treemap(child, &child_prefix, false);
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
