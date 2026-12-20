use crate::snapshots::Snapshot;
use crate::FileEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryChange {
    pub path: PathBuf,
    /// Based on whether the directory exists and its aggregate logical file size.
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
            "两个快照对应的扫描根目录范围不同，无法可靠比较；新增、删除和大小变化均不可判定",
        ));
    }

    let old_files = file_sizes(old)?;
    let new_files = file_sizes(new)?;
    let old_directories = normalize_directories(old)?;
    let new_directories = normalize_directories(new)?;
    let uncertain = incomplete_directories(old)?
        .into_iter()
        .chain(incomplete_directories(new)?)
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

    let previous_sizes = directory_sizes(&old.root, &old_files, &old_directories)?;
    let current_sizes = directory_sizes(&new.root, &new_files, &new_directories)?;
    let mut directories = previous_sizes
        .keys()
        .chain(current_sizes.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| !directory_is_affected(path, &uncertain))
        .map(|path| {
            let previous_size = previous_sizes.get(&path).copied();
            let current_size = current_sizes.get(&path).copied();
            let status = match (previous_size, current_size) {
                (None, Some(_)) => "新增",
                (Some(_), None) => "删除",
                (Some(previous), Some(current)) if previous == current => "未变化",
                _ => "修改",
            };
            let previous_size = previous_size.unwrap_or(0);
            let current_size = current_size.unwrap_or(0);
            let delta = i128::from(current_size) - i128::from(previous_size);
            DirectoryChange {
                path,
                status,
                previous_size,
                current_size,
                delta,
            }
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
        let relative = file.path.strip_prefix(&snapshot.root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "快照中的文件路径不在扫描根目录内",
            )
        })?;
        if relative.as_os_str().is_empty()
            || relative.is_absolute()
            || relative.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照包含不安全的文件路径",
            ));
        }
        if files.insert(file.path.clone(), file.size).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照包含重复文件路径",
            ));
        }
    }
    Ok(files)
}

fn normalize_directories(snapshot: &Snapshot) -> io::Result<Vec<PathBuf>> {
    let root = &snapshot.root;
    if !root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "快照扫描根目录不是绝对路径",
        ));
    }

    let mut explicit_directories = BTreeSet::new();
    let mut directories = BTreeSet::new();
    for directory in &snapshot.directories {
        let relative = directory.strip_prefix(root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "快照中的目录路径不在扫描根目录内",
            )
        })?;
        if relative.is_absolute()
            || relative.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照包含不安全的目录路径",
            ));
        }
        if !explicit_directories.insert(directory.clone()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照包含重复目录路径",
            ));
        }
        directories.insert(directory.clone());

        let mut ancestor = directory.as_path();
        loop {
            directories.insert(ancestor.to_path_buf());
            if ancestor == root {
                break;
            }
            ancestor = ancestor.parent().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "快照目录路径未到达扫描根目录")
            })?;
        }
    }
    directories.insert(root.clone());
    Ok(directories.into_iter().collect())
}

fn incomplete_directories(snapshot: &Snapshot) -> io::Result<Vec<PathBuf>> {
    let root = &snapshot.root;
    if !root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "快照扫描根目录不是绝对路径",
        ));
    }

    let mut directories = BTreeSet::new();
    for directory in &snapshot.incomplete_directories {
        let relative = directory.strip_prefix(root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "快照中的目录路径不在扫描根目录内",
            )
        })?;
        if relative.is_absolute()
            || relative.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "快照包含不安全的目录路径",
            ));
        }
        directories.insert(directory.clone());
    }
    Ok(directories.into_iter().collect())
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
            if directory.strip_prefix(root).is_err() {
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
        .any(|incomplete| path.strip_prefix(incomplete).is_ok())
}

fn directory_is_affected(path: &Path, incomplete_directories: &BTreeSet<PathBuf>) -> bool {
    incomplete_directories.iter().any(|incomplete| {
        path.strip_prefix(incomplete).is_ok() || incomplete.strip_prefix(path).is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::compare;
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
                (Path::new("/scan"), "未变化", 20, 20),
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
                (Path::new("/scan"), "未变化", 0),
                (Path::new("/scan/empty-added"), "新增", 0),
                (Path::new("/scan/empty-removed"), "删除", 0),
            ]
        );
    }

    #[test]
    fn reports_unchanged_common_directories_with_zero_delta() {
        let mut old = snapshot(vec![entry("/scan/parent/file", 4)]);
        old.directories.push(PathBuf::from("/scan/empty"));
        let mut new = snapshot(vec![entry("/scan/parent/file", 4)]);
        new.directories.push(PathBuf::from("/scan/empty"));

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
                    change.delta,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Path::new("/scan"), "未变化", 4, 4, 0),
                (Path::new("/scan/empty"), "未变化", 0, 0, 0),
                (Path::new("/scan/parent"), "未变化", 4, 4, 0),
            ]
        );
    }

    #[test]
    fn synthesizes_nested_directory_ancestors_without_duplicate_error() {
        let mut old = snapshot(Vec::new());
        old.directories = vec![PathBuf::from("/scan/a/b"), PathBuf::from("/scan")];
        let new = old.clone();

        let report = compare(&old, &new).unwrap();

        assert_eq!(
            report
                .directories
                .iter()
                .map(|change| change.path.as_path())
                .collect::<Vec<_>>(),
            vec![
                Path::new("/scan"),
                Path::new("/scan/a"),
                Path::new("/scan/a/b"),
            ]
        );
    }

    #[test]
    fn rejects_duplicate_explicit_directory_paths() {
        let mut old = snapshot(Vec::new());
        old.directories = vec![PathBuf::from("/scan/a"), PathBuf::from("/scan/a")];

        let error = compare(&old, &snapshot(Vec::new())).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "快照包含重复目录路径");
    }

    #[test]
    fn handles_root_only_snapshot_at_filesystem_root() {
        let root = PathBuf::from("/");
        let snapshot = Snapshot {
            root: root.clone(),
            captured_at: 0,
            files: vec![entry("/file", 3)],
            directories: vec![root],
            incomplete_directories: Vec::new(),
        };

        let report = compare(&snapshot, &snapshot).unwrap();

        assert_eq!(report.old_total_bytes, 3);
        assert_eq!(report.current_total_bytes, 3);
        assert_eq!(report.directories.len(), 1);
        assert_eq!(report.directories[0].path, PathBuf::from("/"));
        assert_eq!(report.directories[0].delta, 0);
    }

    #[test]
    fn rejects_paths_outside_root_without_prefix_boundary_match() {
        let old = snapshot(vec![entry("/scan-other/file", 3)]);
        let error = compare(&old, &snapshot(Vec::new())).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "快照中的文件路径不在扫描根目录内");
    }

    #[test]
    fn rejects_invalid_directory_paths() {
        let mut old = snapshot(Vec::new());
        old.directories.push(PathBuf::from("/scan/../outside"));

        let error = compare(&old, &snapshot(Vec::new())).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "快照包含不安全的目录路径");
    }

    #[test]
    fn suppresses_directory_ancestors_of_incomplete_paths() {
        let mut old = snapshot(vec![entry("/scan/kept/file", 4)]);
        old.directories.push(PathBuf::from("/scan/partial"));
        old.incomplete_directories
            .push(PathBuf::from("/scan/partial/nested"));
        let mut new = snapshot(vec![entry("/scan/kept/file", 4)]);
        new.directories.push(PathBuf::from("/scan/partial"));
        new.incomplete_directories
            .push(PathBuf::from("/scan/partial/nested"));

        let report = compare(&old, &new).unwrap();

        assert!(report
            .directories
            .iter()
            .all(|change| !change.path.starts_with("/scan/partial")));
        assert!(report
            .directories
            .iter()
            .any(|change| change.path == Path::new("/scan/kept")));
        assert_eq!(report.total_delta, 0);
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
            "两个快照对应的扫描根目录范围不同，无法可靠比较；新增、删除和大小变化均不可判定"
        );
    }
}
