use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use crate::filetype_map::{self, ExtensionStat, FileCategory};
use crate::ScanReport;

#[derive(Clone, Debug, PartialEq)]
pub struct CategoryUsage {
    pub category: FileCategory,
    pub files: u64,
    pub bytes: u64,
    /// This category's share of the selected file bytes, in percent.
    pub percent: f64,
    pub extensions: Vec<ExtensionStat>,
    pub directories: Vec<DirectoryUsage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DirectoryUsage {
    /// The direct child directory, or the scan root for files directly in it.
    pub path: PathBuf,
    pub name: String,
    pub files: u64,
    pub bytes: u64,
    /// This directory bucket's share of its category's bytes, in percent.
    pub percent: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionUsage {
    pub extension: String,
    pub files: u64,
    pub bytes: u64,
    /// This extension's share of the selected file bytes, in percent.
    pub percent: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionReport {
    pub summary: ExtensionUsage,
    /// Matching files, ordered by logical size descending and then full path.
    pub files: Vec<crate::FileEntry>,
}

/// Summarize selected files by normalized extension, largest first.
pub fn summarize_extensions(files: &[crate::FileEntry]) -> Vec<ExtensionUsage> {
    let total_bytes = files
        .iter()
        .fold(0_u64, |total, file| total.saturating_add(file.size));
    let mut totals = BTreeMap::<String, (u64, u64)>::new();
    for file in files {
        let entry = totals
            .entry(filetype_map::extension_for_path(&file.path))
            .or_default();
        entry.0 = entry.0.saturating_add(1);
        entry.1 = entry.1.saturating_add(file.size);
    }
    let mut usages = totals
        .into_iter()
        .map(|(extension, (files, bytes))| ExtensionUsage {
            extension,
            files,
            bytes,
            percent: share(bytes, total_bytes),
        })
        .collect::<Vec<_>>();
    usages.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.extension.cmp(&right.extension))
    });
    usages
}

/// Summarize selected extensions together with their complete matching files.
/// Group totals and percentages use the same selected files as
/// [`summarize_extensions`].
pub fn summarize_extension_files(files: &[crate::FileEntry]) -> Vec<ExtensionReport> {
    let mut files_by_extension = BTreeMap::<String, Vec<crate::FileEntry>>::new();
    for file in files {
        files_by_extension
            .entry(filetype_map::extension_for_path(&file.path))
            .or_default()
            .push(file.clone());
    }

    summarize_extensions(files)
        .into_iter()
        .map(|summary| {
            let mut files = files_by_extension
                .remove(&summary.extension)
                .unwrap_or_default();
            files.sort_by(|left, right| {
                right
                    .size
                    .cmp(&left.size)
                    .then_with(|| left.path.cmp(&right.path))
            });
            ExtensionReport { summary, files }
        })
        .collect()
}

/// Export an extension summary as a UTF-8 BOM CSV.
pub fn extensions_to_csv(scan_root: &Path, usages: &[ExtensionUsage]) -> String {
    let mut csv = String::from("\u{feff}扫描范围,扩展名,文件数,占用字节,占比\r\n");
    let root = scan_root.display().to_string();
    for usage in usages {
        push_csv_row(
            &mut csv,
            &[
                root.clone(),
                usage.extension.clone(),
                usage.files.to_string(),
                usage.bytes.to_string(),
                format_percent(usage.percent),
            ],
        );
    }
    csv
}

/// Export extension summaries and their matching files as a UTF-8 BOM CSV.
/// Percentages retain the summaries' selected-file denominator when callers
/// filter the supplied groups.
pub fn extension_files_to_csv(scan_root: &Path, reports: &[ExtensionReport]) -> String {
    let mut csv = String::from("\u{feff}统计行,扫描范围,扩展名,文件数,占用字节,占比,文件路径\r\n");
    let root = scan_root.display().to_string();
    for report in reports {
        let summary = &report.summary;
        push_csv_row(
            &mut csv,
            &[
                "汇总".to_owned(),
                root.clone(),
                summary.extension.clone(),
                summary.files.to_string(),
                summary.bytes.to_string(),
                format_percent(summary.percent),
                String::new(),
            ],
        );
        for file in &report.files {
            let percent = share(file.size, summary.bytes) * summary.percent / 100.0;
            push_csv_row(
                &mut csv,
                &[
                    "文件".to_owned(),
                    root.clone(),
                    summary.extension.clone(),
                    "1".to_owned(),
                    file.size.to_string(),
                    format_percent(percent),
                    file.path.display().to_string(),
                ],
            );
        }
    }
    csv
}

#[derive(Default)]
struct DirectoryTotal {
    name: String,
    files: u64,
    bytes: u64,
}

/// Summarize the file categories and their non-overlapping top-level directory
/// distribution from an existing scan report.
pub fn summarize(report: &ScanReport) -> Vec<CategoryUsage> {
    summarize_files(report, &report.files)
}

/// Summarize categories and directory buckets for a selected subset of files.
pub fn summarize_files(report: &ScanReport, files: &[crate::FileEntry]) -> Vec<CategoryUsage> {
    let categories = filetype_map::summarize(files);
    let mut category_by_extension = BTreeMap::<String, FileCategory>::new();
    for category in &categories {
        for extension in &category.extensions {
            category_by_extension.insert(extension.extension.clone(), category.category);
        }
    }

    let mut directory_totals = BTreeMap::<FileCategory, BTreeMap<PathBuf, DirectoryTotal>>::new();
    for file in files {
        let extension = filetype_map::extension_for_path(&file.path);
        let Some(category) = category_by_extension.get(&extension).copied() else {
            continue;
        };
        let (path, name) = directory_bucket(report, &file.path);
        let total = directory_totals
            .entry(category)
            .or_default()
            .entry(path)
            .or_insert_with(|| DirectoryTotal {
                name,
                ..DirectoryTotal::default()
            });
        total.files = total.files.saturating_add(1);
        total.bytes = total.bytes.saturating_add(file.size);
    }

    categories
        .into_iter()
        .map(|category| {
            let mut directories = directory_totals
                .remove(&category.category)
                .unwrap_or_default()
                .into_iter()
                .map(|(path, total)| DirectoryUsage {
                    path,
                    name: total.name,
                    files: total.files,
                    bytes: total.bytes,
                    percent: share(total.bytes, category.bytes),
                })
                .collect::<Vec<_>>();
            directories.sort_by(|left, right| {
                right
                    .bytes
                    .cmp(&left.bytes)
                    .then_with(|| left.path.cmp(&right.path))
            });

            CategoryUsage {
                category: category.category,
                files: category.files,
                bytes: category.bytes,
                percent: category.percent,
                extensions: category.extensions,
                directories,
            }
        })
        .collect()
}

/// Export category totals, extensions, and top-level directory buckets as CSV.
pub fn to_csv(report: &ScanReport) -> String {
    let categories = summarize(report);
    let total_bytes = report
        .files
        .iter()
        .fold(0_u64, |total, file| total.saturating_add(file.size));
    let mut csv = String::from(
        "\u{feff}统计行,类型,扩展名,目录,文件数,占用字节,占全部空间比例,占类型空间比例\r\n",
    );

    for category in categories {
        push_csv_row(
            &mut csv,
            &[
                "类型总计".to_owned(),
                category.category.label().to_owned(),
                String::new(),
                String::new(),
                category.files.to_string(),
                category.bytes.to_string(),
                format_percent(category.percent),
                format_percent(share(category.bytes, category.bytes)),
            ],
        );

        for extension in category.extensions {
            push_csv_row(
                &mut csv,
                &[
                    "扩展名".to_owned(),
                    category.category.label().to_owned(),
                    extension.extension,
                    String::new(),
                    extension.files.to_string(),
                    extension.bytes.to_string(),
                    format_percent(share(extension.bytes, total_bytes)),
                    format_percent(share(extension.bytes, category.bytes)),
                ],
            );
        }

        for directory in category.directories {
            push_csv_row(
                &mut csv,
                &[
                    "目录分布".to_owned(),
                    category.category.label().to_owned(),
                    String::new(),
                    directory.name,
                    directory.files.to_string(),
                    directory.bytes.to_string(),
                    format_percent(share(directory.bytes, total_bytes)),
                    format_percent(directory.percent),
                ],
            );
        }
    }

    csv
}

fn directory_bucket(report: &ScanReport, file_path: &std::path::Path) -> (PathBuf, String) {
    if let Ok(relative) = file_path.strip_prefix(&report.root) {
        if let Some(Component::Normal(first)) = relative.components().next() {
            let path = report.root.join(first);
            if report.directories.contains(&path) {
                let name = first.to_string_lossy().into_owned();
                return (path, name);
            }
        }
    }

    (report.root.clone(), "根目录直属文件".to_owned())
}

fn share(bytes: u64, total_bytes: u64) -> f64 {
    if total_bytes == 0 {
        0.0
    } else {
        bytes as f64 * 100.0 / total_bytes as f64
    }
}

fn format_percent(percent: f64) -> String {
    format!("{percent:.2}%")
}

fn push_csv_row(csv: &mut String, fields: &[String]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            csv.push(',');
        }
        csv.push_str(&escape_csv(field));
    }
    csv.push_str("\r\n");
}

fn escape_csv(value: &str) -> String {
    if value
        .chars()
        .any(|character| matches!(character, ',' | '"' | '\r' | '\n'))
    {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extension_files_to_csv, extensions_to_csv, summarize, summarize_extension_files,
        summarize_extensions, to_csv, ExtensionUsage,
    };
    use crate::{filetype_map::FileCategory, FileEntry, ScanReport};
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "spacehound-filetype-usage-{}-{id}",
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

    fn file(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size: None,
            modified: std::time::UNIX_EPOCH,
        }
    }

    fn report() -> ScanReport {
        let root = PathBuf::from("/scan");
        let files = [
            ("/scan/片段.MP4", 3),
            ("/scan/视频/电影/长片.mKv", 11),
            ("/scan/视频/短片.mp4", 7),
            ("/scan/照片/旅行.JPG", 5),
        ]
        .into_iter()
        .map(|(path, size)| FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size: None,
            modified: std::time::UNIX_EPOCH,
        })
        .collect::<Vec<_>>();
        let directories = vec![root.clone(), root.join("视频"), root.join("照片")];
        ScanReport {
            root,
            excluded_directories: Vec::new(),
            files,
            directories,
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::new(),
            allocated_dir_sizes: BTreeMap::new(),
            total_bytes: 26,
            type_stats: BTreeMap::new(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
        }
    }

    #[test]
    fn groups_nested_files_into_non_overlapping_directories_and_keeps_root_files_separate() {
        let report = report();
        let categories = summarize(&report);
        let video = categories
            .iter()
            .find(|category| category.category == FileCategory::Video)
            .unwrap();

        assert_eq!((video.files, video.bytes), (3, 21));
        assert_eq!(
            video
                .directories
                .iter()
                .map(|directory| (directory.name.as_str(), directory.files, directory.bytes))
                .collect::<Vec<_>>(),
            vec![("视频", 2, 18), ("根目录直属文件", 1, 3)]
        );
        assert_eq!(
            video
                .directories
                .iter()
                .map(|directory| directory.bytes)
                .sum::<u64>(),
            video.bytes
        );
        assert!((video.directories[0].percent - 18.0 * 100.0 / 21.0).abs() < 0.001);
        assert!((video.directories[1].percent - 3.0 * 100.0 / 21.0).abs() < 0.001);
        assert_eq!(
            categories
                .iter()
                .map(|category| category.bytes)
                .sum::<u64>(),
            report.total_bytes
        );
    }

    #[test]
    fn csv_has_bom_crlf_all_three_row_kinds_and_escapes_fields() {
        let mut report = report();
        let path = report.root.join("a,\"b");
        report.directories.push(path.clone());
        report.files.push(FileEntry {
            path: path.join("照片.JPG"),
            size: 2,
            allocated_size: None,
            modified: std::time::UNIX_EPOCH,
        });
        let csv = to_csv(&report);

        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains("类型总计,图片,,"));
        assert!(csv.contains("扩展名,图片,.jpg,"));
        assert!(csv.contains("目录分布,图片,,\"a,\"\"b\""));
        assert!(csv.contains("目录分布,图片,,\"a,\"\"b\",1,2,7.14%,28.57%"));
        assert!(csv.ends_with("\r\n"));
        assert!(!csv.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn summarizes_normalized_extensions_by_bytes_with_counts_and_shares() {
        let files = [
            file("/scan/PHOTO.JPG", 30),
            file("/scan/other.jpg", 10),
            file("/scan/archive.TAR.GZ", 30),
            file("/scan/README", 20),
            file("/scan/subtitle.SRT", 10),
        ];
        let usages = summarize_extensions(&files);

        assert_eq!(
            usages
                .iter()
                .map(|usage| (
                    usage.extension.as_str(),
                    usage.files,
                    usage.bytes,
                    usage.percent
                ))
                .collect::<Vec<_>>(),
            vec![
                (".jpg", 2, 40, 40.0),
                (".tar.gz", 1, 30, 30.0),
                ("[无扩展名]", 1, 20, 20.0),
                (".srt", 1, 10, 10.0),
            ]
        );
        assert_eq!(usages.iter().map(|usage| usage.files).sum::<u64>(), 5);
        assert_eq!(usages.iter().map(|usage| usage.bytes).sum::<u64>(), 100);
        assert_eq!(usages.iter().map(|usage| usage.percent).sum::<f64>(), 100.0);
    }

    #[test]
    fn extension_csv_includes_scan_root_and_escapes_fields() {
        let root = PathBuf::from("/scan/quoted,\"root");
        let usages = [ExtensionUsage {
            extension: ".odd,\n\"ext".to_owned(),
            files: 2,
            bytes: 12,
            percent: 50.0,
        }];

        assert_eq!(
            extensions_to_csv(&root, &usages),
            "\u{feff}扫描范围,扩展名,文件数,占用字节,占比\r\n\"/scan/quoted,\"\"root\",\".odd,\n\"\"ext\",2,12,50.00%\r\n"
        );
    }

    #[test]
    fn extension_reports_keep_real_file_paths_sizes_and_deterministic_order() {
        let temp = TempDir::new();
        let nested = temp.0.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(temp.0.join("clip.MP4"), vec![b'v'; 4]).unwrap();
        fs::write(nested.join("movie.mp4"), vec![b'm'; 7]).unwrap();
        fs::write(nested.join("archive.TAR.GZ"), vec![b'a'; 9]).unwrap();
        fs::write(temp.0.join("README"), []).unwrap();

        let report = crate::scan(&temp.0).unwrap();
        let root = &report.root;
        let reports = summarize_extension_files(&report.files);

        assert_eq!(
            reports
                .iter()
                .map(|report| (
                    report.summary.extension.as_str(),
                    report.summary.files,
                    report.summary.bytes
                ))
                .collect::<Vec<_>>(),
            vec![(".mp4", 2, 11), (".tar.gz", 1, 9), ("[无扩展名]", 1, 0),]
        );
        let mp4 = &reports[0];
        assert_eq!(
            mp4.files
                .iter()
                .map(|file| (file.path.clone(), file.size))
                .collect::<Vec<_>>(),
            vec![
                (root.join("nested/movie.mp4"), 7),
                (root.join("clip.MP4"), 4),
            ]
        );

        let csv = extension_files_to_csv(root, &reports);
        assert!(csv.starts_with("\u{feff}统计行,扫描范围,扩展名,文件数,占用字节,占比,文件路径\r\n"));
        assert!(csv.contains(&format!("汇总,{},.mp4,2,11,55.00%,\r\n", root.display())));
        assert!(csv.contains(",.mp4,2,11,55.00%,\r\n"));
        assert!(csv.contains(&format!(
            "文件,{},.mp4,1,7,35.00%,{}\r\n",
            root.display(),
            root.join("nested/movie.mp4").display()
        )));
        assert!(csv.contains(&format!(
            "文件,{},[无扩展名],1,0,0.00%,{}\r\n",
            root.display(),
            root.join("README").display()
        )));
        assert!(csv.ends_with("\r\n"));
    }
}
