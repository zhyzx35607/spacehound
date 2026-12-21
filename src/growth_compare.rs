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
    /// Logical bytes represented by files under this directory.
    pub previous_size: u64,
    /// Logical bytes represented by files under this directory.
    pub current_size: u64,
    /// Change in logical bytes represented by files under this directory.
    pub delta: i128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileSizeChange {
    pub path: PathBuf,
    /// Previous logical file size.
    pub previous_size: u64,
    /// Current logical file size.
    pub current_size: u64,
    /// Change in logical file size.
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
pub struct GrowthReport {
    pub root: PathBuf,
    /// Logical bytes represented by files in the previous snapshot.
    pub old_total_bytes: u64,
    /// Logical bytes represented by files in the current snapshot.
    pub current_total_bytes: u64,
    /// Change in logical bytes represented by files.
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
            "两个快照对应的扫描根目录范围不同，无法可靠比较；新增、消失和大小变化均不可判定",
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
                (Some(_), None) => "消失",
                _ => "修改",
            };
            let previous_size = previous_size.unwrap_or(0);
            let current_size = current_size.unwrap_or(0);
            let delta = i128::from(current_size) - i128::from(previous_size);
            (delta != 0 || status == "新增" || status == "消失").then_some(DirectoryChange {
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
    for file in &new.files {
        if path_is_uncertain(&file.path, &uncertain) {
            continue;
        }
        match old_files.get(&file.path) {
            None => added_files.push(file.clone()),
            Some(previous_size) if previous_size != &file.size => {
                resized_files.push(FileSizeChange {
                    path: file.path.clone(),
                    previous_size: *previous_size,
                    current_size: file.size,
                    delta: i128::from(file.size) - i128::from(*previous_size),
                });
            }
            Some(_) => {}
        }
    }
    for file in &old.files {
        if !new_files.contains_key(&file.path) && !path_is_uncertain(&file.path, &uncertain) {
            removed_files.push(file.clone());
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

/// Exports every definite file change as a UTF-8 CSV document.
pub fn changes_csv(report: &GrowthReport) -> String {
    let mut csv = String::from("变化类型,路径,之前大小字节,当前大小字节,变化字节\n");
    for change in &report.file_changes {
        let kind = match (change.previous_size, change.current_size) {
            (None, Some(_)) => "新增",
            (Some(_), None) => "消失",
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
    use super::{changes_csv, compare};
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
            entry("/scan/a/shrunk.bin", 16),
            entry("/scan/b/removed.bin", 20),
        ]);
        let new = snapshot(vec![
            entry("/scan/a/changed.bin", 15),
            entry("/scan/a/shrunk.bin", 4),
            entry("/scan/a/new-large.bin", 8),
            entry("/scan/a/new-small.bin", 2),
        ]);

        let report = compare(&old, &new).unwrap();

        assert_eq!(report.old_total_bytes, 46);
        assert_eq!(report.current_total_bytes, 29);
        assert_eq!(report.total_delta, -17);
        assert_eq!(
            report.new_files,
            vec![
                entry("/scan/a/new-large.bin", 8),
                entry("/scan/a/new-small.bin", 2)
            ]
        );
        assert_eq!(report.removed_files, vec![entry("/scan/b/removed.bin", 20)]);
        assert_eq!(
            report
                .resized_files
                .iter()
                .map(|change| (change.path.as_path(), change.delta))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/a/shrunk.bin"), -12),
                (Path::new("/scan/a/changed.bin"), 5),
            ]
        );
        assert_eq!(
            report
                .file_changes
                .iter()
                .map(|change| (change.path.as_path(), change.delta))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/b/removed.bin"), -20),
                (Path::new("/scan/a/shrunk.bin"), -12),
                (Path::new("/scan/a/new-large.bin"), 8),
                (Path::new("/scan/a/changed.bin"), 5),
                (Path::new("/scan/a/new-small.bin"), 2),
            ]
        );
        assert_eq!(
            report
                .directories
                .iter()
                .map(|item| (item.path.as_path(), item.delta, item.current_size))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/a"), 3, 29),
                (Path::new("/scan/b"), -20, 0),
                (Path::new("/scan"), -17, 29),
            ]
        );
    }

    #[test]
    fn totals_use_each_logical_file_path_once_and_separate_directory_summaries() {
        let mut old_retained = entry("/scan/a/retained.bin", 100);
        old_retained.allocated_size = Some(10);
        let mut old_missing = entry("/scan/a/missing.bin", 40);
        old_missing.allocated_size = Some(400);
        let old = snapshot(vec![old_retained, old_missing.clone()]);

        let mut new_retained = entry("/scan/a/retained.bin", 120);
        new_retained.allocated_size = Some(12);
        let mut new_added = entry("/scan/b/added.bin", 10);
        new_added.allocated_size = Some(1000);
        let new = snapshot(vec![new_retained, new_added]);

        let report = compare(&old, &new).unwrap();

        assert_eq!(report.old_total_bytes, 140);
        assert_eq!(report.current_total_bytes, 130);
        assert_eq!(report.total_delta, -10);
        assert_eq!(report.removed_files, vec![old_missing]);
        assert_eq!(
            report
                .file_changes
                .iter()
                .find(|change| change.path == Path::new("/scan/a/missing.bin"))
                .map(|change| change.delta),
            Some(-40)
        );
        assert_eq!(
            report
                .directories
                .iter()
                .find(|change| change.path == Path::new("/scan"))
                .map(|change| change.delta),
            Some(report.total_delta)
        );
    }

    #[test]
    fn added_and_removed_files_preserve_metadata_while_totals_use_logical_sizes() {
        let mut removed = entry("/scan/removed.bin", 40);
        removed.allocated_size = Some(400);
        removed.modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(10);
        let mut added = entry("/scan/added.bin", 10);
        added.allocated_size = Some(100);
        added.modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(20);

        let report = compare(
            &snapshot(vec![removed.clone()]),
            &snapshot(vec![added.clone()]),
        )
        .unwrap();

        assert_eq!(report.old_total_bytes, 40);
        assert_eq!(report.current_total_bytes, 10);
        assert_eq!(report.total_delta, -30);
        assert_eq!(report.removed_files, vec![removed]);
        assert_eq!(report.added_files, vec![added]);
    }

    #[test]
    fn missing_and_added_paths_are_relative_to_the_selected_baseline() {
        let old = snapshot(vec![entry("/scan/before/file.bin", 40)]);
        let new = snapshot(vec![entry("/scan/after/file.bin", 40)]);

        for (baseline, current, missing_path, added_path) in [
            (&old, &new, "/scan/before/file.bin", "/scan/after/file.bin"),
            (&new, &old, "/scan/after/file.bin", "/scan/before/file.bin"),
        ] {
            let report = compare(baseline, current).unwrap();

            assert_eq!(report.old_total_bytes, 40);
            assert_eq!(report.current_total_bytes, 40);
            assert_eq!(report.total_delta, 0);
            assert_eq!(report.removed_files, vec![entry(missing_path, 40)]);
            assert_eq!(report.added_files, vec![entry(added_path, 40)]);
            assert_eq!(report.file_changes.len(), 2);
            for (path, previous_size, current_size, delta) in [
                (missing_path, Some(40), None, -40),
                (added_path, None, Some(40), 40),
            ] {
                let change = report
                    .file_changes
                    .iter()
                    .find(|change| change.path == Path::new(path))
                    .unwrap();
                assert_eq!(change.previous_size, previous_size);
                assert_eq!(change.current_size, current_size);
                assert_eq!(change.delta, delta);
            }
            let csv = changes_csv(&report);
            assert_eq!(csv.lines().count(), 3);
            assert!(csv
                .lines()
                .any(|row| row == format!("消失,{missing_path},40,,-40")));
            assert!(csv
                .lines()
                .any(|row| row == format!("新增,{added_path},,40,40")));
        }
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
                (Path::new("/scan/deleted"), "消失", 12, 0),
                (Path::new("/scan/emptied"), "修改", 8, 0),
            ]
        );
    }

    #[test]
    fn reports_empty_directories_that_appear_or_disappear() {
        let mut old = snapshot(Vec::new());
        old.directories.push(PathBuf::from("/scan/empty-removed"));
        let mut new = snapshot(Vec::new());
        new.directories.push(PathBuf::from("/scan/empty-added"));

        let report = compare(&old, &new).unwrap();

        assert_eq!(
            report
                .directories
                .iter()
                .map(|change| (change.path.as_path(), change.status, change.delta))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan/empty-added"), "新增", 0),
                (Path::new("/scan/empty-removed"), "消失", 0),
            ]
        );
    }

    #[test]
    fn incomplete_prefix_suppresses_uncertain_files_and_related_directory_deltas() {
        let mut old = snapshot(vec![
            entry("/scan/a/unreadable.bin", 30),
            entry("/scan/other.bin", 10),
        ]);
        old.incomplete_directories.push(PathBuf::from("/scan/a"));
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
    fn refuses_snapshots_from_different_roots() {
        let old = snapshot(Vec::new());
        let mut new = snapshot(Vec::new());
        new.root = PathBuf::from("/scan-b");
        let error = compare(&old, &new).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(
            error.to_string(),
            "两个快照对应的扫描根目录范围不同，无法可靠比较；新增、消失和大小变化均不可判定"
        );
    }
}
