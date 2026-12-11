use std::collections::HashMap;
use std::path::PathBuf;

use crate::ScanReport;

/// A directory hierarchy derived from a completed scan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderTreemap {
    pub root: TreemapEntry,
}

/// A file or directory in the hierarchy. Directory children are sorted by
/// descending size, with paths as a stable tie-breaker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreemapEntry {
    pub path: PathBuf,
    pub size: u64,
    pub kind: EntryKind,
    pub children: Vec<TreemapEntry>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryKind {
    Directory,
    File,
}

/// Builds a size-sorted hierarchy from the paths and sizes in a scan report.
pub fn build(report: &ScanReport) -> FolderTreemap {
    let mut children = HashMap::<PathBuf, Vec<TreemapEntry>>::new();
    for directory in &report.directories {
        children.entry(directory.clone()).or_default();
    }

    for directory in &report.directories {
        if directory == &report.root {
            continue;
        }
        if let Some(parent) = directory.parent() {
            children
                .entry(parent.to_path_buf())
                .or_default()
                .push(TreemapEntry {
                    path: directory.clone(),
                    size: report.dir_sizes.get(directory).copied().unwrap_or_default(),
                    kind: EntryKind::Directory,
                    children: Vec::new(),
                });
        }
    }

    for file in &report.files {
        if let Some(parent) = file.path.parent() {
            children
                .entry(parent.to_path_buf())
                .or_default()
                .push(TreemapEntry {
                    path: file.path.clone(),
                    size: file.size,
                    kind: EntryKind::File,
                    children: Vec::new(),
                });
        }
    }

    let mut root = TreemapEntry {
        path: report.root.clone(),
        size: report
            .dir_sizes
            .get(&report.root)
            .copied()
            .unwrap_or_default(),
        kind: EntryKind::Directory,
        children: Vec::new(),
    };
    root.children = build_children(&root.path, &mut children);
    FolderTreemap { root }
}

fn build_children(
    directory: &std::path::Path,
    pending: &mut HashMap<PathBuf, Vec<TreemapEntry>>,
) -> Vec<TreemapEntry> {
    let mut children = pending.remove(directory).unwrap_or_default();
    for child in &mut children {
        if child.kind == EntryKind::Directory {
            child.children = build_children(&child.path, pending);
        }
    }
    children.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    children
}
