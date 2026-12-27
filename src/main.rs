use clap::{Parser, Subcommand, ValueEnum};
use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::fmt::Write as FmtWrite;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, clap::Args)]
struct HelpFlags {
    #[arg(short = 'h', long, action = clap::ArgAction::Help, help = "显示帮助信息")]
    _help: Option<bool>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CompareFormat {
    Table,
    Json,
    Csv,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum ScanFormat {
    #[default]
    Table,
    Csv,
    Markdown,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ScanGroupBy {
    Directory,
    Extension,
    Size,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ScanFilesSortBy {
    Size,
    Modified,
    Path,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ScanFileType {
    Image,
    Video,
    Audio,
    Archive,
    Other,
}

impl From<ScanFileType> for spacehound::filetype_map::FileCategory {
    fn from(file_type: ScanFileType) -> Self {
        match file_type {
            ScanFileType::Image => Self::Image,
            ScanFileType::Video => Self::Video,
            ScanFileType::Audio => Self::Audio,
            ScanFileType::Archive => Self::Archive,
            ScanFileType::Other => Self::Other,
        }
    }
}

impl From<ScanGroupBy> for spacehound::scan_report::GroupBy {
    fn from(group_by: ScanGroupBy) -> Self {
        match group_by {
            ScanGroupBy::Directory => Self::Directory,
            ScanGroupBy::Extension => Self::Extension,
            ScanGroupBy::Size => Self::Size,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum LargeFilesSortBy {
    Size,
    Allocated,
    Directory,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum TypesFormat {
    Table,
    Csv,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum TypesSortBy {
    Size,
    Extension,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum DirectoryUsageFormat {
    Csv,
    Markdown,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum DirectoryUsageSortBy {
    Size,
    Path,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum DirectoryCompareStatus {
    #[default]
    All,
    Added,
    Removed,
    Changed,
    MetadataOnly,
    Unreadable,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum DirectoryCompareFormat {
    #[default]
    Table,
    Json,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum ScanDiffFormat {
    #[default]
    Table,
    Json,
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
    /// 扫描目录并显示空间统计、硬链接共享占用、文件类型、大文件和重复组
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}",
        after_help = "示例：\n  spacehound scan /数据目录 --save-report /tmp/空间报告.json\n  spacehound report /tmp/空间报告.json"
    )]
    Scan {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(
            value_name = "路径",
            required_unless_present = "path_option",
            conflicts_with = "path_option"
        )]
        path: Option<PathBuf>,
        /// 要扫描的目录（也可使用位置参数）
        #[arg(long = "path", value_name = "路径")]
        path_option: Option<PathBuf>,
        /// 排除指定目录，可重复使用；相对路径以扫描根目录为基准
        #[arg(long = "exclude-dir", value_name = "路径")]
        exclude_dir: Vec<PathBuf>,
        /// 按文件类别筛选：image、video、audio、archive 或 other
        #[arg(long, value_enum, value_name = "类别")]
        file_type: Option<ScanFileType>,
        /// 按扩展名筛选，不区分大小写，例如 .png
        #[arg(long, value_name = "扩展名")]
        extension: Option<String>,
        /// 只选择此目录及其子目录中的文件；相对路径以扫描根目录为基准
        #[arg(long, value_name = "路径")]
        directory: Option<PathBuf>,
        /// 按文件名或路径片段筛选，不区分大小写
        #[arg(long, value_name = "片段")]
        path_contains: Option<String>,
        /// 按逻辑文件大小筛选，单位为字节
        #[arg(long, value_name = "字节")]
        min_size: Option<u64>,
        /// 将匹配文件导出为 CSV；输出路径必须在扫描目录之外
        #[arg(long, value_name = "文件.csv")]
        export_filtered_csv: Option<PathBuf>,
        /// 仅预览规范化后的扫描根目录与排除目录，不执行扫描
        #[arg(long)]
        preview_scope: bool,
        /// 普通扫描保存快照（.json 为 JSON，其它扩展名为二进制）；完整报告仅接受 .json 或 .csv
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
        /// 按最后修改时间筛选文件，支持 YYYY-MM-DD 或相对天数 Nd
        #[arg(long, value_name = "YYYY-MM-DD|Nd")]
        modified_after: Option<String>,
        /// 按最后修改时间筛选文件，支持 YYYY-MM-DD 或相对天数 Nd
        #[arg(long, value_name = "YYYY-MM-DD|Nd")]
        modified_before: Option<String>,
        /// 普通扫描的输出格式；完整空间报告会根据 --output 扩展名选择 JSON 或 CSV
        #[arg(long, value_enum, value_name = "格式")]
        format: Option<ScanFormat>,
        /// 将候选文件清单写入文件；Markdown 扩展名使用 Markdown，其它扩展名使用 CSV
        #[arg(long = "export", alias = "candidate-export", value_name = "文件")]
        candidate_export: Option<PathBuf>,
        /// 按扩展名列出本次扫描的全部文件及大小
        #[arg(long)]
        files: bool,
        /// 对 --files 清单排序：size/modified 降序，path 升序
        #[arg(long = "sort-by", value_enum, requires = "files", value_name = "方式")]
        sort_by: Option<ScanFilesSortBy>,
        /// 限制 --files 清单显示的文件数；默认显示全部
        #[arg(long, requires = "files", value_name = "数量")]
        limit: Option<usize>,
        /// 生成完整空间报告并按目录、扩展名或大小排序；报告包含重复文件分析
        #[arg(long, value_enum, value_name = "方式")]
        group_by: Option<ScanGroupBy>,
        /// 生成完整空间报告并包含重复组和可释放空间估算
        #[arg(long)]
        duplicates: bool,
        /// 将本次扫描的完整空间报告保存为 JSON（仅 .json；无需再次扫描）
        #[arg(long, value_name = "文件.json")]
        save_report: Option<PathBuf>,
    },
    /// 读取已保存的完整 JSON 扫描报告并显示格式化内容
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}",
        after_help = "示例：\n  spacehound scan /数据目录 --save-report /tmp/空间报告.json\n  spacehound report /tmp/空间报告.json"
    )]
    Report {
        #[command(flatten)]
        _help: HelpFlags,
        /// 已保存的 JSON 报告文件（仅 .json）
        #[arg(value_name = "报告.json")]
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
    /// 按目录层级汇总空间占用，可导出 CSV 或 Markdown
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    DirectoryUsage {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 无 --limit 时最多汇总到相对扫描目录的此层级（默认 1）
        #[arg(long, default_value_t = 1, value_name = "层级")]
        depth: usize,
        /// 无 --limit 时同级目录按占用大小从大到小或按路径排序
        #[arg(long = "sort-by", value_enum, default_value_t = DirectoryUsageSortBy::Size, value_name = "方式")]
        sort_by: DirectoryUsageSortBy,
        /// 最多显示或导出此数量目录；指定后对所有层级排行，清理清单中的文件也使用此上限
        #[arg(
            short = 'n',
            long = "limit",
            visible_alias = "top",
            value_name = "数量"
        )]
        limit: Option<usize>,
        /// 报告格式
        #[arg(long, value_enum, default_value_t = DirectoryUsageFormat::Markdown, value_name = "格式")]
        format: DirectoryUsageFormat,
        /// 将报告写入指定文件；省略时输出到终端
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
        /// 导出目录与文件排行清理清单（默认各前 10 项，最多 20 行）；.md/.markdown 为 Markdown，否则为 CSV；仅供人工核对，不会删除或移动
        #[arg(long, value_name = "文件")]
        cleaning_manifest: Option<PathBuf>,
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
    /// 检查指定文件的硬链接路径、共享占用和系统链接数；不预测可释放空间
    #[command(
        disable_help_flag = true,
        override_usage = "spacehound links <文件路径> --root <查找目录>",
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Links {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要检查共享占用的文件
        #[arg(value_name = "文件路径")]
        file: PathBuf,
        /// 递归查找硬链接的目录；系统链接数可能包含此目录之外的路径
        #[arg(long, value_name = "查找目录")]
        root: PathBuf,
    },
    /// 查找指定文件系统中仍被进程持有的已删除普通文件（仅 Linux）
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    OpenDeleted {
        #[command(flatten)]
        _help: HelpFlags,
        /// 用于确定要检查的文件系统；会检查该文件系统中当前可观察到的进程
        #[arg(long, value_name = "路径")]
        path: PathBuf,
    },
    /// 扫描目录并保存磁盘快照，供之后比较增长和缩减
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}",
        after_help = "示例：\n  spacehound snapshot /数据目录 --output /备份/基线.snapshot"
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
    /// 比较两份快照，可按扫描目录从具名快照中选择，或将基线快照与当前目录比较
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}",
        after_help = "示例：\n  spacehound compare /备份/基线.snapshot /备份/新快照.snapshot"
    )]
    Compare {
        #[command(flatten)]
        _help: HelpFlags,
        /// 较早的基线快照或具名快照名称
        #[arg(value_name = "旧快照或名称")]
        old_snapshot: PathBuf,
        /// 较新的快照、具名快照名称或要扫描的当前目录
        #[arg(value_name = "新快照、名称或目录")]
        new_snapshot: PathBuf,
        /// 具名快照对应的扫描目录；指定后两个位置参数按快照名称解析
        #[arg(long, value_name = "路径")]
        root: Option<PathBuf>,
        /// 比较结果格式
        #[arg(long, value_enum, value_name = "格式")]
        format: Option<CompareFormat>,
        /// 将比较结果写入文件；未指定格式时同时导出文件变化 CSV
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 比较两份 JSON 目标扫描记录
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}",
        after_help = "示例：\n  spacehound scan-diff examples/scan_diff/before.json examples/scan_diff/after.json\n  spacehound scan-diff examples/scan_diff/before.json examples/scan_diff/after.json --format json --output /tmp/spacehound-scan-diff.json"
    )]
    ScanDiff {
        #[command(flatten)]
        _help: HelpFlags,
        /// 较早的 JSON 扫描记录
        #[arg(value_name = "旧记录.json")]
        old_scan: PathBuf,
        /// 较新的 JSON 扫描记录
        #[arg(value_name = "新记录.json")]
        new_scan: PathBuf,
        /// 比较结果格式
        #[arg(long, value_enum, default_value_t = ScanDiffFormat::Table, value_name = "格式")]
        format: ScanDiffFormat,
        /// 将比较结果写入文件
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 读取目标扫描记录并按轨道高度和倾角筛选目标
    #[command(
        aliases = ["target-list", "orbit-filter", "list-targets"],
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Targets {
        #[command(flatten)]
        _help: HelpFlags,
        /// 目标扫描 JSON 文件
        #[arg(long, value_name = "文件.json")]
        input: PathBuf,
        /// 最低轨道高度（千米，包含边界）
        #[arg(
            long = "min-altitude-km",
            alias = "min-altitude",
            value_parser = parse_orbit_filter_number,
            value_name = "千米"
        )]
        min_altitude_km: Option<f64>,
        /// 最高轨道高度（千米，包含边界）
        #[arg(
            long = "max-altitude-km",
            alias = "max-altitude",
            value_parser = parse_orbit_filter_number,
            value_name = "千米"
        )]
        max_altitude_km: Option<f64>,
        /// 最低轨道倾角（度，包含边界）
        #[arg(
            long = "min-inclination-deg",
            alias = "min-inclination",
            value_parser = parse_orbit_filter_number,
            value_name = "度"
        )]
        min_inclination_deg: Option<f64>,
        /// 最高轨道倾角（度，包含边界）
        #[arg(
            long = "max-inclination-deg",
            alias = "max-inclination",
            value_parser = parse_orbit_filter_number,
            value_name = "度"
        )]
        max_inclination_deg: Option<f64>,
    },
    /// 查询卫星过境窗口，生成观测方向指引或导出日历
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}",
        after_help = "示例：\n  spacehound pass-windows /数据/目标扫描.json --latitude 31.2 --longitude 121.5 --start 2026-12-23T00:00:00Z --end 2026-12-24T00:00:00Z\n  spacehound pass-windows /数据/目标扫描.json --latitude 31.2 --longitude 121.5 --start 2026-12-23T00:00:00Z --end 2026-12-24T00:00:00Z --pointing\n  spacehound pass-windows /数据/目标扫描.json --latitude 31.2 --longitude 121.5 --start 2026-12-23T00:00:00Z --end 2026-12-24T00:00:00Z --ics /tmp/过境日历.ics\n\n日历事件时间使用 UTC；轨迹可用时会附起点、最高点和终点的方位与仰角。观测指引需要窗口中的预计算地固轨迹；几何过境不保证肉眼可见，实际观测仍受光照、天气与遮挡影响。"
    )]
    PassWindows {
        #[command(flatten)]
        _help: HelpFlags,
        /// 目标扫描 JSON 文件
        #[arg(
            value_name = "文件.json",
            required_unless_present = "input_option",
            conflicts_with = "input_option"
        )]
        input: Option<PathBuf>,
        /// 目标扫描 JSON 文件（也可使用位置参数）
        #[arg(long = "input", value_name = "文件.json")]
        input_option: Option<PathBuf>,
        /// 观察位置纬度（度）
        #[arg(long, value_parser = parse_finite_number, value_name = "度")]
        latitude: f64,
        /// 观察位置经度（度）
        #[arg(long, value_parser = parse_finite_number, value_name = "度")]
        longitude: f64,
        /// 查询开始时间（ISO-8601，必须含 Z 或 ±HH:MM 时区）
        #[arg(long, alias = "from", value_name = "时间")]
        start: String,
        /// 查询结束时间（ISO-8601，必须含 Z 或 ±HH:MM 时区）
        #[arg(long, alias = "to", value_name = "时间")]
        end: String,
        /// 只查询指定目标 ID
        #[arg(long, value_name = "目标ID")]
        target_id: Option<String>,
        /// 覆盖窗口半径（千米）
        #[arg(long, value_parser = parse_finite_number, value_name = "千米")]
        radius_km: Option<f64>,
        /// 显示起点、最高点、终点及逐分钟观测方向；需要预计算轨迹，与 --ics 互斥
        #[arg(long, conflicts_with = "ics")]
        pointing: bool,
        /// 将匹配窗口导出为 UTC iCalendar，轨迹可用时附三点方位；省略路径时写入标准输出
        #[arg(
            long,
            value_name = "文件.ics",
            num_args = 0..=1,
            default_missing_value = "-"
        )]
        ics: Option<PathBuf>,
    },
    /// 直接比较两个目录中的文件内容和元数据
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    CompareDirs {
        #[command(flatten)]
        _help: HelpFlags,
        /// 基准目录
        #[arg(value_name = "基准目录")]
        old_root: PathBuf,
        /// 待比较目录
        #[arg(value_name = "待比较目录")]
        new_root: PathBuf,
        /// 结果筛选状态
        #[arg(long, value_enum, default_value_t = DirectoryCompareStatus::All, value_name = "状态")]
        status: DirectoryCompareStatus,
        /// 输出格式
        #[arg(long, value_enum, default_value_t = DirectoryCompareFormat::Table, value_name = "格式")]
        format: DirectoryCompareFormat,
        /// 将比较结果写入文件；输出文件必须位于两个目录之外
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
    /// 按大小、目录和文件类型筛选大文件，可导出 CSV 或 Markdown 清单（仅报告，不删除）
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
        /// 只显示逻辑大小不小于此值的文件（字节）
        #[arg(long, default_value_t = 0, value_name = "字节")]
        min_size: u64,
        /// 只显示此目录及其子目录中的文件；可用相对扫描目录的路径
        #[arg(long, value_name = "目录")]
        directory: Option<PathBuf>,
        /// 只显示此扩展名的文件，例如 txt 或 .pdf；无扩展名可用 [无扩展名]
        #[arg(long = "type", value_name = "扩展名")]
        file_type: Option<String>,
        /// 排序依据：size 按逻辑大小（默认），allocated 按实际分配空间，directory 按父目录和完整路径升序
        #[arg(
            long = "sort-by",
            value_enum,
            default_value = "size",
            value_name = "方式"
        )]
        sort_by: LargeFilesSortBy,
        /// 最多显示或导出此数量的文件（默认 10）
        #[arg(long, default_value_t = 10, value_name = "数量")]
        limit: usize,
        /// 将结果写入清单；.md/.markdown 为 Markdown，其它扩展名为 CSV（仅报告，不删除）
        #[arg(short, long, value_name = "文件")]
        output: Option<PathBuf>,
    },
    /// 按最小逻辑大小和未修改天数筛选大文件（仅报告，不删除）
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    StaleLargeFiles {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(value_name = "路径")]
        path: PathBuf,
        /// 只显示逻辑大小不小于此值的文件（字节）
        #[arg(long, value_name = "字节")]
        min_size: u64,
        /// 只显示最后修改时间早于此天数的文件
        #[arg(long, value_name = "天")]
        min_age_days: u64,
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
    /// 按扩展名汇总文件数量、占用空间与占比
    #[command(
        disable_help_flag = true,
        help_template = "{before-help}{about-with-newline}用法：{usage}\n\n参数：\n{positionals}\n\n选项：\n{options}{after-help}"
    )]
    Types {
        #[command(flatten)]
        _help: HelpFlags,
        /// 要扫描的目录
        #[arg(
            value_name = "路径",
            required_unless_present = "path_option",
            conflicts_with = "path_option"
        )]
        path: Option<PathBuf>,
        /// 要扫描的目录（也可使用位置参数）
        #[arg(long = "path", value_name = "路径")]
        path_option: Option<PathBuf>,
        /// 输出格式
        #[arg(long, value_enum, default_value_t = TypesFormat::Table)]
        format: TypesFormat,
        /// 排序方式
        #[arg(long, value_enum, default_value_t = TypesSortBy::Size)]
        sort: TypesSortBy,
        /// 按扩展名列出全部文件及大小
        #[arg(long)]
        files: bool,
        /// 仅列出此扩展名的文件；支持 JPG、.jpg、.tar.gz 和 [无扩展名]
        #[arg(long, value_name = "扩展名")]
        extension: Option<String>,
        /// 导出类型占用 CSV；配合 --files 或 --extension 时包含文件清单
        #[arg(long, value_name = "文件")]
        export: Option<PathBuf>,
        /// 将扩展名汇总及对应文件清单导出为 CSV，可配合 --extension
        #[arg(long, value_name = "文件")]
        files_export: Option<PathBuf>,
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

fn parse_orbit_filter_number(value: &str) -> Result<f64, String> {
    let number = value
        .parse::<f64>()
        .map_err(|_| format!("{value:?} 不是有效数字"))?;
    if !number.is_finite() {
        return Err("轨道筛选参数必须是有限数字".to_owned());
    }
    Ok(number)
}

fn parse_finite_number(value: &str) -> Result<f64, String> {
    let number = value
        .parse::<f64>()
        .map_err(|_| format!("{value:?} 不是有效数字"))?;
    if !number.is_finite() {
        return Err("必须是有限数字".to_owned());
    }
    Ok(number)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    match args.command {
        Command::Scan {
            path,
            path_option,
            exclude_dir,
            file_type,
            extension,
            directory,
            path_contains,
            min_size,
            export_filtered_csv,
            preview_scope,
            output,
            modified_after,
            modified_before,
            format,
            candidate_export,
            files,
            sort_by,
            limit,
            group_by,
            duplicates,
            save_report,
            ..
        } => {
            let path = path.or(path_option).expect("clap requires a scan path");
            let has_file_filters = file_type.is_some()
                || extension.is_some()
                || directory.is_some()
                || path_contains.is_some()
                || min_size.is_some();
            let filtered_scan_requested = has_file_filters || export_filtered_csv.is_some();
            let scan_action_requested = output.is_some()
                || modified_after.is_some()
                || modified_before.is_some()
                || format.is_some()
                || candidate_export.is_some()
                || files
                || sort_by.is_some()
                || limit.is_some()
                || group_by.is_some()
                || duplicates
                || save_report.is_some()
                || filtered_scan_requested;
            if preview_scope && scan_action_requested {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--preview-scope 只能与扫描路径和 --exclude-dir 一起使用，不能与输出、报告、过滤或其它扫描选项同时使用。",
                )
                .into());
            }
            if preview_scope {
                let scope = spacehound::resolve_scan_scope(&path, &exclude_dir)?;
                println!("扫描范围根目录：{}", scope.root.display());
                println!("实际规范化排除目录：");
                if scope.excluded_directories.is_empty() {
                    println!("  （无）");
                } else {
                    for directory in scope.excluded_directories {
                        println!("  {}", directory.display());
                    }
                }
                return Ok(());
            }
            let report_mode = group_by.is_some() || duplicates || save_report.is_some();
            if report_mode
                && (candidate_export.is_some()
                    || format.is_some()
                    || modified_after.is_some()
                    || modified_before.is_some()
                    || files
                    || filtered_scan_requested)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "完整空间报告不能与 --format、--export、--files、修改时间筛选或文件筛选选项同时使用。",
                )
                .into());
            }
            if (sort_by.is_some() || limit.is_some())
                && format.is_some_and(|format| !matches!(format, ScanFormat::Table))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--sort-by 和 --limit 仅适用于表格格式的 --files 清单。",
                )
                .into());
            }
            if save_report.is_some() && output.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "完整 JSON 报告的 --save-report 不能与 --output 同时使用。",
                )
                .into());
            }
            if let Some(save_report) = save_report.as_deref() {
                validate_json_report_path(save_report, "完整扫描报告")?;
            }
            let report = spacehound::scan_with_exclusions(&path, &exclude_dir)?;
            if let Some(save_report) = save_report {
                let save_report = output_path_outside_root(&report.root, &save_report, "扫描报告")?;
                let group_by = group_by
                    .map(Into::into)
                    .unwrap_or(spacehound::scan_report::GroupBy::Size);
                spacehound::scan_report::save_json_report(&report, &save_report, group_by)?;
                eprintln!("完整 JSON 扫描报告已保存：{}", save_report.display());
                return Ok(());
            }
            if report_mode {
                let group_by = group_by
                    .map(Into::into)
                    .unwrap_or(spacehound::scan_report::GroupBy::Size);
                let output_extension = output
                    .as_deref()
                    .and_then(Path::extension)
                    .and_then(|value| value.to_str())
                    .map(str::to_ascii_lowercase);
                let rendered = match output_extension.as_deref() {
                    Some("json") => spacehound::scan_report::to_json(&report, group_by),
                    Some("csv") => spacehound::scan_report::to_csv(&report, group_by),
                    Some(_) => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "完整空间报告的 --output 扩展名必须是 .json 或 .csv。",
                        )
                        .into());
                    }
                    None if output.is_some() => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "完整空间报告的 --output 路径必须带 .json 或 .csv 扩展名。",
                        )
                        .into());
                    }
                    None => spacehound::scan_report::to_json(&report, group_by),
                };
                if let Some(output) = output {
                    let output = output_path_outside_root(&report.root, &output, "扫描报告")?;
                    fs::write(&output, rendered)?;
                    eprintln!("扫描报告已导出：{}", output.display());
                } else {
                    print!("{rendered}");
                }
                return Ok(());
            }
            if filtered_scan_requested {
                if output.is_some()
                    || modified_after.is_some()
                    || modified_before.is_some()
                    || format.is_some()
                    || candidate_export.is_some()
                    || files
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "文件筛选不能与 --output、--format、--export、--files 或修改时间筛选选项同时使用。",
                    )
                    .into());
                }
                let filters = spacehound::scan_report::FileFilters {
                    file_type: file_type.map(Into::into),
                    extension,
                    directory,
                    path_contains,
                    min_size: min_size.unwrap_or_default(),
                };
                let matching_files = spacehound::scan_report::filter_files(&report, &filters);
                if let Some(export) = export_filtered_csv {
                    let export = output_path_outside_root(&report.root, &export, "筛选文件清单")?;
                    fs::write(
                        &export,
                        spacehound::scan_report::filtered_files_csv(&matching_files),
                    )?;
                    println!("筛选文件 CSV 已导出：{}", export.display());
                }
                if matching_files.is_empty() {
                    println!("没有匹配的文件。");
                } else {
                    print_filtered_files(&matching_files);
                }
                return Ok(());
            }
            let format = format.unwrap_or(ScanFormat::Table);
            let has_modified_filter = modified_after.is_some() || modified_before.is_some();
            let candidate_filter = spacehound::archive_candidates::parse_filter(
                modified_after.as_deref(),
                modified_before.as_deref(),
                SystemTime::now(),
            )
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
            let candidate_files =
                spacehound::archive_candidates::filter_files(&report, &candidate_filter);

            if !matches!(format, ScanFormat::Table) {
                if candidate_export.is_some() && output.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "CSV 或 Markdown 格式下，--output 与 --export 不能同时使用。",
                    )
                    .into());
                }
                let manifest = match format {
                    ScanFormat::Csv => {
                        spacehound::archive_candidates::csv_manifest(&candidate_files)
                    }
                    ScanFormat::Markdown => {
                        spacehound::archive_candidates::markdown_manifest(&candidate_files)
                    }
                    ScanFormat::Table => unreachable!(),
                };
                if let Some(export) = candidate_export.or(output) {
                    let export = output_path_outside_root(&report.root, &export, "候选文件清单")?;
                    fs::write(&export, &manifest)?;
                    eprintln!("候选文件清单已导出：{}", export.display());
                }
                print!("{manifest}");
            } else {
                print_scan_report(&report, files);
                if files {
                    if sort_by.is_some() || limit.is_some() {
                        let listing = scan_file_listing(&report.files, sort_by, limit);
                        print_scan_file_listing(&listing, sort_by, limit, report.files.len());
                    } else {
                        let extensions =
                            spacehound::filetype_usage::summarize_extension_files(&report.files);
                        print_extension_files(&extensions);
                    }
                }
                if has_modified_filter {
                    print_archive_candidates(&candidate_files);
                }
                if let Some(export) = candidate_export {
                    let format = candidate_manifest_format(&export);
                    let manifest = match format {
                        ScanFormat::Csv => {
                            spacehound::archive_candidates::csv_manifest(&candidate_files)
                        }
                        ScanFormat::Markdown => {
                            spacehound::archive_candidates::markdown_manifest(&candidate_files)
                        }
                        ScanFormat::Table => unreachable!(),
                    };
                    let export = output_path_outside_root(&report.root, &export, "候选文件清单")?;
                    fs::write(&export, manifest)?;
                    eprintln!("候选文件清单已导出：{}", export.display());
                }
                if let Some(output) = output {
                    let output = output_path_outside_root(&report.root, &output, "快照")?;
                    if output.extension().and_then(|extension| extension.to_str()) == Some("json") {
                        let snapshot = spacehound::snapshots::Snapshot::from_report(&report);
                        let contents = snapshot_json(&snapshot)?;
                        let mut file = OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&output)
                            .map_err(|error| {
                                if error.kind() == io::ErrorKind::AlreadyExists {
                                    io::Error::new(
                                        io::ErrorKind::AlreadyExists,
                                        format!("快照文件已存在：{}", output.display()),
                                    )
                                } else {
                                    error
                                }
                            })?;
                        file.write_all(contents.as_bytes())?;
                    } else {
                        spacehound::snapshots::save(&report, &output)?;
                    }
                    println!("\n快照已保存：{}", output.display());
                }
                let empty_folders =
                    spacehound::empty_folder_finder::find_empty_folders(&report.root)?;
                print_empty_folders(&empty_folders);
            }
        }
        Command::Report { path, .. } => {
            validate_json_report_path(&path, "扫描报告")?;
            let text = fs::read_to_string(&path)?;
            let rendered = spacehound::scan_report::format_saved_json_report(&text)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            print!("{rendered}");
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
        Command::DirectoryUsage {
            path,
            depth,
            sort_by,
            limit,
            format,
            output,
            cleaning_manifest,
            ..
        } => {
            let report = spacehound::scan(&path)?;
            if let (Some(output), Some(cleaning_manifest)) = (&output, &cleaning_manifest) {
                let report_path = output_path_outside_root(&report.root, output, "目录占用报告")?;
                let manifest_path =
                    output_path_outside_root(&report.root, cleaning_manifest, "清理清单")?;
                if report_path == manifest_path {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "目录占用报告与清理清单不能使用同一个输出文件。",
                    )
                    .into());
                }
            }
            let sort = match sort_by {
                DirectoryUsageSortBy::Size => spacehound::directory_usage::SortBy::Size,
                DirectoryUsageSortBy::Path => spacehound::directory_usage::SortBy::Path,
            };
            let rows = match limit {
                Some(limit) => spacehound::directory_usage::rank(&report, limit),
                None => spacehound::directory_usage::summarize(&report, depth, sort),
            };
            if report.files.is_empty() {
                if report.directories.len() == 1 {
                    eprintln!("扫描目录为空：该目录下没有扫描到文件或子目录。");
                } else {
                    eprintln!("扫描目录中没有扫描到文件。");
                }
            }
            if rows.is_empty() {
                if limit == Some(0) {
                    eprintln!("排行上限为 0：没有输出目录占用结果。");
                } else {
                    eprintln!("没有可显示的目录占用结果。");
                }
            }
            let rendered = match format {
                DirectoryUsageFormat::Csv => {
                    spacehound::directory_usage::to_csv(&report.root, &rows)
                }
                DirectoryUsageFormat::Markdown => {
                    spacehound::directory_usage::to_markdown(&report.root, &rows)
                }
            };
            if let Some(output) = output {
                let output = output_path_outside_root(&report.root, &output, "目录占用报告")?;
                fs::write(&output, rendered)?;
                println!("目录占用报告已写入：{}", output.display());
            } else {
                print!("{rendered}");
            }
            if let Some(cleaning_manifest) = cleaning_manifest {
                let rank_limit = limit.unwrap_or(10);
                let directories = spacehound::directory_usage::rank(&report, rank_limit);
                let files = spacehound::directory_usage::rank_files(&report, rank_limit);
                let (format, manifest) = match cleaning_manifest_format(&cleaning_manifest) {
                    DirectoryUsageFormat::Csv => (
                        "CSV",
                        directory_usage_cleaning_manifest_csv(&directories, &files),
                    ),
                    DirectoryUsageFormat::Markdown => (
                        "Markdown",
                        directory_usage_cleaning_manifest_markdown(
                            &report.root,
                            &directories,
                            &files,
                        ),
                    ),
                };
                let output = write_cleaning_manifest(&report.root, &cleaning_manifest, &manifest)?;
                println!(
                    "目录与文件排行清理清单已写入：{}（{} 格式；目录和文件各最多 {} 项；目录占用为累计值，不要与子目录或文件行重复相加；文件大小为逻辑大小；仅供人工核对，不会删除或移动）",
                    output.display(),
                    format,
                    rank_limit,
                );
            }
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
        Command::Links { file, root, .. } => {
            let report = spacehound::hardlink_inspect::inspect(&file, &root).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "硬链接检查失败（文件：{}；查找目录：{}）：{error}",
                        file.display(),
                        root.display()
                    ),
                )
            })?;
            print_hardlink_inspection(&report);
        }
        Command::OpenDeleted { path, .. } => {
            let report = spacehound::open_deleted::scan(&path).map_err(|error| {
                let message = if error.kind() == io::ErrorKind::PermissionDenied {
                    format!(
                        "读取文件系统路径或进程信息时权限不足（路径：{}）。请在符合本机权限策略的前提下提高权限后重试；结果始终只覆盖当前可观察到的进程。",
                        path.display()
                    )
                } else {
                    format!("已删除文件检查失败（文件系统路径：{}）：{error}", path.display())
                };
                io::Error::new(error.kind(), message)
            })?;
            print_open_deleted_report(&report);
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
            root,
            format,
            output,
            ..
        } => {
            let (old, new, scanning_current_directory) = if let Some(root) = root {
                let old_name = old_snapshot.to_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "具名快照名称必须是有效文本")
                })?;
                let new_name = new_snapshot.to_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "具名快照名称必须是有效文本")
                })?;
                (
                    load_named_snapshot(&root, old_name)?,
                    load_named_snapshot(&root, new_name)?,
                    false,
                )
            } else {
                let old = load_snapshot(&old_snapshot)?;
                let scanning_current_directory = new_snapshot.is_dir();
                let new = if scanning_current_directory {
                    let report = spacehound::scan(&new_snapshot)?;
                    spacehound::snapshots::Snapshot::from_report(&report)
                } else {
                    load_snapshot(&new_snapshot)?
                };
                (old, new, scanning_current_directory)
            };
            let comparison = spacehound::growth_compare::compare(&old, &new)?;
            let output = match output {
                Some(path) if scanning_current_directory => Some(output_path_outside_root(
                    &comparison.root,
                    &path,
                    "比较结果",
                )?),
                output => output,
            };
            if let Some(format) = format {
                let rendered = match format {
                    CompareFormat::Table => growth_comparison_table(&comparison),
                    CompareFormat::Json => growth_comparison_json(&comparison),
                    CompareFormat::Csv => spacehound::growth_compare::changes_csv(&comparison),
                };
                if let Some(output) = output {
                    fs::write(&output, rendered)?;
                    println!("比较结果已写入：{}", output.display());
                } else {
                    print!("{rendered}");
                }
            } else {
                print_growth_comparison(&comparison);
                if let Some(output) = output {
                    fs::write(
                        &output,
                        spacehound::growth_compare::changes_csv(&comparison),
                    )?;
                    println!("\n变化清单已导出：{}", output.display());
                }
            }
        }
        Command::ScanDiff {
            old_scan,
            new_scan,
            format,
            output,
            ..
        } => {
            let old_text = fs::read_to_string(&old_scan).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("无法读取旧扫描记录 {}：{error}", old_scan.display()),
                )
            })?;
            let new_text = fs::read_to_string(&new_scan).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("无法读取新扫描记录 {}：{error}", new_scan.display()),
                )
            })?;
            let old = spacehound::target_scan_diff::parse_scan(&old_text).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("无法解析旧扫描记录 {}：{error}", old_scan.display()),
                )
            })?;
            let new = spacehound::target_scan_diff::parse_scan(&new_text).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("无法解析新扫描记录 {}：{error}", new_scan.display()),
                )
            })?;
            let comparison = spacehound::target_scan_diff::compare(&old, &new);
            let rendered = match format {
                ScanDiffFormat::Table => spacehound::target_scan_diff::to_table(&comparison),
                ScanDiffFormat::Json => spacehound::target_scan_diff::to_json(&comparison),
            };
            if let Some(output) = output {
                write_output_atomically(&output, &rendered)?;
                println!("扫描差异结果已写入：{}", output.display());
            } else {
                print!("{rendered}");
            }
        }
        Command::Targets {
            input,
            min_altitude_km,
            max_altitude_km,
            min_inclination_deg,
            max_inclination_deg,
            ..
        } => {
            let filters = spacehound::orbit_filter::OrbitFilter {
                min_altitude_km,
                max_altitude_km,
                min_inclination_deg,
                max_inclination_deg,
            };
            filters
                .validate()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
            let scan = spacehound::orbit_filter::load_scan(&input).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("无法读取目标扫描记录 {}：{error}", input.display()),
                )
            })?;
            let report = spacehound::orbit_filter::filter(&scan, &filters).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("目标轨道筛选失败：{error}"),
                )
            })?;
            print!("{}", spacehound::orbit_filter::render(&report));
        }
        Command::PassWindows {
            input,
            input_option,
            latitude,
            longitude,
            start,
            end,
            target_id,
            radius_km,
            pointing,
            ics,
            ..
        } => {
            let input = input
                .or(input_option)
                .expect("clap requires a pass-window input");
            let catalog = spacehound::pass_windows::load_catalog(&input).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("无法读取过境窗口记录 {}：{error}", input.display()),
                )
            })?;
            let query = spacehound::pass_windows::PassQuery {
                latitude_deg: latitude,
                longitude_deg: longitude,
                start,
                end,
                target_id,
                radius_km,
            };
            let report = spacehound::pass_windows::query(&catalog, &query).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("过境窗口查询失败：{error}"),
                )
            })?;
            if let Some(output) = ics {
                if report.windows.is_empty() {
                    eprintln!("无匹配过境窗口");
                }
                let rendered = spacehound::pass_windows::render_ics(&report).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("过境窗口日历生成失败：{error}"),
                    )
                })?;
                if output == Path::new("-") {
                    print!("{rendered}");
                } else {
                    write_output_atomically(&output, &rendered)?;
                    eprintln!("过境窗口日历已写入：{}", output.display());
                }
            } else if pointing {
                let rendered =
                    spacehound::pass_windows::render_pointing(&report).map_err(|error| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("观测方向指引生成失败：{error}"),
                        )
                    })?;
                print!("{rendered}");
            } else {
                print!("{}", spacehound::pass_windows::render(&report));
            }
        }
        Command::CompareDirs {
            old_root,
            new_root,
            status,
            format,
            output,
            ..
        } => {
            let old_root = fs::canonicalize(old_root)?;
            let new_root = fs::canonicalize(new_root)?;
            let comparison = spacehound::directory_compare::compare(&old_root, &new_root)?;
            let rendered = match format {
                DirectoryCompareFormat::Table => directory_comparison_table(&comparison, status),
                DirectoryCompareFormat::Json => directory_comparison_json(&comparison, status),
            };
            if let Some(output) = output {
                let output =
                    output_path_outside_root(&comparison.old_root, &output, "目录比较结果")?;
                let output =
                    output_path_outside_root(&comparison.new_root, &output, "目录比较结果")?;
                write_output_atomically(&output, &rendered)?;
                println!("目录比较结果已写入：{}", output.display());
            } else {
                print!("{rendered}");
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
            sort_by,
            limit,
            output,
            ..
        } => {
            let report = spacehound::scan(&path)?;
            let filters = spacehound::large_file_review::Filters {
                min_size,
                directory,
                file_type,
            };
            let mut files = spacehound::large_file_review::filter_files(&report, &filters);
            let sort_label = match sort_by {
                LargeFilesSortBy::Size => "大小从大到小",
                LargeFilesSortBy::Allocated => {
                    sort_large_files_by_allocated_size(&mut files);
                    "实际分配空间从大到小"
                }
                LargeFilesSortBy::Directory => {
                    sort_large_files_by_directory(&mut files);
                    "父目录和完整路径升序"
                }
            };
            files.truncate(limit);
            if let Some(output) = output {
                let (format, manifest) =
                    match output.extension().and_then(|extension| extension.to_str()) {
                        Some(extension)
                            if extension.eq_ignore_ascii_case("md")
                                || extension.eq_ignore_ascii_case("markdown") =>
                        {
                            (
                                "Markdown",
                                spacehound::large_file_review::markdown_manifest(&files),
                            )
                        }
                        _ => (
                            "CSV",
                            spacehound::large_file_review::cleaning_manifest(&files),
                        ),
                    };
                write_cleaning_manifest(&report.root, &output, &manifest)?;
                println!(
                    "大文件报告已写入：{}（{} 个文件；格式：{}；按{}排序；--min-size 筛选采用逻辑大小；仅报告，不删除文件，请人工确认后再自行清理）",
                    output.display(),
                    files.len(),
                    format,
                    sort_label,
                );
            } else if files.is_empty() {
                println!("没有符合筛选条件的大文件。");
            } else {
                println!(
                    "{} 个符合条件的文件（按{}；不会删除文件）：",
                    files.len(),
                    sort_label
                );
                match sort_by {
                    LargeFilesSortBy::Size => {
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
                    LargeFilesSortBy::Allocated => {
                        println!(
                            "{:>12}  {:>12}  {:<14}  文件路径",
                            "逻辑大小", "分配大小", "类型"
                        );
                        for file in files {
                            let allocated_size = file
                                .allocated_size
                                .map(format_bytes)
                                .unwrap_or_else(|| "不可用".to_owned());
                            println!(
                                "{:>12}  {:>12}  {:<14}  {}",
                                format_bytes(file.size),
                                allocated_size,
                                spacehound::large_file_review::file_type(&file.path),
                                file.path.display()
                            );
                        }
                    }
                    LargeFilesSortBy::Directory => {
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
            }
        }
        Command::StaleLargeFiles {
            path,
            min_size,
            min_age_days,
            ..
        } => {
            let report = spacehound::scan(&path)?;
            let files = spacehound::stale_large_files::filter_files(
                &report,
                min_size,
                min_age_days,
                SystemTime::now(),
            );
            println!("扫描范围：{}", report.root.display());
            if !report.incomplete_directories.is_empty() {
                println!(
                    "注意：{} 个目录未能完整读取，结果可能不完整：",
                    report.incomplete_directories.len()
                );
                for directory in &report.incomplete_directories {
                    println!("  {}", directory.display());
                }
            }
            println!(
                "筛选条件：逻辑大小不小于 {} 字节；最后修改时间超过 {} 天。",
                min_size, min_age_days
            );
            if files.is_empty() {
                println!("没有符合筛选条件的文件。不会删除任何文件。");
            } else {
                println!(
                    "{} 个符合条件的文件（按系统报告分配空间从大到小排序；该值仅作潜在回收空间参考；不会删除文件）：",
                    files.len()
                );
                println!(
                    "{:>12}  {:>12}  {:<25}  文件路径",
                    "逻辑大小", "分配大小", "最后修改时间"
                );
                for file in files {
                    let allocated_size = file
                        .allocated_size
                        .map(format_bytes)
                        .unwrap_or_else(|| "不可用".to_owned());
                    println!(
                        "{:>12}  {:>12}  {:<25}  {}",
                        format_bytes(file.size),
                        allocated_size,
                        spacehound::file_age::format_modified(file.modified),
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
        Command::Types {
            path,
            path_option,
            format,
            sort,
            files,
            extension,
            export,
            files_export,
            ..
        } => {
            let path = path.or(path_option).expect("路径由命令行参数校验");
            let report = spacehound::scan(&path)?;
            let export = export
                .map(|path| output_path_outside_root(&report.root, &path, "类型占用表"))
                .transpose()?;
            let files_export = files_export
                .map(|path| output_path_outside_root(&report.root, &path, "文件类型清单"))
                .transpose()?;
            let show_files = files || extension.is_some();
            let extension = extension
                .as_deref()
                .map(spacehound::filetype_map::normalize_extension_filter);
            let mut extension_files =
                spacehound::filetype_usage::summarize_extension_files(&report.files);
            match sort {
                TypesSortBy::Size => extension_files.sort_by(|left, right| {
                    right
                        .summary
                        .bytes
                        .cmp(&left.summary.bytes)
                        .then_with(|| left.summary.extension.cmp(&right.summary.extension))
                }),
                TypesSortBy::Extension => extension_files
                    .sort_by(|left, right| left.summary.extension.cmp(&right.summary.extension)),
            }
            if let Some(extension) = &extension {
                extension_files.retain(|group| group.summary.extension == *extension);
            }
            let extensions = extension_files
                .iter()
                .map(|group| group.summary.clone())
                .collect::<Vec<_>>();

            match format {
                TypesFormat::Csv => {
                    let csv = if show_files {
                        spacehound::filetype_usage::extension_files_to_csv(
                            &report.root,
                            &extension_files,
                        )
                    } else {
                        spacehound::filetype_usage::extensions_to_csv(&report.root, &extensions)
                    };
                    if let Some(export) = export {
                        fs::write(&export, &csv)?;
                        eprintln!("文件类型 CSV 已导出：{}", export.display());
                    }
                    print!("{csv}");
                }
                TypesFormat::Table => {
                    print_extension_usage(&report, &extensions, sort);
                    if extension.is_none() {
                        let categories = spacehound::filetype_usage::summarize(&report);
                        print_type_usage(&report, &categories);
                    }
                    if show_files {
                        print_extension_files(&extension_files);
                    }
                    if let Some(export) = export {
                        let csv = if show_files {
                            spacehound::filetype_usage::extension_files_to_csv(
                                &report.root,
                                &extension_files,
                            )
                        } else {
                            spacehound::filetype_usage::to_csv(&report)
                        };
                        fs::write(&export, csv)?;
                        println!("\n类型占用表已导出：{}", export.display());
                    }
                }
            }
            if let Some(files_export) = files_export {
                fs::write(
                    &files_export,
                    spacehound::filetype_usage::extension_files_to_csv(
                        &report.root,
                        &extension_files,
                    ),
                )?;
                eprintln!("文件类型清单 CSV 已导出：{}", files_export.display());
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

fn sort_large_files_by_allocated_size(files: &mut [spacehound::FileEntry]) {
    files.sort_by(|left, right| {
        right
            .allocated_size
            .cmp(&left.allocated_size)
            .then_with(|| left.path.cmp(&right.path))
    });
}

fn sort_large_files_by_directory(files: &mut [spacehound::FileEntry]) {
    files.sort_by(|left, right| {
        left.path
            .parent()
            .cmp(&right.path.parent())
            .then_with(|| left.path.cmp(&right.path))
    });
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

fn validate_json_report_path(path: &Path, description: &str) -> io::Result<()> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    if extension.as_deref() != Some("json") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{description}路径必须带 .json 扩展名，只支持 JSON 格式。"),
        ));
    }
    Ok(())
}

fn snapshot_json(snapshot: &spacehound::snapshots::Snapshot) -> io::Result<String> {
    let root = snapshot.root.to_str().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "JSON 快照不支持非 UTF-8 路径")
    })?;
    let mut output = String::new();
    let _ = writeln!(output, "{{");
    let _ = writeln!(output, "  \"root\": {},", json_string(root));
    let _ = writeln!(output, "  \"captured_at\": {},", snapshot.captured_at);
    let _ = writeln!(output, "  \"directories\": [");
    for (index, path) in snapshot.directories.iter().enumerate() {
        let path = path.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "JSON 快照不支持非 UTF-8 路径")
        })?;
        let comma = if index + 1 == snapshot.directories.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(output, "    {}{}", json_string(path), comma);
    }
    let _ = writeln!(output, "  ],");
    let _ = writeln!(output, "  \"incomplete_directories\": [");
    for (index, path) in snapshot.incomplete_directories.iter().enumerate() {
        let path = path.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "JSON 快照不支持非 UTF-8 路径")
        })?;
        let comma = if index + 1 == snapshot.incomplete_directories.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(output, "    {}{}", json_string(path), comma);
    }
    let _ = writeln!(output, "  ],");
    let _ = writeln!(output, "  \"files\": [");
    for (index, file) in snapshot.files.iter().enumerate() {
        let path = file.path.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "JSON 快照不支持非 UTF-8 路径")
        })?;
        let comma = if index + 1 == snapshot.files.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            output,
            "    {{\"path\": {}, \"size\": {}, \"allocated_size\": {}, \"modified_unix_nanos\": {}}}{}",
            json_string(path),
            file.size,
            file.allocated_size
                .map_or_else(|| "null".to_owned(), |size| size.to_string()),
            system_time_unix_nanos(file.modified),
            comma
        );
    }
    let _ = writeln!(output, "  ]");
    let _ = writeln!(output, "}}");
    Ok(output)
}

fn load_snapshot(path: &Path) -> io::Result<spacehound::snapshots::Snapshot> {
    let mut file = fs::File::open(path)?;
    let mut first = [0_u8; 1];
    let is_json = loop {
        if file.read(&mut first)? == 0 {
            break false;
        }
        if !first[0].is_ascii_whitespace() {
            break first[0] == b'{';
        }
    };
    if is_json {
        let contents = fs::read_to_string(path)?;
        parse_snapshot_json(&contents)
    } else {
        spacehound::snapshots::load(path)
    }
}

fn load_named_snapshot(root: &Path, name: &str) -> io::Result<spacehound::snapshots::Snapshot> {
    let snapshots = spacehound::snapshots::list_named(root)?;
    let path = snapshots
        .iter()
        .find(|snapshot| snapshot.name == name)
        .map(|snapshot| &snapshot.path)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("未找到扫描目录“{}”中的具名快照“{name}”", root.display()),
            )
        })?;
    spacehound::snapshots::load(path)
}

fn parse_snapshot_json(contents: &str) -> io::Result<spacehound::snapshots::Snapshot> {
    let value = JsonParser::new(contents).parse()?;
    let mut object = json_object(value, "快照 JSON 根节点必须是对象")?;
    let root = PathBuf::from(json_string_field(&mut object, "root")?);
    if !root.is_absolute() {
        return Err(invalid_json_snapshot("快照扫描根目录必须是绝对路径"));
    }
    let captured_at = json_u64_field(&mut object, "captured_at")?;
    let directories = json_path_array_field(&mut object, "directories")?;
    let incomplete_directories = json_path_array_field(&mut object, "incomplete_directories")?;
    let files = json_array_field(&mut object, "files")?
        .into_iter()
        .map(|value| {
            let mut file = json_object(value, "快照文件条目必须是对象")?;
            let path = PathBuf::from(json_string_field(&mut file, "path")?);
            let size = json_u64_field(&mut file, "size")?;
            let allocated_size = json_optional_u64_field(&mut file, "allocated_size")?;
            let modified =
                system_time_from_unix_nanos(json_i128_field(&mut file, "modified_unix_nanos")?)?;
            if !path.is_absolute() || !path.starts_with(&root) {
                return Err(invalid_json_snapshot("快照文件路径不在扫描根目录内"));
            }
            Ok(spacehound::FileEntry {
                path,
                size,
                allocated_size,
                modified,
            })
        })
        .collect::<io::Result<Vec<_>>>()?;

    for paths in [&directories, &incomplete_directories] {
        let mut seen = HashSet::new();
        for path in paths {
            if !path.is_absolute() || !path.starts_with(&root) {
                return Err(invalid_json_snapshot("快照目录路径不在扫描根目录内"));
            }
            if !seen.insert(path) {
                return Err(invalid_json_snapshot("快照包含重复目录路径"));
            }
        }
    }
    let mut seen_files = HashSet::new();
    if files.iter().any(|file| !seen_files.insert(&file.path)) {
        return Err(invalid_json_snapshot("快照包含重复文件路径"));
    }

    Ok(spacehound::snapshots::Snapshot {
        root,
        captured_at,
        files,
        directories,
        incomplete_directories,
    })
}

fn system_time_unix_nanos(time: SystemTime) -> i128 {
    const NANOS_PER_SECOND: i128 = 1_000_000_000;
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::from(duration.as_secs()) * NANOS_PER_SECOND + i128::from(duration.subsec_nanos())
        }
        Err(error) => {
            let duration = error.duration();
            -(i128::from(duration.as_secs()) * NANOS_PER_SECOND
                + i128::from(duration.subsec_nanos()))
        }
    }
}

fn system_time_from_unix_nanos(nanoseconds: i128) -> io::Result<SystemTime> {
    let absolute = nanoseconds.unsigned_abs();
    let seconds = u64::try_from(absolute / 1_000_000_000)
        .map_err(|_| invalid_json_snapshot("快照包含超出支持范围的修改时间"))?;
    let nanos = (absolute % 1_000_000_000) as u32;
    let duration = Duration::new(seconds, nanos);
    if nanoseconds >= 0 {
        UNIX_EPOCH
            .checked_add(duration)
            .ok_or_else(|| invalid_json_snapshot("快照包含超出支持范围的修改时间"))
    } else {
        UNIX_EPOCH
            .checked_sub(duration)
            .ok_or_else(|| invalid_json_snapshot("快照包含超出支持范围的修改时间"))
    }
}

fn invalid_json_snapshot(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

enum JsonValue {
    Null,
    Bool,
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

struct JsonParser<'a> {
    input: &'a str,
    cursor: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, cursor: 0 }
    }

    fn parse(mut self) -> io::Result<JsonValue> {
        self.skip_whitespace();
        let value = self.parse_value(0)?;
        self.skip_whitespace();
        if self.cursor != self.input.len() {
            return Err(invalid_json_snapshot("快照 JSON 末尾包含无效数据"));
        }
        Ok(value)
    }

    fn parse_value(&mut self, depth: usize) -> io::Result<JsonValue> {
        if depth > 128 {
            return Err(invalid_json_snapshot("快照 JSON 嵌套层级过深"));
        }
        self.skip_whitespace();
        match self.peek_char() {
            Some('{') => self.parse_object(depth + 1),
            Some('[') => self.parse_array(depth + 1),
            Some('"') => self.parse_string().map(JsonValue::String),
            Some('t') => {
                self.consume_keyword("true")?;
                Ok(JsonValue::Bool)
            }
            Some('f') => {
                self.consume_keyword("false")?;
                Ok(JsonValue::Bool)
            }
            Some('n') => {
                self.consume_keyword("null")?;
                Ok(JsonValue::Null)
            }
            Some('-' | '0'..='9') => self.parse_number().map(JsonValue::Number),
            _ => Err(invalid_json_snapshot("快照包含无效 JSON 值")),
        }
    }

    fn parse_object(&mut self, depth: usize) -> io::Result<JsonValue> {
        self.expect_char('{')?;
        self.skip_whitespace();
        let mut object = BTreeMap::new();
        if self.consume_char('}') {
            return Ok(JsonValue::Object(object));
        }
        loop {
            self.skip_whitespace();
            if self.peek_char() != Some('"') {
                return Err(invalid_json_snapshot("快照 JSON 对象键必须是字符串"));
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect_char(':')?;
            let value = self.parse_value(depth)?;
            if object.insert(key, value).is_some() {
                return Err(invalid_json_snapshot("快照 JSON 对象包含重复字段"));
            }
            self.skip_whitespace();
            if self.consume_char('}') {
                break;
            }
            self.expect_char(',')?;
        }
        Ok(JsonValue::Object(object))
    }

    fn parse_array(&mut self, depth: usize) -> io::Result<JsonValue> {
        self.expect_char('[')?;
        self.skip_whitespace();
        let mut values = Vec::new();
        if self.consume_char(']') {
            return Ok(JsonValue::Array(values));
        }
        loop {
            values.push(self.parse_value(depth)?);
            self.skip_whitespace();
            if self.consume_char(']') {
                break;
            }
            self.expect_char(',')?;
        }
        Ok(JsonValue::Array(values))
    }

    fn parse_string(&mut self) -> io::Result<String> {
        self.expect_char('"')?;
        let mut value = String::new();
        loop {
            let Some(character) = self.next_char() else {
                return Err(invalid_json_snapshot("快照 JSON 字符串未闭合"));
            };
            match character {
                '"' => return Ok(value),
                '\\' => match self.next_char() {
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some('/') => value.push('/'),
                    Some('b') => value.push('\u{08}'),
                    Some('f') => value.push('\u{0c}'),
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('u') => value.push(self.parse_unicode_escape()?),
                    _ => return Err(invalid_json_snapshot("快照 JSON 字符串包含无效转义")),
                },
                character if character <= '\u{1f}' => {
                    return Err(invalid_json_snapshot("快照 JSON 字符串包含控制字符"));
                }
                character => value.push(character),
            }
        }
    }

    fn parse_unicode_escape(&mut self) -> io::Result<char> {
        let codepoint = self.parse_hex_quad()?;
        let scalar = if (0xd800..=0xdbff).contains(&codepoint) {
            if !self.consume_char('\\') || !self.consume_char('u') {
                return Err(invalid_json_snapshot("快照 JSON 包含无效 Unicode 转义"));
            }
            let low = self.parse_hex_quad()?;
            if !(0xdc00..=0xdfff).contains(&low) {
                return Err(invalid_json_snapshot("快照 JSON 包含无效 Unicode 转义"));
            }
            0x10000 + ((codepoint - 0xd800) << 10) + (low - 0xdc00)
        } else if (0xdc00..=0xdfff).contains(&codepoint) {
            return Err(invalid_json_snapshot("快照 JSON 包含无效 Unicode 转义"));
        } else {
            codepoint
        };
        char::from_u32(scalar)
            .ok_or_else(|| invalid_json_snapshot("快照 JSON 包含无效 Unicode 转义"))
    }

    fn parse_hex_quad(&mut self) -> io::Result<u32> {
        let mut value = 0_u32;
        for _ in 0..4 {
            let digit = self
                .next_char()
                .and_then(|character| character.to_digit(16))
                .ok_or_else(|| invalid_json_snapshot("快照 JSON 包含无效 Unicode 转义"))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> io::Result<String> {
        let start = self.cursor;
        self.consume_char('-');
        match self.peek_char() {
            Some('0') => {
                self.next_char();
            }
            Some('1'..='9') => {
                self.next_char();
                while matches!(self.peek_char(), Some('0'..='9')) {
                    self.next_char();
                }
            }
            _ => return Err(invalid_json_snapshot("快照包含无效 JSON 数字")),
        }
        if self.consume_char('.') {
            if !matches!(self.peek_char(), Some('0'..='9')) {
                return Err(invalid_json_snapshot("快照包含无效 JSON 数字"));
            }
            while matches!(self.peek_char(), Some('0'..='9')) {
                self.next_char();
            }
        }
        if matches!(self.peek_char(), Some('e' | 'E')) {
            self.next_char();
            if matches!(self.peek_char(), Some('+' | '-')) {
                self.next_char();
            }
            if !matches!(self.peek_char(), Some('0'..='9')) {
                return Err(invalid_json_snapshot("快照包含无效 JSON 数字"));
            }
            while matches!(self.peek_char(), Some('0'..='9')) {
                self.next_char();
            }
        }
        Ok(self.input[start..self.cursor].to_owned())
    }

    fn consume_keyword(&mut self, keyword: &str) -> io::Result<()> {
        if self.input[self.cursor..].starts_with(keyword) {
            self.cursor += keyword.len();
            Ok(())
        } else {
            Err(invalid_json_snapshot("快照包含无效 JSON 值"))
        }
    }

    fn expect_char(&mut self, expected: char) -> io::Result<()> {
        if self.consume_char(expected) {
            Ok(())
        } else {
            Err(invalid_json_snapshot("快照 JSON 结构无效"))
        }
    }

    fn consume_char(&mut self, expected: char) -> bool {
        if self.peek_char() == Some(expected) {
            self.next_char();
            true
        } else {
            false
        }
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek_char(), Some(' ' | '\n' | '\r' | '\t')) {
            self.next_char();
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.input[self.cursor..].chars().next()
    }

    fn next_char(&mut self) -> Option<char> {
        let character = self.peek_char()?;
        self.cursor += character.len_utf8();
        Some(character)
    }
}

fn json_object(value: JsonValue, message: &str) -> io::Result<BTreeMap<String, JsonValue>> {
    match value {
        JsonValue::Object(object) => Ok(object),
        _ => Err(invalid_json_snapshot(message)),
    }
}

fn json_array_field(
    object: &mut BTreeMap<String, JsonValue>,
    key: &str,
) -> io::Result<Vec<JsonValue>> {
    match object.remove(key) {
        Some(JsonValue::Array(values)) => Ok(values),
        _ => Err(invalid_json_snapshot("快照 JSON 缺少有效数组字段")),
    }
}

fn json_path_array_field(
    object: &mut BTreeMap<String, JsonValue>,
    key: &str,
) -> io::Result<Vec<PathBuf>> {
    json_array_field(object, key)?
        .into_iter()
        .map(|value| match value {
            JsonValue::String(path) => Ok(PathBuf::from(path)),
            _ => Err(invalid_json_snapshot("快照目录路径必须是字符串")),
        })
        .collect()
}

fn json_string_field(object: &mut BTreeMap<String, JsonValue>, key: &str) -> io::Result<String> {
    match object.remove(key) {
        Some(JsonValue::String(value)) => Ok(value),
        _ => Err(invalid_json_snapshot("快照 JSON 缺少有效字符串字段")),
    }
}

fn json_u64_field(object: &mut BTreeMap<String, JsonValue>, key: &str) -> io::Result<u64> {
    match object.remove(key) {
        Some(JsonValue::Number(value)) => value
            .parse()
            .map_err(|_| invalid_json_snapshot("快照 JSON 包含无效整数")),
        _ => Err(invalid_json_snapshot("快照 JSON 缺少有效整数字段")),
    }
}

fn json_optional_u64_field(
    object: &mut BTreeMap<String, JsonValue>,
    key: &str,
) -> io::Result<Option<u64>> {
    match object.remove(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(value)) => value
            .parse()
            .map(Some)
            .map_err(|_| invalid_json_snapshot("快照 JSON 包含无效整数")),
        _ => Err(invalid_json_snapshot("快照 JSON 包含无效的可选整数字段")),
    }
}

fn json_i128_field(object: &mut BTreeMap<String, JsonValue>, key: &str) -> io::Result<i128> {
    match object.remove(key) {
        Some(JsonValue::Number(value)) => value
            .parse()
            .map_err(|_| invalid_json_snapshot("快照 JSON 包含无效整数")),
        _ => Err(invalid_json_snapshot("快照 JSON 缺少有效整数字段")),
    }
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
    write_output_atomically(&output, manifest)?;
    Ok(output)
}

fn write_output_atomically(output: &Path, contents: &str) -> io::Result<()> {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temporary = parent.join(format!(
        ".spacehound-output-{}-{timestamp}.tmp",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    if let Err(error) = file.write_all(contents.as_bytes()) {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    drop(file);

    #[cfg(windows)]
    let rename_result = replace_output(&temporary, output);
    #[cfg(not(windows))]
    let rename_result = fs::rename(&temporary, output);

    if let Err(error) = rename_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

#[cfg(windows)]
fn replace_output(temporary: &Path, output: &Path) -> io::Result<()> {
    match fs::symlink_metadata(output) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::rename(temporary, output),
        Err(error) => Err(error),
        Ok(metadata) if !metadata.is_file() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "输出路径必须是普通文件",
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
                            "替换输出文件失败，同时恢复旧文件失败。旧文件保存在 {}。错误分别为 {replace_error}，{restore_error}",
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
    print!("{}", growth_comparison_table(report));
}

fn growth_comparison_table(report: &spacehound::growth_compare::GrowthReport) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "磁盘变化比较：{}", report.root.display());
    let _ = writeln!(
        output,
        "扫描目录净变化：{} · 当前总占用 {} · 之前总占用 {} · 共同可比较范围",
        signed_bytes(report.total_delta),
        format_bytes(report.current_total_bytes),
        format_bytes(report.old_total_bytes)
    );

    let _ = writeln!(output, "\n目录大小包含全部后代，父目录和子目录不可相加。");
    let _ = writeln!(output, "\n增长最多的目录：");
    let growth = report
        .directories
        .iter()
        .filter(|change| {
            change.path != report.root && (change.delta > 0 || change.status == "新增")
        })
        .collect::<Vec<_>>();
    if growth.is_empty() {
        let _ = writeln!(output, "  （没有增长的子目录）");
    } else {
        for change in growth {
            let _ = writeln!(
                output,
                "  {:>10}  当前 {:>10}  {}  之前 {:>10}  状态 {}",
                signed_bytes(change.delta),
                format_bytes(change.current_size),
                change.path.display(),
                format_bytes(change.previous_size),
                change.status
            );
        }
    }

    let _ = writeln!(output, "\n缩减最多的目录：");
    let shrink = report
        .directories
        .iter()
        .filter(|change| {
            change.path != report.root && (change.delta < 0 || change.status == "删除")
        })
        .collect::<Vec<_>>();
    if shrink.is_empty() {
        let _ = writeln!(output, "  （没有缩减的子目录）");
    } else {
        for change in shrink {
            let _ = writeln!(
                output,
                "  {:>10}  当前 {:>10}  {}  之前 {:>10}  状态 {}",
                signed_bytes(change.delta),
                format_bytes(change.current_size),
                change.path.display(),
                format_bytes(change.previous_size),
                change.status
            );
        }
    }

    let _ = writeln!(output, "\n文件变化：");
    if report.file_changes.is_empty() {
        let _ = writeln!(output, "  （没有文件新增、删除或大小变化）");
    } else {
        let _ = writeln!(
            output,
            "  {:<8}  {:>16}  {:>16}  {:>14}  路径",
            "变化类型", "之前大小（字节）", "当前大小（字节）", "变化（字节）"
        );
        for change in &report.file_changes {
            let kind = match (change.previous_size, change.current_size) {
                (None, Some(_)) => "新增",
                (Some(_), None) => "删除",
                (Some(_), Some(_)) => "大小变化",
                (None, None) => continue,
            };
            let previous_size = change
                .previous_size
                .map_or_else(|| "—".to_owned(), |size| size.to_string());
            let current_size = change
                .current_size
                .map_or_else(|| "—".to_owned(), |size| size.to_string());
            let _ = writeln!(
                output,
                "  {:<8}  {:>16}  {:>16}  {:>+14}  {}",
                kind,
                previous_size,
                current_size,
                change.delta,
                change.path.display()
            );
        }
    }

    if !report.incomplete_directories.is_empty() {
        let _ = writeln!(
            output,
            "\n未完整扫描的目录（相关文件和目录变化未纳入净变化）："
        );
        for path in &report.incomplete_directories {
            let _ = writeln!(output, "  {}", path.display());
        }
    }

    output
}

fn growth_comparison_json(report: &spacehound::growth_compare::GrowthReport) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "{{");
    let _ = writeln!(
        output,
        "  \"root\": {},",
        json_string(&report.root.display().to_string())
    );
    let _ = writeln!(output, "  \"old_total_bytes\": {},", report.old_total_bytes);
    let _ = writeln!(
        output,
        "  \"current_total_bytes\": {},",
        report.current_total_bytes
    );
    let _ = writeln!(output, "  \"total_delta\": {},", report.total_delta);
    let _ = writeln!(output, "  \"directories\": [");
    for (index, change) in report.directories.iter().enumerate() {
        let comma = if index + 1 == report.directories.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            output,
            "    {{\"type\": {}, \"path\": {}, \"previous_size\": {}, \"current_size\": {}, \"delta\": {}}}{}",
            json_string(change.status),
            json_string(&change.path.display().to_string()),
            change.previous_size,
            change.current_size,
            change.delta,
            comma
        );
    }
    let _ = writeln!(output, "  ],");
    let _ = writeln!(output, "  \"file_changes\": [");
    for (index, change) in report.file_changes.iter().enumerate() {
        let kind = match (change.previous_size, change.current_size) {
            (None, Some(_)) => "新增",
            (Some(_), None) => "删除",
            (Some(_), Some(_)) => "大小变化",
            (None, None) => continue,
        };
        let comma = if index + 1 == report.file_changes.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            output,
            "    {{\"type\": {}, \"path\": {}, \"previous_size\": {}, \"current_size\": {}, \"delta\": {}}}{}",
            json_string(kind),
            json_string(&change.path.display().to_string()),
            json_optional_u64(change.previous_size),
            json_optional_u64(change.current_size),
            change.delta,
            comma
        );
    }
    let _ = writeln!(output, "  ],");
    let _ = writeln!(output, "  \"incomplete_directories\": [");
    for (index, path) in report.incomplete_directories.iter().enumerate() {
        let comma = if index + 1 == report.incomplete_directories.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            output,
            "    {}{}",
            json_string(&path.display().to_string()),
            comma
        );
    }
    let _ = writeln!(output, "  ]");
    let _ = writeln!(output, "}}");
    output
}

fn directory_comparison_table(
    report: &spacehound::directory_compare::DirectoryCompareReport,
    status: DirectoryCompareStatus,
) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "基准目录：{}", report.old_root.display());
    let _ = writeln!(output, "待比较目录：{}", report.new_root.display());
    let _ = writeln!(
        output,
        "\n变化汇总（状态：{}）：",
        directory_compare_status_label(status)
    );

    let mut total = 0;
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Added
    ) {
        let _ = writeln!(output, "  新增：{}", report.added.len());
        total += report.added.len();
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Removed
    ) {
        let _ = writeln!(output, "  删除：{}", report.removed.len());
        total += report.removed.len();
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Changed
    ) {
        let _ = writeln!(output, "  内容变化：{}", report.content_changed.len());
        total += report.content_changed.len();
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::MetadataOnly
    ) {
        let _ = writeln!(output, "  仅元数据变化：{}", report.metadata_only.len());
        total += report.metadata_only.len();
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Unreadable
    ) {
        let _ = writeln!(output, "  无法读取：{}", report.unreadable.len());
        total += report.unreadable.len();
    }
    let _ = writeln!(output, "  合计：{}", total);

    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Added
    ) {
        append_directory_compare_paths(&mut output, "新增文件", &report.added);
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Removed
    ) {
        append_directory_compare_paths(&mut output, "已删除文件", &report.removed);
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Changed
    ) {
        append_directory_compare_paths(&mut output, "内容变化文件", &report.content_changed);
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::MetadataOnly
    ) {
        append_directory_compare_paths(&mut output, "仅元数据变化文件", &report.metadata_only);
    }
    if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Unreadable
    ) {
        let _ = writeln!(output, "\n无法读取的文件或目录：");
        if report.unreadable.is_empty() {
            let _ = writeln!(output, "  （无）");
        } else {
            for unreadable in &report.unreadable {
                let side = match unreadable.side.as_str() {
                    "old" => "基准目录",
                    "new" => "待比较目录",
                    _ => unreadable.side.as_str(),
                };
                let _ = writeln!(
                    output,
                    "  {}（{}侧：{}）",
                    unreadable.path.display(),
                    side,
                    unreadable.error
                );
            }
        }
    }
    output
}

fn append_directory_compare_paths(output: &mut String, label: &str, paths: &[PathBuf]) {
    let _ = writeln!(output, "\n{label}：");
    if paths.is_empty() {
        let _ = writeln!(output, "  （无）");
    } else {
        for path in paths {
            let _ = writeln!(output, "  {}", path.display());
        }
    }
}

fn directory_comparison_json(
    report: &spacehound::directory_compare::DirectoryCompareReport,
    status: DirectoryCompareStatus,
) -> String {
    let added = if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Added
    ) {
        report.added.as_slice()
    } else {
        &[][..]
    };
    let removed = if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Removed
    ) {
        report.removed.as_slice()
    } else {
        &[][..]
    };
    let content_changed = if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Changed
    ) {
        report.content_changed.as_slice()
    } else {
        &[][..]
    };
    let metadata_only = if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::MetadataOnly
    ) {
        report.metadata_only.as_slice()
    } else {
        &[][..]
    };
    let unreadable = if matches!(
        status,
        DirectoryCompareStatus::All | DirectoryCompareStatus::Unreadable
    ) {
        report.unreadable.as_slice()
    } else {
        &[][..]
    };

    let mut output = String::new();
    let _ = writeln!(output, "{{");
    let _ = writeln!(
        output,
        "  \"old_root\": {},",
        json_string(&report.old_root.display().to_string())
    );
    let _ = writeln!(
        output,
        "  \"new_root\": {},",
        json_string(&report.new_root.display().to_string())
    );
    append_directory_compare_json_paths(&mut output, "added", added, true);
    append_directory_compare_json_paths(&mut output, "removed", removed, true);
    append_directory_compare_json_paths(&mut output, "content_changed", content_changed, true);
    append_directory_compare_json_paths(&mut output, "metadata_only", metadata_only, true);
    let _ = writeln!(output, "  \"unreadable\": [");
    for (index, file) in unreadable.iter().enumerate() {
        let comma = if index + 1 == unreadable.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            output,
            "    {{\"path\": {}, \"side\": {}, \"error\": {}}}{}",
            json_string(&file.path.display().to_string()),
            json_string(&file.side),
            json_string(&file.error),
            comma
        );
    }
    let _ = writeln!(output, "  ]");
    let _ = writeln!(output, "}}");
    output
}

fn append_directory_compare_json_paths(
    output: &mut String,
    name: &str,
    paths: &[PathBuf],
    comma_after: bool,
) {
    let _ = writeln!(output, "  \"{name}\": [");
    for (index, path) in paths.iter().enumerate() {
        let comma = if index + 1 == paths.len() { "" } else { "," };
        let _ = writeln!(
            output,
            "    {}{}",
            json_string(&path.display().to_string()),
            comma
        );
    }
    let _ = writeln!(output, "  ]{}", if comma_after { "," } else { "" });
}

fn directory_compare_status_label(status: DirectoryCompareStatus) -> &'static str {
    match status {
        DirectoryCompareStatus::All => "全部",
        DirectoryCompareStatus::Added => "新增",
        DirectoryCompareStatus::Removed => "删除",
        DirectoryCompareStatus::Changed => "内容变化",
        DirectoryCompareStatus::MetadataOnly => "仅元数据变化",
        DirectoryCompareStatus::Unreadable => "无法读取",
    }
}

fn json_optional_u64(value: Option<u64>) -> String {
    value.map_or_else(|| "null".to_owned(), |size| size.to_string())
}

fn json_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\u{08}' => escaped.push_str("\\b"),
            '\u{0c}' => escaped.push_str("\\f"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character <= '\u{1f}' => {
                let _ = write!(escaped, "\\u{:04x}", character as u32);
            }
            character => escaped.push(character),
        }
    }
    escaped.push('"');
    escaped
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

fn print_scan_report(report: &spacehound::ScanReport, show_files: bool) {
    println!("Spacehound 扫描结果：{}", report.root.display());
    if !report.excluded_directories.is_empty() {
        println!("已应用排除目录：");
        for directory in &report.excluded_directories {
            println!("  {}", directory.display());
        }
    }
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

    println!("\n目录实际分配空间排行（子树内按文件身份去重；不代表删除后可释放空间）：");
    let mut allocated_directories: Vec<_> = report.allocated_dir_sizes.iter().collect();
    allocated_directories.sort_by(
        |(path_a, size_a), (path_b, size_b)| match (size_a, size_b) {
            (Some(size_a), Some(size_b)) => size_b.cmp(size_a).then_with(|| path_a.cmp(path_b)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => path_a.cmp(path_b),
        },
    );
    if allocated_directories.is_empty() {
        println!("  （没有可统计的子目录）");
    } else {
        for (path, size) in allocated_directories.into_iter().take(10) {
            let display_size = size
                .map(format_bytes)
                .unwrap_or_else(|| "不可用".to_owned());
            println!("  {:>10}  {}", display_size, path.display());
        }
    }

    print_hardlink_groups(report);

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

    if !show_files {
        println!(
            "\n使用 `spacehound scan <路径> --files` 查看全部文件清单，或使用 `spacehound types <路径> --extension .jpg` 查看指定扩展名。"
        );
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

fn print_archive_candidates(files: &[spacehound::FileEntry]) {
    println!("\n按最后修改时间筛选的候选文件：{} 个", files.len());
    if files.is_empty() {
        println!("  （没有符合筛选条件的文件）");
        return;
    }
    println!("{:>12}  {:<25}  文件路径", "大小", "最后修改时间");
    for file in files {
        println!(
            "{:>12}  {:<25}  {}",
            format_bytes(file.size),
            spacehound::file_age::format_modified(file.modified),
            file.path.display()
        );
    }
}

fn print_filtered_files(files: &[&spacehound::FileEntry]) {
    println!("匹配文件：{} 个", files.len());
    println!(
        "{:>12}  {:<25}  {:<8}  文件路径",
        "大小", "最后修改时间", "文件类型"
    );
    for file in files {
        println!(
            "{:>12}  {:<25}  {:<8}  {}",
            format_bytes(file.size),
            spacehound::file_age::format_modified(file.modified),
            spacehound::filetype_map::category_for_path(&file.path).label(),
            file.path.display()
        );
    }
}

fn candidate_manifest_format(path: &Path) -> ScanFormat {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("md" | "markdown") => ScanFormat::Markdown,
        _ => ScanFormat::Csv,
    }
}

fn cleaning_manifest_format(path: &Path) -> DirectoryUsageFormat {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("md" | "markdown") => DirectoryUsageFormat::Markdown,
        _ => DirectoryUsageFormat::Csv,
    }
}

fn directory_usage_cleaning_manifest_csv(
    directories: &[spacehound::directory_usage::DirectoryUsage],
    files: &[&spacehound::FileEntry],
) -> String {
    let mut csv = String::from("\u{feff}类型,路径,大小_字节\r\n");
    for directory in directories {
        push_cleaning_manifest_csv_row(
            &mut csv,
            &[
                "目录（累计）".to_string(),
                directory.path.display().to_string(),
                directory.bytes.to_string(),
            ],
        );
    }
    for file in files {
        push_cleaning_manifest_csv_row(
            &mut csv,
            &[
                "文件（逻辑大小）".to_string(),
                file.path.display().to_string(),
                file.size.to_string(),
            ],
        );
    }
    csv
}

fn push_cleaning_manifest_csv_row(csv: &mut String, columns: &[String]) {
    for (index, column) in columns.iter().enumerate() {
        if index > 0 {
            csv.push(',');
        }
        if column
            .chars()
            .any(|character| matches!(character, ',' | '"' | '\r' | '\n'))
        {
            csv.push('"');
            csv.push_str(&column.replace('"', "\"\""));
            csv.push('"');
        } else {
            csv.push_str(column);
        }
    }
    csv.push_str("\r\n");
}

fn directory_usage_cleaning_manifest_markdown(
    scan_root: &Path,
    directories: &[spacehound::directory_usage::DirectoryUsage],
    files: &[&spacehound::FileEntry],
) -> String {
    let mut markdown = format!(
        "# 目录与文件排行清理清单\n\n扫描范围：{}\n\n目录大小为累计值，包含其子目录内容；请勿将父目录、子目录和文件行重复相加。文件大小为逻辑大小。\n\n| 类型 | 路径 | 大小（字节） |\n| --- | --- | ---: |\n",
        cleaning_manifest_markdown_cell(&scan_root.display().to_string())
    );
    for directory in directories {
        let _ = writeln!(
            markdown,
            "| 目录（累计） | {} | {} |",
            cleaning_manifest_markdown_cell(&directory.path.display().to_string()),
            directory.bytes
        );
    }
    for file in files {
        let _ = writeln!(
            markdown,
            "| 文件（逻辑大小） | {} | {} |",
            cleaning_manifest_markdown_cell(&file.path.display().to_string()),
            file.size
        );
    }
    markdown
}

fn cleaning_manifest_markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}

fn print_extension_usage(
    report: &spacehound::ScanReport,
    extensions: &[spacehound::filetype_usage::ExtensionUsage],
    sort: TypesSortBy,
) {
    println!("文件扩展名占用：{}", report.root.display());
    let order = match sort {
        TypesSortBy::Size => "扩展名占用从高到低",
        TypesSortBy::Extension => "扩展名",
    };
    println!(
        "扫描到 {} 个文件，总占用 {}（{} 字节）；按{}排序。",
        report.files.len(),
        format_bytes(report.total_bytes),
        report.total_bytes,
        order
    );
    println!(
        "统计口径：普通文件逻辑大小；目录内符号链接不跟随，硬链接的多个路径按路径分别计入，不等同实际物理块占用。"
    );
    println!(
        "\n{:<18} {:>10} {:>14} {:>12}",
        "扩展名", "文件数", "占用", "占比"
    );
    for extension in extensions {
        println!(
            "{:<18} {:>10} {:>8} ({:>5} B) {:>11.2}%",
            extension.extension,
            extension.files,
            format_bytes(extension.bytes),
            extension.bytes,
            extension.percent
        );
    }
    if extensions.is_empty() {
        if report.files.is_empty() {
            println!("没有扫描到文件。");
        } else {
            println!("没有匹配的扩展名；请检查 --extension 的值。");
        }
    }
}

fn scan_file_listing(
    files: &[spacehound::FileEntry],
    sort_by: Option<ScanFilesSortBy>,
    limit: Option<usize>,
) -> Vec<spacehound::FileEntry> {
    let mut listing = if sort_by.is_some() {
        files.to_vec()
    } else {
        spacehound::filetype_usage::summarize_extension_files(files)
            .into_iter()
            .flat_map(|extension| extension.files)
            .collect()
    };

    match sort_by {
        Some(ScanFilesSortBy::Size) => listing.sort_by(|left, right| {
            right
                .size
                .cmp(&left.size)
                .then_with(|| left.path.cmp(&right.path))
        }),
        Some(ScanFilesSortBy::Modified) => listing.sort_by(|left, right| {
            right
                .modified
                .cmp(&left.modified)
                .then_with(|| left.path.cmp(&right.path))
        }),
        Some(ScanFilesSortBy::Path) => listing.sort_by(|left, right| left.path.cmp(&right.path)),
        None => {}
    }
    if let Some(limit) = limit {
        listing.truncate(limit);
    }
    listing
}

fn print_scan_file_listing(
    files: &[spacehound::FileEntry],
    sort_by: Option<ScanFilesSortBy>,
    limit: Option<usize>,
    total: usize,
) {
    let order = match sort_by {
        Some(ScanFilesSortBy::Size) => "按文件大小从高到低排序",
        Some(ScanFilesSortBy::Modified) => "按最后修改时间从新到旧排序",
        Some(ScanFilesSortBy::Path) => "按完整路径升序排序",
        None => "按原有扩展名分组顺序排列",
    };
    match limit {
        Some(_) => println!(
            "\n{}，显示前 {} 项（共 {} 项）：",
            order,
            files.len(),
            total
        ),
        None => println!("\n{}，共 {} 项：", order, total),
    }
    if files.is_empty() {
        println!("没有匹配的文件。");
        return;
    }

    println!("{:>20}  {:<25}  文件路径", "大小", "最后修改时间");
    for file in files {
        println!(
            "{:>20}  {:<25}  {}",
            format_bytes_with_exact(file.size),
            spacehound::file_age::format_modified(file.modified),
            escaped_path(&file.path)
        );
    }
}

fn print_extension_files(extensions: &[spacehound::filetype_usage::ExtensionReport]) {
    println!("\n按扩展名文件清单：");
    println!("组内按文件大小从高到低排序，占比以扫描总占用为基数。");
    if extensions.is_empty() {
        println!("没有匹配的文件。");
        return;
    }
    for extension in extensions {
        println!(
            "\n{}  {} 个文件  {}  {:.2}%",
            extension.summary.extension,
            extension.summary.files,
            format_bytes_with_exact(extension.summary.bytes),
            extension.summary.percent
        );
        for file in &extension.files {
            println!(
                "  {:>20}  {}",
                format_bytes_with_exact(file.size),
                escaped_path(&file.path)
            );
        }
    }
}

fn print_type_usage(
    report: &spacehound::ScanReport,
    categories: &[spacehound::filetype_usage::CategoryUsage],
) {
    println!("文件类型空间汇总：{}", report.root.display());
    println!(
        "统计口径：扫描到的普通文件逻辑大小；硬链接的多个路径按路径分别计入。总占用 {}（{} 字节）",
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
    println!(
        "扫描范围：从根目录递归扫描普通文件；不跟随目录内的符号链接（若根路径本身是符号链接，则扫描其目标）。"
    );
    println!(
        "估算口径：文件大小为逻辑长度，可释放空间为估算值，不等同实际物理磁盘块回收量；本命令只报告，不会修改或删除文件。"
    );
    if !report.incomplete_directories.is_empty() {
        println!(
            "注意：{} 个目录未能完整读取，硬链接关系和可释放空间估算可能不完整。",
            report.incomplete_directories.len()
        );
    }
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
            let relation = group
                .identity_for_path(&file.path)
                .map(|identity| identity.relation_label())
                .unwrap_or_else(|| "文件身份未知，无法确认硬链接关系".to_owned());
            println!("  {} · {}", file.path.display(), relation);
        }
    }
    println!(
        "\n可用 `spacehound candidates {}` 生成供人工检查的清单；本命令不会修改或删除文件。",
        report.root.display()
    );
}

fn print_hardlink_inspection(report: &spacehound::hardlink_inspect::HardlinkInspection) {
    println!("硬链接检查：{}", report.target.display());
    println!("查找目录：{}", report.root.display());
    println!(
        "文件大小：{}（{} 字节）",
        format_bytes(report.logical_size),
        report.logical_size
    );
    match report.allocated_size {
        Some(size) => println!(
            "共享数据实际占用（同一文件对象只计一次）：{}（{} 字节）",
            format_bytes(size),
            size
        ),
        None => println!("共享数据实际占用（同一文件对象只计一次）：不可用"),
    }
    match report.system_link_count {
        Some(link_count) => println!("文件系统报告的硬链接总数：{link_count}"),
        None => println!("文件系统报告的硬链接总数：未知"),
    }

    println!(
        "查找目录内找到 {} 个同一文件路径：",
        report.matching_paths.len()
    );
    if report.matching_paths.is_empty() {
        println!("  （没有找到）");
    } else {
        for path in &report.matching_paths {
            println!("  {}", path.display());
        }
    }

    match report.links_not_found_under_root {
        Some(0) if !report.search_may_be_incomplete => {
            println!("文件系统报告的硬链接均已在查找目录内找到。")
        }
        Some(0) => println!("按系统链接数计算，未定位的硬链接路径为 0；但扫描可能不完整。"),
        Some(count) if report.search_may_be_incomplete => {
            println!("文件系统报告有至少 {count} 个硬链接路径未在本次扫描中定位；扫描可能不完整。")
        }
        Some(count) => println!("文件系统报告有 {count} 个硬链接未在查找目录内找到。"),
        None => println!("无法计算未在查找目录内找到的硬链接数。"),
    }

    if report.search_may_be_incomplete {
        println!("警告：扫描可能不完整，未找到的路径也可能位于无法完整扫描的位置。");
        for directory in &report.incomplete_directories {
            println!("  未完整扫描的目录：{}", directory.display());
        }
        for path in &report.identity_unavailable_paths {
            println!("  无法识别文件系统身份：{}", path.display());
        }
    }
    println!("此检查不会修改文件，也不估算可释放空间。");
}

fn print_hardlink_groups(report: &spacehound::ScanReport) {
    let hardlink_report = spacehound::hardlink_inspect::from_scan_report(report);
    println!("\n硬链接共享占用（按文件身份识别）：");
    if hardlink_report.groups.is_empty() {
        println!("  （本次扫描范围内未发现包含多个路径的硬链接组）");
    } else {
        println!("  本次扫描范围内发现 {} 组：", hardlink_report.groups.len());
        for group in &hardlink_report.groups {
            let allocated_size = group
                .unique_allocated_size
                .map(|size| format!("{}（{} 字节）", format_bytes(size), size))
                .unwrap_or_else(|| "不可用".to_owned());
            let system_link_count = group
                .system_link_count
                .map(|count| count.to_string())
                .unwrap_or_else(|| "未知".to_owned());
            println!(
                "  共享数据实际占用（同一文件对象只计一次）：{allocated_size} · 扫描内找到 {} 个路径 · 系统报告链接数：{system_link_count}",
                group.observed_link_count
            );
            for path in &group.paths {
                println!("    {}", path.display());
            }
            if let Some(count) = group.links_not_found_under_root.filter(|count| *count > 0) {
                println!(
                    "    至少 {count} 个系统链接未在本次扫描中定位；它们可能位于扫描范围外或未完整读取的位置。"
                );
            }
        }
    }
    if hardlink_report.search_may_be_incomplete() {
        println!("  警告：扫描可能不完整，硬链接组或路径可能有遗漏。");
    }
    println!("  删除其中一个路径通常不会释放共享数据块；本报告不预测可回收空间，也不会删除文件。");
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

fn print_open_deleted_report(report: &spacehound::open_deleted::OpenDeletedReport) {
    if !report.supported {
        println!("open-deleted 目前仅支持 Linux；本次未检查进程文件描述符。");
        return;
    }

    println!(
        "检查文件系统路径：{}",
        escaped_path(&report.filesystem_path)
    );
    println!("只读扫描 Linux 进程文件描述符；按设备号与 inode 合并同一文件对象。");
    println!("范围限制：仅显示当前权限可观察到的进程，结果可能不完整。没有结果不代表磁盘空间已完全释放或文件系统状态正常。");
    if report.inaccessible_entries > 0 {
        println!(
            "读取受限：{} 个进程或文件描述符条目无法读取；请在适当权限下重新检查。",
            report.inaccessible_entries
        );
    }

    if report.files.is_empty() {
        println!("当前可观察范围内未发现仍被进程持有的已删除普通文件。");
        return;
    }

    let logical_total = report
        .files
        .iter()
        .fold(0u64, |total, file| total.saturating_add(file.logical_size));
    let allocated_total = report.files.iter().fold(0u64, |total, file| {
        total.saturating_add(file.allocated_size.unwrap_or_default())
    });
    let unknown_allocated = report
        .files
        .iter()
        .filter(|file| file.allocated_size.is_none())
        .count();
    if unknown_allocated == 0 {
        println!(
            "发现 {} 个已删除普通文件对象；逻辑大小合计 {}，实际分配空间合计 {}。",
            report.files.len(),
            format_bytes_with_exact(logical_total),
            format_bytes_with_exact(allocated_total)
        );
    } else {
        println!(
            "发现 {} 个已删除普通文件对象；逻辑大小合计 {}，实际分配空间可观测小计 {}（{} 个对象不可用）。",
            report.files.len(),
            format_bytes_with_exact(logical_total),
            format_bytes_with_exact(allocated_total),
            unknown_allocated
        );
    }

    for (index, file) in report.files.iter().enumerate() {
        println!("\n{}. 原路径：{}", index + 1, escaped_path(&file.paths[0]));
        for path in file.paths.iter().skip(1) {
            println!("   同一文件对象的其他路径：{}", escaped_path(path));
        }
        println!(
            "   逻辑大小：{}",
            format_bytes_with_exact(file.logical_size)
        );
        match file.allocated_size {
            Some(size) => println!("   实际分配空间：{}", format_bytes_with_exact(size)),
            None => println!("   实际分配空间：不可用"),
        }
        println!("   持有进程：");
        for process in &file.processes {
            let name = process
                .name
                .as_deref()
                .map(|name| format!("（{}）", name.escape_debug()))
                .unwrap_or_else(|| "（名称不可获取）".to_owned());
            let descriptors = process
                .file_descriptors
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "     PID {}{} · 文件描述符：{}",
                process.pid, name, descriptors
            );
        }
    }
    println!("\n排查建议：核对原路径、PID 对应应用及日志轮转或文件替换配置；确认业务影响后，通过应用或服务自身支持的方式让进程关闭该文件，再重新查询。本命令不会关闭文件、结束进程或修改文件。",);
}

fn format_bytes_with_exact(bytes: u64) -> String {
    format!("{}（{} 字节）", format_bytes(bytes), bytes)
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

#[cfg(test)]
mod tests {
    use super::{
        parse_snapshot_json, scan_file_listing, snapshot_json, sort_large_files_by_allocated_size,
        Args, Command, ScanFilesSortBy,
    };
    use clap::Parser;
    use spacehound::snapshots::Snapshot;
    use spacehound::FileEntry;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn pass_windows_arguments() -> Vec<&'static str> {
        vec![
            "spacehound",
            "pass-windows",
            "targets.json",
            "--latitude",
            "31.2",
            "--longitude",
            "121.5",
            "--start",
            "2026-12-23T00:00:00Z",
            "--end",
            "2026-12-24T00:00:00Z",
        ]
    }

    #[test]
    fn pass_windows_pointing_uses_the_existing_command() {
        let mut arguments = pass_windows_arguments();
        arguments.push("--pointing");

        let parsed = Args::try_parse_from(arguments).unwrap();

        assert!(matches!(
            parsed.command,
            Command::PassWindows {
                pointing: true,
                ics: None,
                ..
            }
        ));
    }

    #[test]
    fn pass_windows_keeps_the_default_table_mode() {
        let parsed = Args::try_parse_from(pass_windows_arguments()).unwrap();

        assert!(matches!(
            parsed.command,
            Command::PassWindows {
                pointing: false,
                ics: None,
                ..
            }
        ));
    }

    #[test]
    fn pass_windows_pointing_conflicts_with_calendar_export() {
        let mut arguments = pass_windows_arguments();
        arguments.extend(["--pointing", "--ics", "-"]);

        let error = Args::try_parse_from(arguments).unwrap_err();

        assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn pass_windows_help_explains_pointing_timezone_and_visibility() {
        let help = Args::try_parse_from(["spacehound", "pass-windows", "--help"])
            .unwrap_err()
            .to_string();

        for expected in [
            "--pointing",
            "最高点",
            "UTC",
            "时区",
            "几何过境不保证肉眼可见",
        ] {
            assert!(help.contains(expected), "{help}");
        }
    }

    fn file(path: &str, allocated_size: Option<u64>) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size: 0,
            allocated_size,
            modified: SystemTime::UNIX_EPOCH,
        }
    }

    fn listed_file(path: &str, size: u64, modified_seconds: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size: None,
            modified: UNIX_EPOCH + Duration::from_secs(modified_seconds),
        }
    }

    #[test]
    fn allocated_sort_uses_cached_size_then_path_and_puts_unknown_last() {
        let mut files = vec![
            file("zeta", Some(1024)),
            file("beta", Some(2048)),
            file("unknown-z", None),
            file("alpha", Some(2048)),
            file("unknown-a", None),
        ];

        sort_large_files_by_allocated_size(&mut files);

        assert_eq!(
            files
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                Path::new("alpha"),
                Path::new("beta"),
                Path::new("zeta"),
                Path::new("unknown-a"),
                Path::new("unknown-z")
            ]
        );
    }

    #[test]
    fn scan_file_listing_sorts_by_size_then_path_and_applies_limit() {
        let files = vec![
            listed_file("zeta.txt", 10, 1),
            listed_file("largest.bin", 20, 1),
            listed_file("alpha.txt", 10, 1),
        ];

        let listing = scan_file_listing(&files, Some(ScanFilesSortBy::Size), Some(2));

        assert_eq!(
            listing
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("largest.bin"), Path::new("alpha.txt"),]
        );
    }

    #[test]
    fn scan_file_listing_sorts_by_modified_then_path() {
        let files = vec![
            listed_file("zeta.txt", 1, 9),
            listed_file("old.txt", 100, 2),
            listed_file("alpha.txt", 1, 9),
        ];

        let listing = scan_file_listing(&files, Some(ScanFilesSortBy::Modified), None);

        assert_eq!(
            listing
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                Path::new("alpha.txt"),
                Path::new("zeta.txt"),
                Path::new("old.txt"),
            ]
        );
    }

    #[test]
    fn scan_file_listing_sorts_by_path_and_applies_limit() {
        let files = vec![
            listed_file("zeta.txt", 100, 1),
            listed_file("middle.txt", 1, 1),
            listed_file("alpha.txt", 2, 1),
        ];

        let listing = scan_file_listing(&files, Some(ScanFilesSortBy::Path), Some(2));

        assert_eq!(
            listing
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("alpha.txt"), Path::new("middle.txt")]
        );
    }

    #[test]
    fn scan_file_listing_without_sort_preserves_extension_group_order() {
        let files = vec![
            listed_file("zeta.json", 1, 1),
            listed_file("charlie.txt", 4, 1),
            listed_file("alpha.txt", 4, 1),
            listed_file("beta.bin", 4, 1),
        ];

        let listing = scan_file_listing(&files, None, Some(3));

        assert_eq!(
            listing
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                Path::new("alpha.txt"),
                Path::new("charlie.txt"),
                Path::new("beta.bin"),
            ]
        );
    }

    #[test]
    fn json_snapshot_round_trip_preserves_allocated_size_and_reads_legacy_files() {
        let root = std::env::temp_dir().join("spacehound-json-snapshot-test");
        let snapshot = Snapshot {
            root: root.clone(),
            captured_at: 1,
            files: vec![FileEntry {
                path: root.join("file.bin"),
                size: 7,
                allocated_size: Some(4096),
                modified: UNIX_EPOCH,
            }],
            directories: Vec::new(),
            incomplete_directories: Vec::new(),
        };

        let encoded = snapshot_json(&snapshot).unwrap();
        let decoded = parse_snapshot_json(&encoded).unwrap();
        assert_eq!(decoded.files, snapshot.files);

        let legacy = format!(
            "{{\"root\":{},\"captured_at\":1,\"directories\":[],\"incomplete_directories\":[],\"files\":[{{\"path\":{},\"size\":7,\"modified_unix_nanos\":0}}]}}",
            super::json_string(root.to_str().unwrap()),
            super::json_string(root.join("file.bin").to_str().unwrap())
        );
        assert_eq!(
            parse_snapshot_json(&legacy).unwrap().files[0].allocated_size,
            None
        );
    }
}
