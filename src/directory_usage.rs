use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::{FileEntry, ScanReport};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortBy {
    Size,
    Path,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryUsage {
    pub path: PathBuf,
    pub depth: usize,
    pub files: u64,
    pub bytes: u64,
}

/// Build a depth-limited directory tree, sorting sibling directories by size or path.
pub fn summarize(report: &ScanReport, max_depth: usize, sort_by: SortBy) -> Vec<DirectoryUsage> {
    let mut children = HashMap::<PathBuf, Vec<PathBuf>>::new();
    let file_counts = directory_file_counts(report);
    for directory in &report.directories {
        children.entry(directory.clone()).or_default();
        if directory != &report.root {
            if let Some(parent) = directory.parent() {
                children
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(directory.clone());
            }
        }
    }

    for directories in children.values_mut() {
        directories.sort_by(|left, right| {
            let left_size = report.dir_sizes.get(left).copied().unwrap_or_default();
            let right_size = report.dir_sizes.get(right).copied().unwrap_or_default();
            match sort_by {
                SortBy::Size => right_size.cmp(&left_size).then_with(|| left.cmp(right)),
                SortBy::Path => left.cmp(right),
            }
        });
    }

    let mut rows = Vec::new();
    let mut pending = vec![(report.root.clone(), 0_usize)];
    while let Some((path, depth)) = pending.pop() {
        rows.push(DirectoryUsage {
            bytes: report.dir_sizes.get(&path).copied().unwrap_or_default(),
            files: file_counts.get(&path).copied().unwrap_or_default(),
            path: path.clone(),
            depth,
        });
        if depth < max_depth {
            if let Some(directories) = children.get(&path) {
                pending.extend(
                    directories
                        .iter()
                        .rev()
                        .map(|directory| (directory.clone(), depth + 1)),
                );
            }
        }
    }
    rows
}

/// Rank directories by cumulative logical size and return at most `limit` rows.
///
/// A directory's size is read directly from `report.dir_sizes`, where scanner
/// results already include all files below that directory. This keeps parent
/// rows cumulative when both a parent and one of its children are returned.
/// Known zero-byte directories are retained in the ranking, and a zero limit
/// intentionally produces no rows.
pub fn rank(report: &ScanReport, limit: usize) -> Vec<DirectoryUsage> {
    if limit == 0 {
        return Vec::new();
    }

    let file_counts = directory_file_counts(report);
    let mut paths = BTreeSet::new();
    paths.extend(
        report
            .directories
            .iter()
            .filter(|path| path.starts_with(&report.root))
            .cloned(),
    );
    paths.extend(
        report
            .dir_sizes
            .keys()
            .filter(|path| path.starts_with(&report.root))
            .cloned(),
    );

    let mut rows: Vec<_> = paths
        .into_iter()
        .map(|path| DirectoryUsage {
            depth: directory_depth(&report.root, &path),
            files: file_counts.get(&path).copied().unwrap_or_default(),
            bytes: report.dir_sizes.get(&path).copied().unwrap_or_default(),
            path,
        })
        .collect();
    rows.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.path.cmp(&right.path))
    });
    rows.truncate(limit);
    rows
}

/// Rank scanned files by logical size and return at most `limit` entries.
///
/// This uses the complete `report.files` inventory rather than the scanner's
/// precomputed `report.largest_files` preview, which is capped independently.
/// Equal-sized files are ordered by path, and a zero limit returns no entries.
pub fn rank_files(report: &ScanReport, limit: usize) -> Vec<&FileEntry> {
    if limit == 0 {
        return Vec::new();
    }

    let mut files = report.files.iter().collect::<Vec<_>>();
    files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    files.truncate(limit);
    files
}

fn directory_file_counts(report: &ScanReport) -> HashMap<PathBuf, u64> {
    let mut file_counts = HashMap::<PathBuf, u64>::new();
    for directory in &report.directories {
        file_counts.entry(directory.clone()).or_default();
    }

    for file in &report.files {
        let mut directory = file.path.parent();
        while let Some(path) = directory {
            if !path.starts_with(&report.root) {
                break;
            }
            let count = file_counts.entry(path.to_path_buf()).or_default();
            *count = count.saturating_add(1);
            if path == report.root {
                break;
            }
            directory = path.parent();
        }
    }
    file_counts
}

fn directory_depth(root: &Path, path: &Path) -> usize {
    path.strip_prefix(root)
        .map(|relative| relative.components().count())
        .unwrap_or_default()
}

/// Export a directory tree as a UTF-8 BOM CSV for spreadsheet applications.
pub fn to_csv(_scan_root: &Path, rows: &[DirectoryUsage]) -> String {
    let mut csv = String::from("\u{feff}路径,层级,文件数,总大小_字节\r\n");
    for row in rows {
        push_csv_row(
            &mut csv,
            &[
                row.path.display().to_string(),
                row.depth.to_string(),
                row.files.to_string(),
                row.bytes.to_string(),
            ],
        );
    }
    csv
}

/// Export a directory tree as a Chinese Markdown table.
pub fn to_markdown(scan_root: &Path, rows: &[DirectoryUsage]) -> String {
    let mut markdown = format!(
        "# 目录占用报告\n\n扫描范围：{}\n\n| 路径 | 层级 | 文件数 | 总大小（字节） |\n| --- | ---: | ---: | ---: |\n",
        markdown_cell(&scan_root.display().to_string())
    );
    for row in rows {
        markdown.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            markdown_cell(&row.path.display().to_string()),
            row.depth,
            row.files,
            row.bytes
        ));
    }
    markdown
}

fn push_csv_row(csv: &mut String, columns: &[String]) {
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

fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::SystemTime;

    use crate::{FileEntry, ScanReport};

    use super::{rank, rank_files, summarize, to_csv, to_markdown, DirectoryUsage, SortBy};

    fn report() -> ScanReport {
        let root = PathBuf::from("/scan");
        let alpha = root.join("alpha");
        let deep = alpha.join("deep");
        let beta = root.join("beta");
        let file = |path: PathBuf, size| FileEntry {
            path,
            size,
            allocated_size: None,
            modified: SystemTime::UNIX_EPOCH,
        };
        ScanReport {
            root: root.clone(),
            excluded_directories: Vec::new(),
            files: vec![
                file(root.join("root.txt"), 3),
                file(alpha.join("a.txt"), 4),
                file(deep.join("d.txt"), 8),
                file(beta.join("b.txt"), 2),
            ],
            directories: vec![root.clone(), alpha.clone(), deep.clone(), beta.clone()],
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::from([
                (root.clone(), 17),
                (alpha.clone(), 12),
                (deep.clone(), 8),
                (beta.clone(), 2),
            ]),
            allocated_dir_sizes: BTreeMap::new(),
            total_bytes: 17,
            type_stats: BTreeMap::new(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
        }
    }

    use std::path::{Path, PathBuf};

    #[test]
    fn summarizes_file_counts_depth_and_sibling_order() {
        let fixture = report();
        let rows = summarize(&fixture, 1, SortBy::Size);
        assert_eq!(
            rows,
            vec![
                DirectoryUsage {
                    path: fixture.root.clone(),
                    depth: 0,
                    files: 4,
                    bytes: 17,
                },
                DirectoryUsage {
                    path: fixture.root.join("alpha"),
                    depth: 1,
                    files: 2,
                    bytes: 12,
                },
                DirectoryUsage {
                    path: fixture.root.join("beta"),
                    depth: 1,
                    files: 1,
                    bytes: 2,
                },
            ]
        );
        assert_eq!(
            summarize(&fixture, 0, SortBy::Path)
                .iter()
                .map(|row| row.path.clone())
                .collect::<Vec<_>>(),
            vec![fixture.root]
        );
        assert_eq!(
            summarize(&report(), 2, SortBy::Path)
                .iter()
                .map(|row| row.path.clone())
                .collect::<Vec<_>>(),
            vec![
                PathBuf::from("/scan"),
                PathBuf::from("/scan/alpha"),
                PathBuf::from("/scan/alpha/deep"),
                PathBuf::from("/scan/beta"),
            ]
        );
    }

    #[test]
    fn ranks_cumulative_directories_and_honors_limit() {
        let fixture = report();
        assert_eq!(
            rank(&fixture, 2),
            vec![
                DirectoryUsage {
                    path: fixture.root.clone(),
                    depth: 0,
                    files: 4,
                    bytes: 17,
                },
                DirectoryUsage {
                    path: fixture.root.join("alpha"),
                    depth: 1,
                    files: 2,
                    bytes: 12,
                },
            ]
        );
        assert!(rank(&fixture, 0).is_empty());
    }

    #[test]
    fn ranks_empty_directories_and_ties_by_path() {
        let mut fixture = report();
        let empty = fixture.root.join("empty");
        let delta = fixture.root.join("delta");
        let gamma = fixture.root.join("gamma");
        fixture
            .directories
            .extend([empty.clone(), delta.clone(), gamma.clone()]);
        fixture
            .dir_sizes
            .extend([(empty.clone(), 0), (delta.clone(), 2), (gamma.clone(), 2)]);

        let rows = rank(&fixture, 10);
        assert_eq!(
            rows.iter().map(|row| row.path.clone()).collect::<Vec<_>>(),
            vec![
                fixture.root.clone(),
                fixture.root.join("alpha"),
                fixture.root.join("alpha/deep"),
                fixture.root.join("beta"),
                delta,
                gamma,
                empty.clone(),
            ]
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.path == empty)
                .map(|row| (row.files, row.bytes, row.depth)),
            Some((0, 0, 1))
        );
    }

    #[test]
    fn ranking_without_directory_metadata_has_no_rows() {
        let mut fixture = report();
        fixture.files.clear();
        fixture.directories.clear();
        fixture.dir_sizes.clear();

        assert!(rank(&fixture, 10).is_empty());
        assert_eq!(
            summarize(&fixture, 1, SortBy::Size),
            vec![DirectoryUsage {
                path: fixture.root,
                depth: 0,
                files: 0,
                bytes: 0,
            }]
        );
    }

    #[test]
    fn ranks_files_by_size_then_path_and_honors_limit() {
        let fixture = report();
        assert_eq!(
            rank_files(&fixture, 3)
                .iter()
                .map(|file| (file.path.as_path(), file.size))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/alpha/deep/d.txt"), 8),
                (Path::new("/scan/alpha/a.txt"), 4),
                (Path::new("/scan/root.txt"), 3),
            ]
        );
        assert!(rank_files(&fixture, 0).is_empty());

        let mut fixture = fixture;
        fixture.files.push(FileEntry {
            path: PathBuf::from("/scan/another-root.txt"),
            size: 3,
            allocated_size: None,
            modified: SystemTime::UNIX_EPOCH,
        });
        assert_eq!(
            rank_files(&fixture, 2)
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                Path::new("/scan/alpha/deep/d.txt"),
                Path::new("/scan/alpha/a.txt")
            ]
        );
        assert_eq!(
            rank_files(&fixture, 10)
                .iter()
                .filter(|file| file.size == 3)
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                Path::new("/scan/another-root.txt"),
                Path::new("/scan/root.txt")
            ]
        );
    }

    #[test]
    fn exports_chinese_csv_and_markdown_with_escaped_paths() {
        let row = DirectoryUsage {
            path: PathBuf::from("/scan/视频,\"一\""),
            depth: 1,
            files: 2,
            bytes: 42,
        };
        assert_eq!(
            to_csv(Path::new("/scan"), std::slice::from_ref(&row)),
            "\u{feff}路径,层级,文件数,总大小_字节\r\n\"/scan/视频,\"\"一\"\"\",1,2,42\r\n"
        );
        assert!(
            to_markdown(Path::new("/scan"), &[row]).contains("| /scan/视频,\"一\" | 1 | 2 | 42 |")
        );
    }
}
