use clap::{Parser, Subcommand};
use std::error::Error;
use std::fmt::Write as FmtWrite;
use std::fs::{self, OpenOptions};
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
    long_about = "递归统计目录占用、定位大文件、重复内容和空目录。重复文件扫描只读取文件；空目录仅在逐项确认后尝试非递归删除。网页用于浏览重复组、复制路径和导出 CSV，人工核对清单后再自行清理。",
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
    /// 查找空目录，可导出清单或逐项确认后删除
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    EmptyFolders {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 将空目录清单导出为 CSV 文件
        #[arg(long, value_name = "文件")]
        output: Option<PathBuf>,
        /// 逐项询问后仅删除仍为空的目录
        #[arg(long)]
        delete: bool,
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
        /// 将重复组详情导出为 CSV 清单（不会删除文件）
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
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
        #[arg(short, long, value_name = "文件", conflicts_with = "name")]
        output: Option<PathBuf>,
        /// 保存为此名称的具名快照，存放在扫描目录旁
        #[arg(long, value_name = "名称")]
        name: Option<String>,
    },
    /// 列出指定扫描目录已保存的具名快照
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Snapshots {
        #[command(flatten)]
        _help: HelpFlags,
        /// 快照对应的扫描目录
        #[arg(value_name = "路径")]
        path: PathBuf,
    },
    /// 删除指定扫描目录中的具名快照
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    SnapshotDelete {
        #[command(flatten)]
        _help: HelpFlags,
        /// 快照对应的扫描目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 要删除的快照名称
        #[arg(value_name = "名称")]
        name: String,
    },
    /// 比较同一路径的两份快照，可导出新增、删除和大小变化文件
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
        /// 将变化清单导出为 CSV
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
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
    /// 按最后修改时间查看文件年龄分布，并筛选具体文件清单
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    FileAge {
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
        /// 只显示此日期（含）之后修改的文件，格式为 YYYY-MM-DD
        #[arg(long, value_name = "YYYY-MM-DD")]
        modified_after: Option<String>,
        /// 只显示此日期（含）之前修改的文件，格式为 YYYY-MM-DD
        #[arg(long, value_name = "YYYY-MM-DD")]
        modified_before: Option<String>,
        /// 文件排序方式：size 或 modified
        #[arg(long, value_parser = ["size", "modified"], default_value = "modified")]
        sort: String,
        /// 将匹配结果导出为 CSV 清单（不会删除文件）
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 汇总各文件类型占用，并查看其直属目录分布
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Types {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 将类型占用及直属目录分布导出为 CSV
        #[arg(long, value_name = "文件")]
        export: Option<PathBuf>,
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
            let empty_folders = spacehound::empty_folder_finder::find_empty_folders(&report.root)?;
            print_empty_folders(&empty_folders);
        }
        Command::EmptyFolders {
            path,
            output,
            delete,
            ..
        } => {
            let root = fs::canonicalize(&path)?;
            let folders =
                spacehound::empty_folder_finder::find_empty_folders(&root).map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("扫描空目录失败（{}）：{error}", root.display()),
                    )
                })?;
            print_empty_folders(&folders);
            if let Some(output) = output {
                let output = output_path_outside_root(&root, &output, "空目录清单")?;
                spacehound::empty_folder_finder::write_csv(&output, &folders).map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("无法写入空目录 CSV（{}）：{error}", output.display()),
                    )
                })?;
                println!("空目录清单已导出：{}", output.display());
            }
            if delete {
                let mut failed = false;
                for folder in folders {
                    if !confirm_empty_folder_removal(&folder)? {
                        println!("已跳过：{}", folder.display());
                        continue;
                    }
                    match spacehound::empty_folder_finder::remove_empty_folder(&folder) {
                        Ok(()) => println!("已删除空目录：{}", folder.display()),
                        Err(error) => {
                            eprintln!("删除空目录失败（{}）：{error}", folder.display());
                            failed = true;
                        }
                    }
                }
                if failed {
                    return Err(io::Error::other("部分空目录删除失败；请检查上方错误信息。").into());
                }
            }
        }
        Command::Treemap { path, .. } => {
            let report = spacehound::scan(&path)?;
            let tree = spacehound::folder_treemap::build(&report);
            print_treemap(&tree.root, "", true);
        }
        Command::Duplicates { path, output, .. } => {
            let report = spacehound::scan(&path)?;
            print_duplicates(&report);
            if let Some(output) = output {
                let output_path = output_path_outside_root(&report.root, &output, "重复文件清单")?;
                fs::write(
                    output_path,
                    spacehound::duplicate_files::csv_manifest(&report),
                )?;
                println!("\n重复文件清单已导出：{}（不会删除文件）", output.display());
            }
        }
        Command::Snapshot {
            path, output, name, ..
        } => {
            let report = spacehound::scan(&path)?;
            let output = if let Some(name) = name {
                spacehound::snapshots::save_named(&report, &name)?
            } else {
                let output = output.unwrap_or_else(|| default_snapshot_path(&report.root));
                let output = output_path_outside_root(&report.root, &output, "快照")?;
                spacehound::snapshots::save(&report, &output)?;
                output
            };
            println!("快照已保存：{}", output.display());
            println!(
                "扫描目录：{} · {} 个文件 · 当前总占用 {}",
                report.root.display(),
                report.files.len(),
                format_bytes(report.total_bytes)
            );
        }
        Command::Snapshots { path, .. } => {
            let snapshots = spacehound::snapshots::list_named(&path)?;
            if snapshots.is_empty() {
                println!(
                    "此扫描目录尚无具名快照：{}",
                    fs::canonicalize(path)?.display()
                );
            } else {
                println!("已保存的具名快照：");
                for snapshot in snapshots {
                    println!(
                        "  {} · {} · {} 个文件 · 占用 {} · {}",
                        snapshot.name,
                        format_timestamp(snapshot.captured_at),
                        snapshot.files,
                        format_bytes(snapshot.total_bytes),
                        snapshot.path.display()
                    );
                }
            }
        }
        Command::SnapshotDelete { path, name, .. } => {
            let deleted = spacehound::snapshots::delete_named(&path, &name)?;
            println!("已删除快照“{name}”：{}", deleted.display());
        }
        Command::Compare {
            old_snapshot,
            new_snapshot,
            output,
            ..
        } => {
            let old = spacehound::snapshots::load(&old_snapshot)?;
            let new = spacehound::snapshots::load(&new_snapshot)?;
            let comparison = spacehound::growth_compare::compare(&old, &new)?;
            print_growth_comparison(&comparison);
            if let Some(output) = output {
                fs::write(
                    &output,
                    spacehound::growth_compare::changes_csv(&comparison),
                )?;
                println!("\n变化清单已导出：{}", output.display());
            }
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
                write_cleaning_manifest(
                    &report.root,
                    &output,
                    &spacehound::large_file_review::cleaning_manifest(&files),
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
        Command::FileAge {
            path,
            min_size,
            directory,
            modified_after,
            modified_before,
            sort,
            output,
            ..
        } => {
            let filters = parse_file_age_filters(
                min_size,
                directory,
                modified_after.as_deref(),
                modified_before.as_deref(),
                &sort,
            )?;
            let report = spacehound::scan(&path)?;
            let now = SystemTime::now();
            let files = spacehound::file_age::filter_files(&report, &filters, now);
            let groups = spacehound::file_age::distribution(&files, now);

            println!("按最后修改时间分组：{}", report.root.display());
            println!("{:<16} {:>10} {:>14}", "时间范围", "文件数", "占用");
            for group in groups {
                println!(
                    "{:<16} {:>10} {:>14}",
                    group.bucket.label(),
                    group.files,
                    format_bytes(group.bytes)
                );
            }

            let sort_label = match filters.sort {
                spacehound::file_age::FileAgeSort::Size => "大小从大到小",
                spacehound::file_age::FileAgeSort::Modified => "修改时间从新到旧",
            };
            println!(
                "\n筛选后的文件清单：{} 个（按{}排序）",
                files.len(),
                sort_label
            );
            if files.is_empty() {
                println!("没有符合筛选条件的文件。");
            } else {
                println!("{:>12}  {:<25}  文件路径", "大小", "最后修改时间");
                for file in &files {
                    println!(
                        "{:>12}  {:<25}  {}",
                        format_bytes(file.size),
                        spacehound::file_age::format_modified(file.modified),
                        file.path.display()
                    );
                }
            }

            if let Some(output) = output {
                let output_path = output_path_outside_root(&report.root, &output, "文件年龄清单")?;
                fs::write(&output_path, spacehound::file_age::csv_manifest(&files))?;
                println!(
                    "\n文件年龄清单已导出：{}（不会删除文件）",
                    output_path.display()
                );
            }
        }
        Command::Types { path, export, .. } => {
            let report = spacehound::scan(&path)?;
            if let Some(export) = &export {
                output_path_outside_root(&report.root, export, "类型占用表")?;
            }
            let usage = spacehound::filetype_usage::summarize(&report);
            print_type_usage(&report, &usage);
            if let Some(export) = export {
                fs::write(&export, spacehound::filetype_usage::to_csv(&report))?;
                println!("\n类型占用表已导出：{}", export.display());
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
    let metadata = match fs::symlink_metadata(output) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{description}输出路径不能是符号链接，请指定普通文件路径。"),
            ));
        }
        Ok(_) => Some(fs::canonicalize(output)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let resolved = if let Some(resolved) = metadata {
        resolved
    } else {
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = fs::canonicalize(parent)?;
        let name = output.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{description}输出路径必须是文件路径"),
            )
        })?;
        parent.join(name)
    };
    if resolved.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{description}文件必须保存在扫描目录之外，否则会被计入后续扫描。请指定扫描目录之外的输出路径。"
            ),
        ));
    }
    Ok(resolved)
}

fn parse_file_age_filters(
    min_size: u64,
    directory: Option<PathBuf>,
    modified_after: Option<&str>,
    modified_before: Option<&str>,
    sort: &str,
) -> io::Result<spacehound::file_age::FileAgeFilters> {
    let parse_boundary = |value: &str, option: &str| {
        spacehound::file_age::parse_date(value).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{option} 日期无效：{value}。请使用有效的 YYYY-MM-DD 日期。"),
            )
        })
    };
    let modified_after = modified_after
        .map(|value| parse_boundary(value, "--modified-after"))
        .transpose()?;
    let modified_before_day = modified_before
        .map(|value| parse_boundary(value, "--modified-before"))
        .transpose()?;

    if matches!((modified_after, modified_before_day), (Some(after), Some(before)) if before < after)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--modified-before 不能早于 --modified-after。",
        ));
    }

    let modified_before = modified_before_day;
    let sort = match sort {
        "size" => spacehound::file_age::FileAgeSort::Size,
        "modified" => spacehound::file_age::FileAgeSort::Modified,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "--sort 仅支持 size 或 modified。",
            ));
        }
    };

    Ok(spacehound::file_age::FileAgeFilters {
        min_size,
        directory,
        modified_after,
        modified_before,
        bucket: None,
        sort,
    })
}

fn write_cleaning_manifest(root: &Path, output: &Path, manifest: &str) -> io::Result<PathBuf> {
    let output = output_path_outside_root(root, output, "清理清单")?;
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temporary = parent.join(format!(
        ".spacehound-cleaning-manifest-{}-{timestamp}.tmp",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    if let Err(error) = file.write_all(manifest.as_bytes()) {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    drop(file);

    #[cfg(windows)]
    let rename_result = replace_manifest_output(&temporary, &output);
    #[cfg(not(windows))]
    let rename_result = fs::rename(&temporary, &output);

    if let Err(error) = rename_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(output)
}

#[cfg(windows)]
fn replace_manifest_output(temporary: &Path, output: &Path) -> io::Result<()> {
    match fs::symlink_metadata(output) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::rename(temporary, output),
        Err(error) => Err(error),
        Ok(metadata) if !metadata.is_file() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "清单输出路径必须是普通文件",
        )),
        Ok(_) => {
            let backup = temporary.with_extension("previous");
            fs::rename(output, &backup)?;
            if let Err(replace_error) = fs::rename(temporary, output) {
                return match fs::rename(&backup, output) {
                    Ok(()) => Err(replace_error),
                    Err(restore_error) => Err(io::Error::new(
                        replace_error.kind(),
                        format!(
                            "替换清单失败，同时恢复旧清单失败。旧清单保存在 {}。错误分别为 {replace_error}，{restore_error}",
                            backup.display()
                        ),
                    )),
                };
            }
            let _ = fs::remove_file(&backup);
            Ok(())
        }
    }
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

    println!("\n文件变化：");
    if report.file_changes.is_empty() {
        println!("  （没有文件新增、删除或大小变化）");
    } else {
        for change in &report.file_changes {
            let (kind, old_size, new_size) = match (change.previous_size, change.current_size) {
                (None, Some(size)) => ("新增", "—".to_owned(), format_bytes(size)),
                (Some(size), None) => ("删除", format_bytes(size), "—".to_owned()),
                (Some(old), Some(new)) => ("大小变化", format_bytes(old), format_bytes(new)),
                (None, None) => continue,
            };
            println!(
                "  {:<8}  {} → {}  {}",
                kind,
                old_size,
                new_size,
                change.path.display()
            );
        }
    }

    if !report.incomplete_directories.is_empty() {
        println!("\n未完整扫描的目录（这些位置不推断文件已删除）：");
        for path in &report.incomplete_directories {
            println!("  {}", path.display());
        }
    }
}

fn format_timestamp(timestamp: u64) -> String {
    if timestamp == 0 {
        "时间未知（旧版快照）".to_owned()
    } else {
        format!("Unix 时间 {timestamp}")
    }
}

fn print_empty_folders(folders: &[PathBuf]) {
    println!("\n空目录：");
    if folders.is_empty() {
        println!("  （没有找到空目录）");
    } else {
        println!("  找到 {} 个：", folders.len());
        for folder in folders {
            println!("  {}", folder.display());
        }
    }
}

fn confirm_empty_folder_removal(folder: &Path) -> io::Result<bool> {
    print!("确认删除空目录 {}？[y/N] ", folder.display());
    io::stdout().flush()?;

    let mut response = String::new();
    io::stdin().read_line(&mut response)?;
    Ok(response.trim().eq_ignore_ascii_case("y") || response.trim().eq_ignore_ascii_case("yes"))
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

fn print_type_usage(
    report: &spacehound::ScanReport,
    categories: &[spacehound::filetype_usage::CategoryUsage],
) {
    println!("文件类型空间汇总：{}", report.root.display());
    println!(
        "统计口径：扫描到的普通文件逻辑大小；总占用 {}（{} 字节）",
        format_bytes(report.total_bytes),
        report.total_bytes
    );
    if categories.is_empty() {
        println!("没有扫描到文件。");
        return;
    }

    println!("\n类型汇总（占比均以扫描总占用为基数）：");
    for category in categories {
        println!(
            "\n{}：{} 个文件，{}（{} 字节），占 {:.2}%",
            category.category.label(),
            category.files,
            format_bytes(category.bytes),
            category.bytes,
            category.percent
        );
        println!("  扩展名：");
        if category.extensions.is_empty() {
            println!("    （没有文件）");
        } else {
            for extension in &category.extensions {
                println!(
                    "    {:<14} {:>6} 个文件  {:>10}（{} 字节）  占总量 {:.2}%",
                    extension.extension,
                    extension.files,
                    format_bytes(extension.bytes),
                    extension.bytes,
                    extension.percent
                );
            }
        }

        println!("  扫描根目录直属桶与直属目录分布：");
        if category.directories.is_empty() {
            println!("    （没有文件）");
        } else {
            for directory in &category.directories {
                let category_percent = if category.bytes == 0 {
                    0.0
                } else {
                    directory.bytes as f64 * 100.0 / category.bytes as f64
                };
                println!(
                    "    {:<22} {:>6} 个文件  {:>10}（{} 字节）  占该类型 {:.2}% · 占总量 {:.2}%",
                    directory.name,
                    directory.files,
                    format_bytes(directory.bytes),
                    directory.bytes,
                    category_percent,
                    directory.percent
                );
                println!("      路径：{}", directory.path.display());
            }
        }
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
