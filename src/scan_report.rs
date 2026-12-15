use crate::{DuplicateGroup, FileEntry, ScanReport};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupBy {
    Directory,
    Extension,
    Size,
}

pub type FileSortOrder = GroupBy;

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
    use crate::scan;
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
}
