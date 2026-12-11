use crate::snapshots::Snapshot;
use crate::FileEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryChange {
    pub path: PathBuf,
    pub previous_size: u64,
    pub current_size: u64,
    pub delta: i128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrowthReport {
    pub root: PathBuf,
    pub directories: Vec<DirectoryChange>,
    pub new_files: Vec<FileEntry>,
}

/// 比较同一扫描根目录的两个快照，返回目录占用变化及新出现的文件。
pub fn compare(old: &Snapshot, new: &Snapshot) -> io::Result<GrowthReport> {
    if old.root != new.root {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "两个快照的扫描路径不同，无法比较",
        ));
    }

    let old_files = file_sizes(old)?;
    let new_files = file_sizes(new)?;
    let mut previous_sizes = directory_sizes(&old.root, &old_files)?;
    let mut current_sizes = directory_sizes(&new.root, &new_files)?;
    previous_sizes.entry(old.root.clone()).or_default();
    current_sizes.entry(new.root.clone()).or_default();

    let directories = previous_sizes
        .keys()
        .chain(current_sizes.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|path| {
            let previous_size = previous_sizes.get(&path).copied().unwrap_or(0);
            let current_size = current_sizes.get(&path).copied().unwrap_or(0);
            let delta = i128::from(current_size) - i128::from(previous_size);
            (delta != 0).then_some(DirectoryChange {
                path,
                previous_size,
                current_size,
                delta,
            })
        })
        .collect::<Vec<_>>();
    let mut directories = directories;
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

    let mut new_files = new
        .files
        .iter()
        .filter(|file| !old_files.contains_key(&file.path))
        .cloned()
        .collect::<Vec<_>>();
    new_files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });

    Ok(GrowthReport {
        root: new.root.clone(),
        directories,
        new_files,
    })
}

fn file_sizes(snapshot: &Snapshot) -> io::Result<BTreeMap<PathBuf, u64>> {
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
    Ok(files)
}

fn directory_sizes(
    root: &Path,
    files: &BTreeMap<PathBuf, u64>,
) -> io::Result<BTreeMap<PathBuf, u64>> {
    let mut directories = BTreeMap::new();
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

#[cfg(test)]
mod tests {
    use super::compare;
    use crate::snapshots::Snapshot;
    use crate::FileEntry;
    use std::path::PathBuf;

    fn entry(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size,
        }
    }

    #[test]
    fn reports_sorted_growth_new_files_and_shrinks() {
        let old = Snapshot {
            root: PathBuf::from("/scan"),
            files: vec![
                entry("/scan/a/changed.bin", 10),
                entry("/scan/b/removed.bin", 20),
            ],
        };
        let new = Snapshot {
            root: PathBuf::from("/scan"),
            files: vec![
                entry("/scan/a/changed.bin", 15),
                entry("/scan/a/new-large.bin", 8),
                entry("/scan/a/new-small.bin", 2),
            ],
        };

        let report = compare(&old, &new).unwrap();

        assert_eq!(
            report.new_files,
            vec![
                entry("/scan/a/new-large.bin", 8),
                entry("/scan/a/new-small.bin", 2)
            ]
        );
        assert_eq!(
            report
                .directories
                .iter()
                .map(|item| (item.path.as_path(), item.delta, item.current_size))
                .collect::<Vec<_>>(),
            vec![
                (std::path::Path::new("/scan/a"), 15, 25),
                (std::path::Path::new("/scan/b"), -20, 0),
                (std::path::Path::new("/scan"), -5, 25),
            ]
        );
    }

    #[test]
    fn refuses_snapshots_from_different_roots() {
        let old = Snapshot {
            root: PathBuf::from("/scan-a"),
            files: Vec::new(),
        };
        let new = Snapshot {
            root: PathBuf::from("/scan-b"),
            files: Vec::new(),
        };
        assert_eq!(
            compare(&old, &new).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}
