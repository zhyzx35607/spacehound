use crate::filetype_map::{self, FileCategory};
use crate::{DuplicateGroup, FileEntry, ScanReport};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupBy {
    Directory,
    Extension,
    Size,
}

pub type FileSortOrder = GroupBy;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileFilters {
    pub file_type: Option<FileCategory>,
    pub extension: Option<String>,
    pub directory: Option<PathBuf>,
    pub path_contains: Option<String>,
    pub min_size: u64,
}

/// Select files matching all supplied filters, preserving scan order.
pub fn filter_files<'a>(report: &'a ScanReport, filters: &FileFilters) -> Vec<&'a FileEntry> {
    let extension = filters
        .extension
        .as_deref()
        .map(filetype_map::normalize_extension_filter);
    let directory = filters.directory.as_deref().map(|directory| {
        normalize_path(if directory.is_absolute() {
            directory.to_path_buf()
        } else {
            report.root.join(directory)
        })
    });
    let path_contains = filters.path_contains.as_deref().map(str::to_lowercase);

    report
        .files
        .iter()
        .filter(|file| {
            file.size >= filters.min_size
                && filters.file_type.is_none_or(|file_type| {
                    filetype_map::category_for_path(&file.path) == file_type
                })
                && extension.as_ref().is_none_or(|extension| {
                    filetype_map::extension_for_path(&file.path) == *extension
                })
                && directory.as_ref().is_none_or(|directory| {
                    file.path
                        .parent()
                        .is_some_and(|parent| normalize_path(parent).starts_with(directory))
                })
                && path_contains.as_ref().is_none_or(|path_contains| {
                    file.path
                        .display()
                        .to_string()
                        .to_lowercase()
                        .contains(path_contains)
                })
        })
        .collect()
}

/// Serialize selected files as a CSV table with escaped fields.
pub fn filtered_files_csv(files: &[&FileEntry]) -> String {
    let mut csv = String::from("\u{feff}路径,大小_字节,最后修改时间,文件类型\r\n");
    for file in files {
        let fields = [
            display_path(&file.path),
            file.size.to_string(),
            crate::file_age::format_modified(file.modified),
            filetype_map::category_for_path(&file.path)
                .label()
                .to_owned(),
        ];
        for (index, field) in fields.iter().enumerate() {
            if index > 0 {
                csv.push(',');
            }
            csv_field(&mut csv, field);
        }
        csv.push_str("\r\n");
    }
    csv
}

fn normalize_path(path: impl AsRef<Path>) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.as_ref().components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if normalized.file_name().is_some_and(|name| name != "..") {
                    normalized.pop();
                } else if !normalized.has_root() {
                    normalized.push("..");
                }
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

impl GroupBy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::Extension => "extension",
            Self::Size => "size",
        }
    }
}

/// Return files in a stable order suitable for inventory reports.
pub fn ordered_files(report: &ScanReport, order: GroupBy) -> Vec<&FileEntry> {
    let mut files = report.files.iter().collect::<Vec<_>>();
    match order {
        GroupBy::Directory => files.sort_by(|left, right| {
            directory_of(&left.path)
                .cmp(&directory_of(&right.path))
                .then_with(|| left.path.cmp(&right.path))
        }),
        GroupBy::Extension => files.sort_by(|left, right| {
            extension_of(&left.path)
                .cmp(&extension_of(&right.path))
                .then_with(|| left.path.cmp(&right.path))
        }),
        GroupBy::Size => files.sort_by(|left, right| {
            right
                .size
                .cmp(&left.size)
                .then_with(|| left.path.cmp(&right.path))
        }),
    }
    files
}

pub fn files_by_directory(report: &ScanReport) -> Vec<&FileEntry> {
    ordered_files(report, GroupBy::Directory)
}

pub fn files_by_extension(report: &ScanReport) -> Vec<&FileEntry> {
    ordered_files(report, GroupBy::Extension)
}

pub fn files_by_size(report: &ScanReport) -> Vec<&FileEntry> {
    ordered_files(report, GroupBy::Size)
}

/// Serialize the complete scan report as deterministic JSON.
pub fn to_json(report: &ScanReport, group_by: GroupBy) -> String {
    let mut output = String::new();
    output.push_str("{\n  \"root\": ");
    json_string(&mut output, &display_path(&report.root));
    write!(output, ",\n  \"group_by\": ",).unwrap();
    json_string(&mut output, group_by.as_str());
    output.push_str(",\n  \"excluded_directories\": [");
    for (index, directory) in report.excluded_directories.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    ");
        json_string(&mut output, &display_path(directory));
    }
    output.push_str("\n  ]");
    write!(
        output,
        ",\n  \"total_bytes\": {},\n  \"total_files\": {},\n  \"total_directories\": {},\n  \"files\": [",
        report.total_bytes,
        report.files.len(),
        report.directories.len()
    )
    .unwrap();
    for (index, file) in ordered_files(report, group_by).iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    ");
        json_file(&mut output, file);
    }
    output.push_str("\n  ],\n  \"directories\": [");
    for (index, directory) in report.directories.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    ");
        json_string(&mut output, &display_path(directory));
    }
    output.push_str("\n  ],\n  \"incomplete_directories\": [");
    for (index, directory) in report.incomplete_directories.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    ");
        json_string(&mut output, &display_path(directory));
    }
    output.push_str("\n  ],\n  \"dir_sizes\": [");
    for (index, (directory, size)) in report.dir_sizes.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    {\"path\": ");
        json_string(&mut output, &display_path(directory));
        write!(output, ", \"size_bytes\": {size}}}").unwrap();
    }
    output.push_str("\n  ],\n  \"allocated_dir_sizes\": [");
    for (index, (directory, size)) in report.allocated_dir_sizes.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    {\"path\": ");
        json_string(&mut output, &display_path(directory));
        output.push_str(", \"allocated_size_bytes\": ");
        json_optional_u64(&mut output, *size);
        output.push('}');
    }
    output.push_str("\n  ],\n  \"type_stats\": {");
    for (index, (extension, stat)) in report.type_stats.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    ");
        json_string(&mut output, extension);
        write!(
            output,
            ": {{\"files\": {}, \"bytes\": {}}}",
            stat.files, stat.bytes
        )
        .unwrap();
    }
    output.push_str("\n  },\n  \"largest_files\": [");
    for (index, file) in report.largest_files.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    ");
        json_file(&mut output, file);
    }
    output.push_str("\n  ],\n  \"duplicate_groups\": [");
    for (index, group) in report.duplicate_groups.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        json_group(&mut output, group, index + 1);
    }
    output.push_str("\n  ]\n}\n");
    output
}

pub fn json_export(report: &ScanReport, group_by: GroupBy) -> String {
    to_json(report, group_by)
}

/// Save the complete scan report as deterministic JSON.
pub fn save_json_report(
    report: &ScanReport,
    path: impl AsRef<Path>,
    group_by: GroupBy,
) -> io::Result<()> {
    fs::write(path, to_json(report, group_by))
}

/// Format a JSON scan report produced by [`to_json`] for human reading.
pub fn format_saved_json_report(input: &str) -> Result<String, String> {
    let report: serde_json::Value =
        serde_json::from_str(input).map_err(|error| format!("JSON 报告解析失败：{error}"))?;

    let root = json_string_field(&report, "root")?;
    let total_bytes = json_u64_field(&report, "total_bytes")?;
    let total_files = json_u64_field(&report, "total_files")?;
    let total_directories = json_u64_field(&report, "total_directories")?;

    let mut allocated_sizes = HashMap::<String, Option<u64>>::new();
    for directory in json_array_field(&report, "allocated_dir_sizes")? {
        let path = json_string_field(directory, "path")?.to_owned();
        let size = json_field(directory, "allocated_size_bytes")?;
        let size =
            if size.is_null() {
                None
            } else {
                Some(size.as_u64().ok_or_else(|| {
                    "报告字段 allocated_size_bytes 必须是非负整数或 null".to_owned()
                })?)
            };
        allocated_sizes.insert(path, size);
    }

    let mut output = String::new();
    writeln!(output, "扫描报告").unwrap();
    writeln!(output, "根目录：{root}").unwrap();
    if let Some(excluded_directories) = report.get("excluded_directories") {
        let excluded_directories = excluded_directories
            .as_array()
            .ok_or_else(|| "报告字段 excluded_directories 必须是数组".to_owned())?;
        if !excluded_directories.is_empty() {
            writeln!(output, "排除目录：").unwrap();
            for directory in excluded_directories {
                let path = directory
                    .as_str()
                    .ok_or_else(|| "报告字段 excluded_directories 必须包含字符串".to_owned())?;
                writeln!(output, "  {path}").unwrap();
            }
        }
    }
    writeln!(
        output,
        "总计：{total_files} 个文件，{total_directories} 个目录，逻辑占用 {}",
        format_bytes_with_exact(total_bytes)
    )
    .unwrap();

    let incomplete_directories = json_array_field(&report, "incomplete_directories")?;
    if !incomplete_directories.is_empty() {
        writeln!(output, "\n注意：以下目录未能完整扫描，报告结果可能不完整：").unwrap();
        for directory in incomplete_directories {
            let path = directory
                .as_str()
                .ok_or_else(|| "报告字段 incomplete_directories 必须包含字符串".to_owned())?;
            writeln!(output, "  {path}").unwrap();
        }
    }

    writeln!(output, "\n目录占用排行：").unwrap();
    let mut directories = json_array_field(&report, "dir_sizes")?
        .iter()
        .map(|directory| {
            Ok((
                json_string_field(directory, "path")?,
                json_u64_field(directory, "size_bytes")?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    directories.sort_by(|(left_path, left_size), (right_path, right_size)| {
        right_size
            .cmp(left_size)
            .then_with(|| left_path.cmp(right_path))
    });
    if directories.is_empty() {
        writeln!(output, "  （无目录数据）").unwrap();
    }
    for (path, size) in directories {
        write!(output, "  {path}：{}", format_bytes_with_exact(size)).unwrap();
        if let Some(allocated_size) = allocated_sizes.get(path) {
            match allocated_size {
                Some(size) => {
                    write!(output, "；实际分配 {}", format_bytes_with_exact(*size)).unwrap()
                }
                None => output.push_str("；实际分配未知"),
            }
        }
        output.push('\n');
    }

    writeln!(output, "\n文件类型汇总（按占用从高到低）：").unwrap();
    let type_stats = json_field(&report, "type_stats")?
        .as_object()
        .ok_or_else(|| "报告字段 type_stats 必须是对象".to_owned())?;
    let mut type_stats = type_stats
        .iter()
        .map(|(extension, stats)| {
            Ok((
                extension.as_str(),
                json_u64_field(stats, "files")?,
                json_u64_field(stats, "bytes")?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    type_stats.sort_by(
        |(left_extension, _, left_size), (right_extension, _, right_size)| {
            right_size
                .cmp(left_size)
                .then_with(|| left_extension.cmp(right_extension))
        },
    );
    if type_stats.is_empty() {
        writeln!(output, "  （无文件类型数据）").unwrap();
    }
    for (extension, files, bytes) in type_stats {
        writeln!(
            output,
            "  {extension}：{files} 个文件，{}",
            format_bytes_with_exact(bytes)
        )
        .unwrap();
    }

    writeln!(output, "\n大文件排行：").unwrap();
    let largest_files = json_array_field(&report, "largest_files")?;
    if largest_files.is_empty() {
        writeln!(output, "  （无文件）").unwrap();
    }
    for file in largest_files {
        let path = json_string_field(file, "path")?;
        let size = json_u64_field(file, "size_bytes")?;
        writeln!(output, "  {path}：{}", format_bytes_with_exact(size)).unwrap();
    }

    Ok(output)
}

fn json_field<'a>(
    value: &'a serde_json::Value,
    name: &str,
) -> Result<&'a serde_json::Value, String> {
    value
        .as_object()
        .and_then(|object| object.get(name))
        .ok_or_else(|| format!("报告缺少字段 {name}"))
}

fn json_string_field<'a>(value: &'a serde_json::Value, name: &str) -> Result<&'a str, String> {
    json_field(value, name)?
        .as_str()
        .ok_or_else(|| format!("报告字段 {name} 必须是字符串"))
}

fn json_u64_field(value: &serde_json::Value, name: &str) -> Result<u64, String> {
    json_field(value, name)?
        .as_u64()
        .ok_or_else(|| format!("报告字段 {name} 必须是非负整数"))
}

fn json_array_field<'a>(
    value: &'a serde_json::Value,
    name: &str,
) -> Result<&'a [serde_json::Value], String> {
    json_field(value, name)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("报告字段 {name} 必须是数组"))
}

fn format_bytes_with_exact(bytes: u64) -> String {
    format!("{}（{bytes} 字节）", format_bytes(bytes))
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

/// Serialize the complete scan report as a CSV table with one row per record.
pub fn to_csv(report: &ScanReport, group_by: GroupBy) -> String {
    let mut csv = String::from(
        "\u{feff}record_type,root,path,directory,extension,file_count,total_bytes,total_files,total_directories,size_bytes,allocated_size_bytes,modified_unix_seconds,group_by,group_index,duplicate_bytes,reclaimable_bytes,hardlink_relation\r\n",
    );
    let root = display_path(&report.root);
    let group_by_name = group_by.as_str();

    let mut row = CsvRow::new("report", &root, group_by_name);
    row.total_bytes = report.total_bytes.to_string();
    row.total_files = report.files.len().to_string();
    row.total_directories = report.directories.len().to_string();
    push_csv_row(&mut csv, row);

    for directory in &report.excluded_directories {
        let mut row = CsvRow::new("excluded_directory", &root, group_by_name);
        row.path = display_path(directory);
        push_csv_row(&mut csv, row);
    }

    for (directory, size) in &report.dir_sizes {
        let mut row = CsvRow::new("directory", &root, group_by_name);
        row.path = display_path(directory);
        row.size_bytes = size.to_string();
        row.allocated_size_bytes = report
            .allocated_dir_sizes
            .get(directory)
            .copied()
            .flatten()
            .map(|size| size.to_string())
            .unwrap_or_default();
        push_csv_row(&mut csv, row);
    }

    for (extension, stat) in &report.type_stats {
        let mut row = CsvRow::new("type", &root, group_by_name);
        row.extension = extension.clone();
        row.file_count = stat.files.to_string();
        row.size_bytes = stat.bytes.to_string();
        push_csv_row(&mut csv, row);
    }

    for file in &report.largest_files {
        let mut row = CsvRow::new("largest_file", &root, group_by_name);
        row.set_file(file);
        push_csv_row(&mut csv, row);
    }

    let duplicate_groups = report
        .duplicate_groups
        .iter()
        .enumerate()
        .map(|(index, group)| (group, index + 1))
        .collect::<Vec<_>>();
    let mut duplicate_details = HashMap::<&Path, (usize, &DuplicateGroup)>::new();
    for (group, index) in &duplicate_groups {
        let mut row = CsvRow::new("duplicate_group", &root, group_by_name);
        row.group_index = index.to_string();
        row.file_count = group.files.len().to_string();
        row.size_bytes = group.size.to_string();
        row.duplicate_bytes = group.duplicate_bytes.to_string();
        row.reclaimable_bytes = group.reclaimable_bytes.to_string();
        push_csv_row(&mut csv, row);
        for file in &group.files {
            duplicate_details.insert(file.path.as_path(), (*index, *group));
            let mut row = CsvRow::new("duplicate_file", &root, group_by_name);
            row.set_file(file);
            row.group_index = index.to_string();
            row.duplicate_bytes = group.duplicate_bytes.to_string();
            row.reclaimable_bytes = group.reclaimable_bytes.to_string();
            row.hardlink_relation = group
                .identity_for_path(&file.path)
                .map(|identity| identity.relation_label())
                .unwrap_or_default();
            push_csv_row(&mut csv, row);
        }
    }

    for file in ordered_files(report, group_by) {
        let mut row = CsvRow::new("file", &root, group_by_name);
        row.set_file(file);
        if let Some((index, group)) = duplicate_details.get(file.path.as_path()) {
            row.group_index = index.to_string();
            row.duplicate_bytes = group.duplicate_bytes.to_string();
            row.reclaimable_bytes = group.reclaimable_bytes.to_string();
            row.hardlink_relation = group
                .identity_for_path(&file.path)
                .map(|identity| identity.relation_label())
                .unwrap_or_default();
        }
        push_csv_row(&mut csv, row);
    }
    csv
}

pub fn csv_export(report: &ScanReport, group_by: GroupBy) -> String {
    to_csv(report, group_by)
}

#[derive(Default)]
struct CsvRow {
    record_type: String,
    root: String,
    path: String,
    directory: String,
    extension: String,
    file_count: String,
    total_bytes: String,
    total_files: String,
    total_directories: String,
    size_bytes: String,
    allocated_size_bytes: String,
    modified_unix_seconds: String,
    group_by: String,
    group_index: String,
    duplicate_bytes: String,
    reclaimable_bytes: String,
    hardlink_relation: String,
}

impl CsvRow {
    fn new(record_type: &str, root: &str, group_by: &str) -> Self {
        Self {
            record_type: record_type.to_owned(),
            root: root.to_owned(),
            group_by: group_by.to_owned(),
            ..Self::default()
        }
    }

    fn set_file(&mut self, file: &FileEntry) {
        self.path = display_path(&file.path);
        self.directory = display_path(&directory_of(&file.path));
        self.extension = extension_of(&file.path);
        self.size_bytes = file.size.to_string();
        self.allocated_size_bytes = file
            .allocated_size
            .map(|size| size.to_string())
            .unwrap_or_default();
        self.modified_unix_seconds = unix_seconds(file.modified).to_string();
    }
}

fn push_csv_row(csv: &mut String, row: CsvRow) {
    let fields = [
        row.record_type,
        row.root,
        row.path,
        row.directory,
        row.extension,
        row.file_count,
        row.total_bytes,
        row.total_files,
        row.total_directories,
        row.size_bytes,
        row.allocated_size_bytes,
        row.modified_unix_seconds,
        row.group_by,
        row.group_index,
        row.duplicate_bytes,
        row.reclaimable_bytes,
        row.hardlink_relation,
    ];
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            csv.push(',');
        }
        csv_field(csv, field);
    }
    csv.push_str("\r\n");
}

fn json_group(output: &mut String, group: &DuplicateGroup, group_index: usize) {
    write!(
        output,
        "\n    {{\"group_index\": {}, \"size_bytes\": {}, \"file_count\": {}, \"duplicate_bytes\": {}, \"reclaimable_bytes\": {}, \"paths\": [",
        group_index, group.size, group.files.len(), group.duplicate_bytes, group.reclaimable_bytes
    )
    .unwrap();
    for (index, file) in group.files.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        json_string(output, &display_path(&file.path));
    }
    output.push_str("], \"file_identities\": [");
    for (index, identity) in group.file_identities.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n      {\"paths\": [");
        for (path_index, path) in identity.paths.iter().enumerate() {
            if path_index > 0 {
                output.push_str(", ");
            }
            json_string(output, &display_path(path));
        }
        output.push_str("], \"system_links\": ");
        json_optional_u64(output, identity.system_links);
        output.push('}');
    }
    output.push_str("]}");
}

fn json_file(output: &mut String, file: &FileEntry) {
    output.push_str("{\"path\": ");
    json_string(output, &display_path(&file.path));
    output.push_str(", \"directory\": ");
    json_string(output, &display_path(&directory_of(&file.path)));
    output.push_str(", \"extension\": ");
    json_string(output, &extension_of(&file.path));
    write!(
        output,
        ", \"size_bytes\": {} , \"allocated_size_bytes\": ",
        file.size
    )
    .unwrap();
    json_optional_u64(output, file.allocated_size);
    write!(
        output,
        ", \"modified_unix_seconds\": {}}}",
        unix_seconds(file.modified)
    )
    .unwrap();
}

fn json_optional_u64(output: &mut String, value: Option<u64>) {
    match value {
        Some(value) => write!(output, "{value}").unwrap(),
        None => output.push_str("null"),
    }
}

fn json_string(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character <= '\u{1f}' => {
                write!(output, "\\u{:04x}", character as u32).unwrap();
            }
            character => output.push(character),
        }
    }
    output.push('"');
}

fn csv_field(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        if character == '"' {
            output.push_str("\"\"");
        } else {
            output.push(character);
        }
    }
    output.push('"');
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| !extension.is_empty())
        .map(|extension| format!(".{}", extension.to_lowercase()))
        .unwrap_or_else(|| "[无扩展名]".to_owned())
}

fn directory_of(path: &Path) -> PathBuf {
    path.parent().unwrap_or_else(|| Path::new("")).to_path_buf()
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn unix_seconds(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i128::from(duration.as_secs()),
        Err(error) => -i128::from(error.duration().as_secs()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scan, scan_with_exclusions};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "spacehound-scan-report-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn file_views_sort_by_directory_extension_and_size() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("z-dir")).unwrap();
        fs::create_dir_all(temp.0.join("a-dir")).unwrap();
        fs::write(temp.0.join("z-dir/large.TXT"), b"12345").unwrap();
        fs::write(temp.0.join("a-dir/small.bin"), b"1").unwrap();
        fs::write(temp.0.join("a-dir/middle.txt"), b"123").unwrap();

        let report = scan(&temp.0).unwrap();
        let file_names = |files: Vec<&FileEntry>| {
            files
                .into_iter()
                .map(|file| {
                    file.path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(
            file_names(files_by_directory(&report)),
            ["middle.txt", "small.bin", "large.TXT"]
        );
        assert_eq!(
            file_names(files_by_extension(&report)),
            ["small.bin", "middle.txt", "large.TXT"]
        );
        assert_eq!(
            file_names(files_by_size(&report)),
            ["large.TXT", "middle.txt", "small.bin"]
        );
    }

    fn report_with_files(files: Vec<FileEntry>) -> ScanReport {
        let root = PathBuf::from("/scan");
        ScanReport {
            root,
            excluded_directories: Vec::new(),
            total_bytes: files.iter().map(|file| file.size).sum(),
            type_stats: Default::default(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
            directories: Vec::new(),
            incomplete_directories: Vec::new(),
            dir_sizes: Default::default(),
            allocated_dir_sizes: Default::default(),
            files,
        }
    }

    fn test_file(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size: None,
            modified: UNIX_EPOCH,
        }
    }

    #[test]
    fn filter_files_combines_category_extension_directory_and_minimum_size() {
        let report = report_with_files(vec![
            test_file("/scan/media/picture.JPG", 10),
            test_file("/scan/media/sub/picture.jpg", 30),
            test_file("/scan/media/small.jpg", 9),
            test_file("/scan/media/no-extension", 20),
            test_file("/scan/other/picture.JPG", 100),
        ]);

        let matching = filter_files(
            &report,
            &FileFilters {
                file_type: Some(FileCategory::Image),
                extension: Some("JpG".to_owned()),
                directory: Some(PathBuf::from("media/sub")),
                min_size: 10,
                ..FileFilters::default()
            },
        );
        assert_eq!(matching.len(), 1);
        assert_eq!(
            matching[0].path,
            PathBuf::from("/scan/media/sub/picture.jpg")
        );

        let no_extension = filter_files(
            &report,
            &FileFilters {
                extension: Some("[无扩展名]".to_owned()),
                ..FileFilters::default()
            },
        );
        assert_eq!(no_extension.len(), 1);
        assert_eq!(
            no_extension[0].path,
            PathBuf::from("/scan/media/no-extension")
        );
    }

    #[test]
    fn filter_files_matches_path_fragments_case_insensitively() {
        let report = report_with_files(vec![
            test_file("/scan/media/Family-PHOTO.JPG", 10),
            test_file("/scan/media/other.jpg", 20),
        ]);

        let matching = filter_files(
            &report,
            &FileFilters {
                path_contains: Some("family-photo".to_owned()),
                ..FileFilters::default()
            },
        );

        assert_eq!(matching.len(), 1);
        assert_eq!(
            matching[0].path,
            PathBuf::from("/scan/media/Family-PHOTO.JPG")
        );
    }

    #[test]
    fn filtered_files_csv_quotes_paths_and_includes_required_columns() {
        let file = FileEntry {
            path: PathBuf::from("/scan/quoted,\n\"name\".MP4"),
            size: 42,
            allocated_size: None,
            modified: UNIX_EPOCH + std::time::Duration::from_secs(5),
        };
        let csv = filtered_files_csv(&[&file]);

        assert_eq!(
            csv,
            "\u{feff}路径,大小_字节,最后修改时间,文件类型\r\n\"/scan/quoted,\n\"\"name\"\".MP4\",\"42\",\"1970-01-01T00:00:05Z\",\"视频\"\r\n"
        );
    }

    #[test]
    fn exports_escape_paths_and_include_duplicate_details() {
        let temp = TempDir::new();
        let duplicate_a = temp.0.join("quoted,\"name\".txt");
        let duplicate_b = temp.0.join("second.txt");
        fs::write(&duplicate_a, b"same content").unwrap();
        fs::write(&duplicate_b, b"same content").unwrap();

        let report = scan(&temp.0).unwrap();
        let json = json_export(&report, GroupBy::Directory);
        let csv = csv_export(&report, GroupBy::Directory);

        assert!(json.starts_with("{\n  \"root\": "), "{json}");
        assert!(json.contains("quoted,\\\"name\\\".txt"), "{json}");
        assert!(json.contains("\"group_by\": \"directory\""), "{json}");
        assert!(json.contains("\"duplicate_groups\": ["), "{json}");
        assert!(json.contains("\"group_index\": 1"), "{json}");
        assert!(json.contains("\"reclaimable_bytes\""), "{json}");
        assert!(csv.starts_with('\u{feff}'), "{csv}");
        let header = csv
            .strip_prefix('\u{feff}')
            .unwrap()
            .lines()
            .next()
            .unwrap();
        assert_eq!(
            header,
            "record_type,root,path,directory,extension,file_count,total_bytes,total_files,total_directories,size_bytes,allocated_size_bytes,modified_unix_seconds,group_by,group_index,duplicate_bytes,reclaimable_bytes,hardlink_relation"
        );
        assert!(csv.contains("\"duplicate_group\""), "{csv}");
        assert!(csv.contains("\"duplicate_file\""), "{csv}");
        assert!(csv.contains("\"file\""), "{csv}");
        assert!(csv.contains("quoted,\"\"name\"\".txt"), "{csv}");
        assert!(csv.contains("duplicate_bytes"), "{csv}");
        assert!(
            csv.contains("独立文件（本组内未发现其他硬链接路径）"),
            "{csv}"
        );
    }

    #[test]
    fn exports_include_applied_excluded_directories() {
        let temp = TempDir::new();
        let excluded = temp.0.join("excluded");
        fs::create_dir_all(&excluded).unwrap();
        fs::write(excluded.join("hidden.txt"), b"hidden").unwrap();
        fs::write(temp.0.join("visible.txt"), b"visible").unwrap();

        let report = scan_with_exclusions(&temp.0, &[PathBuf::from("excluded")]).unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&to_json(&report, GroupBy::Directory)).unwrap();
        let excluded_directories = json["excluded_directories"].as_array().unwrap();
        assert_eq!(excluded_directories.len(), 1);
        assert_eq!(excluded_directories[0], excluded.display().to_string());

        let csv = to_csv(&report, GroupBy::Directory);
        assert!(csv.contains("\"excluded_directory\""), "{csv}");
        assert!(
            csv.contains(&format!("\"{}\"", excluded.display())),
            "{csv}"
        );
    }

    #[test]
    fn saved_json_formats_report_summary_in_chinese() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("nested")).unwrap();
        fs::write(temp.0.join("nested/large.txt"), b"12345").unwrap();
        fs::write(temp.0.join("README"), b"12").unwrap();

        let report = scan(&temp.0).unwrap();
        let json_path = temp.0.join("report.json");
        save_json_report(&report, &json_path, GroupBy::Size).unwrap();
        let saved = fs::read_to_string(json_path).unwrap();
        assert_eq!(saved, to_json(&report, GroupBy::Size));

        let formatted = format_saved_json_report(&saved).unwrap();
        assert!(formatted.contains(&format!("根目录：{}", temp.0.display())));
        assert!(!formatted.contains("排除目录："));
        assert!(formatted.contains("总计：2 个文件"));
        assert!(formatted.contains("目录占用排行："));
        assert!(formatted.contains("文件类型汇总（按占用从高到低）："));
        assert!(formatted.contains("[无扩展名]：1 个文件"));
        assert!(formatted.contains("大文件排行："));
        assert!(formatted.contains("nested/large.txt：5 B（5 字节）"));
        assert!(format_saved_json_report("not json").is_err());
    }

    #[test]
    fn saved_json_sorts_directory_and_type_summaries_by_size() {
        let temp = TempDir::new();
        let smaller_directory = temp.0.join("a-small");
        let larger_directory = temp.0.join("z-large");
        fs::create_dir_all(&smaller_directory).unwrap();
        fs::create_dir_all(&larger_directory).unwrap();
        fs::write(smaller_directory.join("small.a"), b"1").unwrap();
        fs::write(larger_directory.join("large.z"), b"123456789").unwrap();

        let report = scan(&temp.0).unwrap();
        let formatted = format_saved_json_report(&to_json(&report, GroupBy::Size)).unwrap();
        let larger_directory_position = formatted.find("z-large").unwrap();
        let smaller_directory_position = formatted.find("a-small").unwrap();
        let larger_type_position = formatted.find(".z：1 个文件，9 B").unwrap();
        let smaller_type_position = formatted.find(".a：1 个文件，1 B").unwrap();

        assert!(larger_directory_position < smaller_directory_position);
        assert!(larger_type_position < smaller_type_position);
    }

    #[test]
    fn saved_json_warns_about_incomplete_directories() {
        let temp = TempDir::new();
        fs::write(temp.0.join("file.txt"), b"contents").unwrap();

        let report = scan(&temp.0).unwrap();
        let incomplete_directory = temp.0.join("unreadable");
        let mut json: serde_json::Value =
            serde_json::from_str(&to_json(&report, GroupBy::Size)).unwrap();
        json["incomplete_directories"] = serde_json::json!([incomplete_directory]);

        let formatted = format_saved_json_report(&json.to_string()).unwrap();
        assert!(formatted.contains("注意：以下目录未能完整扫描，报告结果可能不完整："));
        assert!(formatted.contains(&incomplete_directory.display().to_string()));
    }
}
