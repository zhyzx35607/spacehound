use std::path::{Path, PathBuf};

use crate::{filetype_map, FileEntry, ScanReport};

/// Filters for the files already collected by a scan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Filters {
    pub min_size: u64,
    pub directory: Option<PathBuf>,
    pub file_type: Option<String>,
}

/// Return matching files ordered from largest to smallest, then by path.
pub fn filter_files(report: &ScanReport, filters: &Filters) -> Vec<FileEntry> {
    let directory = filters.directory.as_ref().map(|path| {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            report.root.join(path)
        };
        std::fs::canonicalize(&path).unwrap_or(path)
    });
    let wanted_type = filters.file_type.as_deref().map(normalize_file_type);

    let mut files = report
        .files
        .iter()
        .filter(|file| file.size >= filters.min_size)
        .filter(|file| {
            directory
                .as_ref()
                .map(|directory| file.path.starts_with(directory))
                .unwrap_or(true)
        })
        .filter(|file| {
            wanted_type
                .as_deref()
                .map(|wanted| file_type(&file.path) == wanted)
                .unwrap_or(true)
        })
        .cloned()
        .collect::<Vec<_>>();
    files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    files
}

/// Return the normalized extension used by the file type summary.
pub fn file_type(path: &Path) -> String {
    filetype_map::extension_for_path(path)
}

/// Build a CSV inventory for manual review. This function never removes files.
pub fn cleaning_manifest(files: &[FileEntry]) -> String {
    let mut csv = String::from("\u{feff}文件路径,大小_字节,文件类型\r\n");
    for file in files {
        csv.push_str(&format!(
            "{},{},{}\r\n",
            csv_field(&file.path.display().to_string()),
            file.size,
            csv_field(&file_type(&file.path))
        ));
    }
    csv
}

fn normalize_file_type(file_type: &str) -> String {
    let file_type = file_type.trim();
    if file_type.eq_ignore_ascii_case(filetype_map::NO_EXTENSION) {
        filetype_map::NO_EXTENSION.to_owned()
    } else {
        format!(".{}", file_type.trim_start_matches('.').to_lowercase())
    }
}

fn csv_field(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
