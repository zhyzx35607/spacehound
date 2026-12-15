use crate::snapshots::Snapshot;
use crate::FileEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryChange {
    pub path: PathBuf,
    /// Based on whether the directory exists in each snapshot.
    pub status: &'static str,
    pub previous_size: u64,
    pub current_size: u64,
    pub delta: i128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileSizeChange {
    pub path: PathBuf,
    pub previous_size: u64,
    pub current_size: u64,
    pub delta: i128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileChange {
    pub path: PathBuf,
    pub previous_size: Option<u64>,
    pub current_size: Option<u64>,
    pub delta: i128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntryChange {
    pub path: PathBuf,
    pub kind: &'static str,
    pub status: &'static str,
    pub previous_size: Option<u64>,
    pub current_size: Option<u64>,
    pub delta: i128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrowthReport {
    pub root: PathBuf,
    pub old_total_bytes: u64,
    pub current_total_bytes: u64,
    pub total_delta: i128,
    pub directories: Vec<DirectoryChange>,
    /// Added files, retained for callers using the original report API.
    pub new_files: Vec<FileEntry>,
    pub added_files: Vec<FileEntry>,
    pub removed_files: Vec<FileEntry>,
    pub resized_files: Vec<FileSizeChange>,
    pub file_changes: Vec<FileChange>,
    /// Paths that were incompletely scanned in either snapshot.
    pub incomplete_directories: Vec<PathBuf>,
}

/// Compares snapshots of the same scan root, excluding uncertain differences
/// beneath incomplete directories and directory totals affected by them.
pub fn compare(old: &Snapshot, new: &Snapshot) -> io::Result<GrowthReport> {
    if old.root != new.root {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "两个快照的扫描路径不同，无法比较",
        ));
    }

    let old_files = file_sizes(old)?;
    let new_files = file_sizes(new)?;
    let uncertain = old
        .incomplete_directories
        .iter()
        .chain(&new.incomplete_directories)
        .cloned()
        .collect::<BTreeSet<_>>();
    let old_total_bytes = old_files
        .iter()
        .filter(|(path, _)| !path_is_uncertain(path, &uncertain))
        .map(|(_, size)| *size)
        .fold(0_u64, u64::saturating_add);
    let current_total_bytes = new_files
        .iter()
        .filter(|(path, _)| !path_is_uncertain(path, &uncertain))
        .map(|(_, size)| *size)
        .fold(0_u64, u64::saturating_add);
    let total_delta = i128::from(current_total_bytes) - i128::from(old_total_bytes);

    let previous_sizes = directory_sizes(&old.root, &old_files, &old.directories)?;
    let current_sizes = directory_sizes(&new.root, &new_files, &new.directories)?;
    let mut directories = previous_sizes
        .keys()
        .chain(current_sizes.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| !directory_is_affected(path, &uncertain))
        .filter_map(|path| {
            let previous_size = previous_sizes.get(&path).copied();
            let current_size = current_sizes.get(&path).copied();
            let status = match (previous_size, current_size) {
                (None, Some(_)) => "新增",
                (Some(_), None) => "删除",
                _ => "修改",
            };
            let previous_size = previous_size.unwrap_or(0);
            let current_size = current_size.unwrap_or(0);
            let delta = i128::from(current_size) - i128::from(previous_size);
            (delta != 0).then_some(DirectoryChange {
                path,
                status,
                previous_size,
                current_size,
                delta,
            })
        })
        .collect::<Vec<_>>();
    directories.sort_by(|left, right| {
        match (left.delta.signum(), right.delta.signum()) {
            (1, 1) => right.delta.cmp(&left.delta),
            (1, _) => std::cmp::Ordering::Less,
            (_, 1) => std::cmp::Ordering::Greater,
            (-1, -1) => left.delta.cmp(&right.delta),
            (-1, _) => std::cmp::Ordering::Less,
            (_, -1) => std::cmp::Ordering::Greater,
            _ => left.path.cmp(&right.path),
        }
        .then_with(|| left.path.cmp(&right.path))
    });

    let mut added_files = Vec::new();
    let mut removed_files = Vec::new();
    let mut resized_files = Vec::new();
    for (path, current_size) in &new_files {
        if path_is_uncertain(path, &uncertain) {
            continue;
        }
        match old_files.get(path) {
            None => added_files.push(FileEntry {
                path: path.clone(),
                size: *current_size,
                allocated_size: None,
                modified: std::time::UNIX_EPOCH,
            }),
            Some(previous_size) if previous_size != current_size => {
                resized_files.push(FileSizeChange {
                    path: path.clone(),
                    previous_size: *previous_size,
                    current_size: *current_size,
                    delta: i128::from(*current_size) - i128::from(*previous_size),
                });
            }
            Some(_) => {}
        }
    }
    for (path, previous_size) in &old_files {
        if !new_files.contains_key(path) && !path_is_uncertain(path, &uncertain) {
            removed_files.push(FileEntry {
                path: path.clone(),
                size: *previous_size,
                allocated_size: None,
                modified: std::time::UNIX_EPOCH,
            });
        }
    }
    added_files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    removed_files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    resized_files.sort_by(|left, right| {
        right
            .delta
            .unsigned_abs()
            .cmp(&left.delta.unsigned_abs())
            .then_with(|| left.path.cmp(&right.path))
    });

    let mut file_changes = Vec::new();
    file_changes.extend(added_files.iter().map(|file| FileChange {
        path: file.path.clone(),
        previous_size: None,
        current_size: Some(file.size),
        delta: i128::from(file.size),
    }));
    file_changes.extend(removed_files.iter().map(|file| FileChange {
        path: file.path.clone(),
        previous_size: Some(file.size),
        current_size: None,
        delta: -i128::from(file.size),
    }));
    file_changes.extend(resized_files.iter().map(|file| FileChange {
        path: file.path.clone(),
        previous_size: Some(file.previous_size),
        current_size: Some(file.current_size),
        delta: file.delta,
    }));
    file_changes.sort_by(|left, right| {
        right
            .delta
            .unsigned_abs()
            .cmp(&left.delta.unsigned_abs())
            .then_with(|| left.path.cmp(&right.path))
    });

    Ok(GrowthReport {
        root: new.root.clone(),
        old_total_bytes,
        current_total_bytes,
        total_delta,
        directories,
        new_files: added_files.clone(),
        added_files,
        removed_files,
        resized_files,
        file_changes,
        incomplete_directories: uncertain.into_iter().collect(),
    })
}

pub fn directory_entries(report: &GrowthReport, directory: &Path) -> Vec<DirectoryEntryChange> {
    let mut entries = Vec::new();
    for change in &report.directories {
        if change.path.parent() != Some(directory) {
            continue;
        }
        let (previous_size, current_size) = match change.status {
            "新增" => (None, Some(change.current_size)),
            "删除" => (Some(change.previous_size), None),
            _ => (Some(change.previous_size), Some(change.current_size)),
        };
        entries.push(DirectoryEntryChange {
            path: change.path.clone(),
            kind: "目录",
            status: change.status,
            previous_size,
            current_size,
            delta: change.delta,
        });
    }
    for change in &report.file_changes {
        if change.path.parent() != Some(directory) {
            continue;
        }
        let status = match (change.previous_size, change.current_size) {
            (None, Some(_)) => "新增",
            (Some(_), None) => "删除",
            (Some(_), Some(_)) => "修改",
            (None, None) => continue,
        };
        entries.push(DirectoryEntryChange {
            path: change.path.clone(),
            kind: "文件",
            status,
            previous_size: change.previous_size,
            current_size: change.current_size,
            delta: change.delta,
        });
    }
    entries.sort_by(|left, right| {
        right
            .delta
            .cmp(&left.delta)
            .then_with(|| left.path.cmp(&right.path))
    });
    entries
}

/// Exports every definite file change as a UTF-8 CSV document.
pub fn changes_csv(report: &GrowthReport) -> String {
    let mut csv = String::from("变化类型,路径,之前大小字节,当前大小字节,变化字节\n");
    for change in &report.file_changes {
        let kind = match (change.previous_size, change.current_size) {
            (None, Some(_)) => "新增",
            (Some(_), None) => "删除",
            (Some(_), Some(_)) => "大小变化",
            (None, None) => continue,
        };
        csv.push_str(&format!(
            "{kind},{},{},{},{}\n",
            csv_field(&change.path.display().to_string()),
            change
                .previous_size
                .map_or_else(String::new, |size| size.to_string()),
            change
                .current_size
                .map_or_else(String::new, |size| size.to_string()),
            change.delta
        ));
    }
    csv
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn file_sizes(snapshot: &Snapshot) -> io::Result<BTreeMap<PathBuf, u64>> {
    if !snapshot.root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "快照扫描根目录不是绝对路径",
        ));
    }
    let mut files = BTreeMap::new();
    for file in &snapshot.files {
        if !file.path.starts_with(&snapshot.root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照中的文件路径不在扫描根目录内",
            ));
        }
        if files.insert(file.path.clone(), file.size).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照包含重复文件路径",
            ));
        }
    }
    for directory in snapshot
        .directories
        .iter()
        .chain(&snapshot.incomplete_directories)
    {
        if !directory.is_absolute() || !directory.starts_with(&snapshot.root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照中的目录路径不在扫描根目录内",
            ));
        }
    }
    Ok(files)
}

fn directory_sizes(
    root: &Path,
    files: &BTreeMap<PathBuf, u64>,
    known_directories: &[PathBuf],
) -> io::Result<BTreeMap<PathBuf, u64>> {
    let mut directories = BTreeMap::new();
    for path in known_directories {
        directories.entry(path.clone()).or_insert(0_u64);
    }
    directories.entry(root.to_path_buf()).or_insert(0);
    for (file, size) in files {
        let mut directory = file
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "快照文件缺少父目录"))?;
        loop {
            if !directory.starts_with(root) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "快照中的文件路径不在扫描根目录内",
                ));
            }
            let total = directories.entry(directory.to_path_buf()).or_insert(0_u64);
            *total = total.saturating_add(*size);
            if directory == root {
                break;
            }
            directory = directory.parent().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "快照文件路径未到达扫描根目录")
            })?;
        }
    }
    Ok(directories)
}

fn path_is_uncertain(path: &Path, incomplete_directories: &BTreeSet<PathBuf>) -> bool {
    incomplete_directories
        .iter()
        .any(|incomplete| path.starts_with(incomplete))
}

fn directory_is_affected(path: &Path, incomplete_directories: &BTreeSet<PathBuf>) -> bool {
    incomplete_directories
        .iter()
        .any(|incomplete| path.starts_with(incomplete) || incomplete.starts_with(path))
}

#[cfg(test)]
mod tests {
    use super::{compare, directory_entries};
    use crate::snapshots::Snapshot;
    use crate::FileEntry;
    use std::path::{Path, PathBuf};

    fn entry(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size: None,
            modified: std::time::UNIX_EPOCH,
        }
    }

    fn snapshot(files: Vec<FileEntry>) -> Snapshot {
        Snapshot {
            root: PathBuf::from("/scan"),
            captured_at: 0,
            files,
            directories: vec![PathBuf::from("/scan")],
            incomplete_directories: Vec::new(),
        }
    }

    #[test]
    fn reports_sorted_growth_new_removed_and_resized_files() {
        let old = snapshot(vec![
            entry("/scan/a/changed.bin", 10),
            entry("/scan/b/removed.bin", 20),
        ]);
        let new = snapshot(vec![
            entry("/scan/a/changed.bin", 15),
            entry("/scan/a/new-large.bin", 8),
            entry("/scan/a/new-small.bin", 2),
        ]);

        let report = compare(&old, &new).unwrap();

        assert_eq!(
            report.new_files,
            vec![
                entry("/scan/a/new-large.bin", 8),
                entry("/scan/a/new-small.bin", 2)
            ]
        );
        assert_eq!(report.removed_files, vec![entry("/scan/b/removed.bin", 20)]);
        assert_eq!(report.resized_files.len(), 1);
        assert_eq!(report.resized_files[0].delta, 5);
        assert_eq!(
            report
                .directories
                .iter()
                .map(|item| (item.path.as_path(), item.delta, item.current_size))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/a"), 15, 25),
                (Path::new("/scan/b"), -20, 0),
                (Path::new("/scan"), -5, 25),
            ]
        );
    }

    #[test]
    fn directory_status_uses_presence_even_when_size_is_zero() {
        let mut old = snapshot(vec![
            entry("/scan/emptied/file", 8),
            entry("/scan/deleted/file", 12),
        ]);
        old.directories.push(PathBuf::from("/scan/filled"));
        let mut new = snapshot(vec![
            entry("/scan/filled/file", 9),
            entry("/scan/added/file", 11),
        ]);
        new.directories.push(PathBuf::from("/scan/emptied"));

        let report = compare(&old, &new).unwrap();

        assert_eq!(
            report
                .directories
                .iter()
                .map(|change| (
                    change.path.as_path(),
                    change.status,
                    change.previous_size,
                    change.current_size,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/added"), "新增", 0, 11),
                (Path::new("/scan/filled"), "修改", 0, 9),
                (Path::new("/scan/deleted"), "删除", 12, 0),
                (Path::new("/scan/emptied"), "修改", 8, 0),
            ]
        );
    }

    #[test]
    fn incomplete_prefix_suppresses_uncertain_files_and_related_directory_deltas() {
        let old = snapshot(vec![
            entry("/scan/a/unreadable.bin", 30),
            entry("/scan/other.bin", 10),
        ]);
        let mut new = snapshot(vec![entry("/scan/other.bin", 10)]);
        new.incomplete_directories.push(PathBuf::from("/scan/a"));

        let report = compare(&old, &new).unwrap();

        assert!(report.removed_files.is_empty());
        assert!(report.directories.is_empty());
        assert_eq!(report.total_delta, 0);
        assert_eq!(
            report.incomplete_directories,
            vec![PathBuf::from("/scan/a")]
        );
    }

    #[test]
    fn directory_entries_lists_only_direct_changed_children() {
        let old = snapshot(vec![
            entry("/scan/parent/growing/old.bin", 5),
            entry("/scan/parent/removed.bin", 8),
            entry("/scan/parent/resized.bin", 1),
            entry("/scan/parent/nested/old.bin", 4),
            entry("/scan/parent/shrunk.bin", 15),
        ]);
        let new = snapshot(vec![
            entry("/scan/parent/growing/new.bin", 20),
            entry("/scan/parent/added.bin", 10),
            entry("/scan/parent/resized.bin", 3),
            entry("/scan/parent/nested/new.bin", 7),
            entry("/scan/parent/shrunk.bin", 2),
        ]);

        let report = compare(&old, &new).unwrap();
        let entries = directory_entries(&report, Path::new("/scan/parent"));

        assert_eq!(
            entries
                .iter()
                .map(|entry| (
                    entry.path.as_path(),
                    entry.kind,
                    entry.status,
                    entry.previous_size,
                    entry.current_size,
                    entry.delta,
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    Path::new("/scan/parent/growing"),
                    "目录",
                    "修改",
                    Some(5),
                    Some(20),
                    15,
                ),
                (
                    Path::new("/scan/parent/added.bin"),
                    "文件",
                    "新增",
                    None,
                    Some(10),
                    10,
                ),
                (
                    Path::new("/scan/parent/nested"),
                    "目录",
                    "修改",
                    Some(4),
                    Some(7),
                    3,
                ),
                (
                    Path::new("/scan/parent/resized.bin"),
                    "文件",
                    "修改",
                    Some(1),
                    Some(3),
                    2,
                ),
                (
                    Path::new("/scan/parent/removed.bin"),
                    "文件",
                    "删除",
                    Some(8),
                    None,
                    -8,
                ),
                (
                    Path::new("/scan/parent/shrunk.bin"),
                    "文件",
                    "修改",
                    Some(15),
                    Some(2),
                    -13,
                ),
            ]
        );
    }

    #[test]
    fn directory_entries_preserves_file_changes_in_a_net_zero_directory() {
        let old = snapshot(vec![
            entry("/scan/parent/growing.bin", 3),
            entry("/scan/parent/shrinking.bin", 9),
        ]);
        let new = snapshot(vec![
            entry("/scan/parent/growing.bin", 7),
            entry("/scan/parent/shrinking.bin", 5),
        ]);

        let report = compare(&old, &new).unwrap();
        let entries = directory_entries(&report, Path::new("/scan/parent"));

        assert_eq!(report.total_delta, 0);
        assert!(report.directories.is_empty());
        assert_eq!(
            entries
                .iter()
                .map(|entry| (
                    entry.path.as_path(),
                    entry.previous_size,
                    entry.current_size,
                    entry.delta,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/parent/growing.bin"), Some(3), Some(7), 4),
                (
                    Path::new("/scan/parent/shrinking.bin"),
                    Some(9),
                    Some(5),
                    -4
                ),
            ]
        );
    }

    #[test]
    fn directory_entries_handles_empty_snapshots() {
        let empty = snapshot(Vec::new());
        let populated = snapshot(vec![entry("/scan/file.bin", 5)]);
        let unchanged = compare(&empty, &empty).unwrap();

        assert_eq!(unchanged.old_total_bytes, 0);
        assert_eq!(unchanged.current_total_bytes, 0);
        assert_eq!(unchanged.total_delta, 0);
        assert!(directory_entries(&unchanged, Path::new("/scan")).is_empty());

        let added = compare(&empty, &populated).unwrap();
        let added_entries = directory_entries(&added, Path::new("/scan"));
        assert_eq!(added.total_delta, 5);
        assert_eq!(added_entries.len(), 1);
        assert_eq!(added_entries[0].path, Path::new("/scan/file.bin"));
        assert_eq!(added_entries[0].previous_size, None);
        assert_eq!(added_entries[0].current_size, Some(5));
        assert_eq!(added_entries[0].delta, 5);

        let removed = compare(&populated, &empty).unwrap();
        let removed_entries = directory_entries(&removed, Path::new("/scan"));
        assert_eq!(removed.total_delta, -5);
        assert_eq!(removed_entries.len(), 1);
        assert_eq!(removed_entries[0].path, Path::new("/scan/file.bin"));
        assert_eq!(removed_entries[0].previous_size, Some(5));
        assert_eq!(removed_entries[0].current_size, None);
        assert_eq!(removed_entries[0].delta, -5);
    }

    #[test]
    fn directory_entries_orders_equal_changes_by_path_across_entry_kinds() {
        let old = snapshot(vec![
            entry("/scan/d-shrinking.bin", 10),
            entry("/scan/a-shrinking.bin", 10),
        ]);
        let new = snapshot(vec![
            entry("/scan/b-added.bin", 5),
            entry("/scan/d-shrinking.bin", 5),
            entry("/scan/a-added/child.bin", 5),
            entry("/scan/a-shrinking.bin", 5),
        ]);

        let report = compare(&old, &new).unwrap();
        let entries = directory_entries(&report, Path::new("/scan"));

        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.path.as_path(), entry.delta))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/a-added"), 5),
                (Path::new("/scan/b-added.bin"), 5),
                (Path::new("/scan/a-shrinking.bin"), -5),
                (Path::new("/scan/d-shrinking.bin"), -5),
            ]
        );
    }

    #[test]
    fn refuses_snapshots_from_different_roots() {
        let old = snapshot(Vec::new());
        let mut new = snapshot(Vec::new());
        new.root = PathBuf::from("/scan-b");
        assert_eq!(
            compare(&old, &new).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}
