//! Find multiple paths inside a directory tree that name the same filesystem
//! object through hard links.
//!
//! The scan does not follow symbolic links and identifies files by filesystem
//! identity, not by their contents. A hard-link group represents one file
//! object, so this module does not estimate or promise reclaimable space.

use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

/// Paths under the scan root that refer to the same filesystem file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HardlinkGroup {
    /// The file's logical size in bytes.
    pub logical_size: u64,
    /// Filesystem-reported allocated bytes for the shared file, counted once.
    pub unique_allocated_size: Option<u64>,
    /// Number of paths to this file found under the scan root.
    pub observed_link_count: u64,
    /// The filesystem's link count, including links outside the scan root.
    /// This is `None` when the platform exposes identity but not link count.
    pub system_link_count: Option<u64>,
    /// System links not observed under the scan root. If traversal was
    /// incomplete, this can also include links missed inside the scan root.
    pub links_not_found_under_root: Option<u64>,
    /// Matching paths found inside the scan root, sorted lexicographically.
    pub paths: Vec<PathBuf>,
}

/// Hard-link matches found during a recursive scan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HardlinkReport {
    /// Canonicalized scan root.
    pub root: PathBuf,
    /// Groups with at least two matching paths inside the scan root.
    pub groups: Vec<HardlinkGroup>,
    /// Directories or their entries that could not be enumerated completely.
    /// A non-empty list means matches may be missing from the report.
    pub incomplete_directories: Vec<PathBuf>,
    /// Regular-file paths for which the platform did not provide a usable
    /// device/inode or volume/file-index identity.
    pub identity_unavailable_paths: Vec<PathBuf>,
}

impl HardlinkReport {
    /// Returns whether traversal or filesystem identity limitations may have
    /// caused the scan to miss hard-link matches.
    pub fn search_may_be_incomplete(&self) -> bool {
        !self.incomplete_directories.is_empty() || !self.identity_unavailable_paths.is_empty()
    }
}

/// Hard-link paths found under a scan root for one target file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HardlinkInspection {
    /// Canonicalized scan root.
    pub root: PathBuf,
    /// Canonicalized target path. The target itself may be outside `root`.
    pub target: PathBuf,
    /// The target file's logical size in bytes.
    pub logical_size: u64,
    /// Filesystem-reported allocated size in bytes, when available.
    pub allocated_size: Option<u64>,
    /// The filesystem's link count, including links outside the scan root.
    /// This is `None` when the platform exposes identity but not link count.
    pub system_link_count: Option<u64>,
    /// Paths under `root` that refer to the target file, sorted
    /// lexicographically. This includes the target when it is inside `root`.
    pub matching_paths: Vec<PathBuf>,
    /// System links not observed under `root`, computed as the system link
    /// count minus the number of matching paths found. If traversal was
    /// incomplete, this can also include links missed inside `root`.
    pub links_not_found_under_root: Option<u64>,
    /// Directories or their entries that could not be enumerated completely.
    pub incomplete_directories: Vec<PathBuf>,
    /// Regular-file paths for which the platform did not provide a usable
    /// device/inode or volume/file-index identity.
    pub identity_unavailable_paths: Vec<PathBuf>,
    /// Whether traversal or filesystem identity limitations may have caused
    /// matching paths to be missed.
    pub search_may_be_incomplete: bool,
}

/// Recursively finds hard-linked files inside `root` without following
/// symbolic links. Matching uses real filesystem identity, so independent
/// files with identical contents are not grouped. The report describes
/// logical file size and the system link count, but does not estimate or
/// promise reclaimable space.
pub fn scan(root: impl AsRef<Path>) -> io::Result<HardlinkReport> {
    let inventory = crate::scan_inventory(root)?;
    Ok(from_files(
        inventory.root,
        &inventory.files,
        inventory.incomplete_directories,
    ))
}

/// Builds a hard-link report from files already included in a scan report.
/// This avoids recursively scanning the same directory tree a second time.
pub fn from_scan_report(report: &crate::ScanReport) -> HardlinkReport {
    from_files(
        report.root.clone(),
        &report.files,
        report.incomplete_directories.clone(),
    )
}

fn from_files(
    root: PathBuf,
    files: &[crate::FileEntry],
    incomplete_directories: Vec<PathBuf>,
) -> HardlinkReport {
    let collected = collect(files, incomplete_directories);
    let mut groups = collected
        .paths_by_identity
        .into_values()
        .filter(|observed| observed.paths.len() >= 2)
        .map(|mut observed| {
            observed.paths.sort();
            HardlinkGroup {
                logical_size: observed.logical_size,
                unique_allocated_size: observed.unique_allocated_size,
                observed_link_count: observed.paths.len() as u64,
                system_link_count: observed.system_link_count,
                links_not_found_under_root: observed
                    .system_link_count
                    .map(|count| count.saturating_sub(observed.paths.len() as u64)),
                paths: observed.paths,
            }
        })
        .collect::<Vec<_>>();
    groups.sort_by(|left, right| left.paths[0].cmp(&right.paths[0]));

    HardlinkReport {
        root,
        groups,
        incomplete_directories: collected.incomplete_directories,
        identity_unavailable_paths: collected.identity_unavailable_paths,
    }
}

/// Inspects a target file and finds paths to the same filesystem object under
/// `root`. Matching uses filesystem identity, so files with identical content
/// but different identities are ignored. Symbolic links are excluded from
/// traversal and are not accepted as the target. The report includes logical
/// size and the system link count, but does not estimate or promise
/// reclaimable space.
pub fn inspect(target: impl AsRef<Path>, root: impl AsRef<Path>) -> io::Result<HardlinkInspection> {
    let inventory = crate::scan_inventory(root)?;
    let root = inventory.root;
    let target = target.as_ref();
    let target_metadata = fs::symlink_metadata(target)?;
    if !target_metadata.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("目标路径不是普通文件: {}", target.display()),
        ));
    }
    let target = fs::canonicalize(target)?;
    let target_identity = file_identity(&target_metadata);
    let target_identity_available = target_identity.is_some();
    let system_link_count = target_identity
        .as_ref()
        .and_then(|(_, link_count)| *link_count);
    let collected = collect(&inventory.files, inventory.incomplete_directories);
    let matching_paths = target_identity
        .as_ref()
        .and_then(|(identity, _)| collected.paths_by_identity.get(identity))
        .map(|observed| observed.paths.clone())
        .unwrap_or_default();
    let mut matching_paths = matching_paths;
    matching_paths.sort();
    let links_not_found_under_root =
        system_link_count.map(|link_count| link_count.saturating_sub(matching_paths.len() as u64));
    let search_may_be_incomplete = !collected.incomplete_directories.is_empty()
        || !collected.identity_unavailable_paths.is_empty()
        || !target_identity_available;

    Ok(HardlinkInspection {
        root,
        target,
        logical_size: target_metadata.len(),
        allocated_size: crate::allocated_size(&target_metadata),
        system_link_count,
        matching_paths,
        links_not_found_under_root,
        incomplete_directories: collected.incomplete_directories,
        identity_unavailable_paths: collected.identity_unavailable_paths,
        search_may_be_incomplete,
    })
}

struct CollectedFiles {
    paths_by_identity: HashMap<FileIdentity, ObservedFile>,
    incomplete_directories: Vec<PathBuf>,
    identity_unavailable_paths: Vec<PathBuf>,
}

fn collect(files: &[crate::FileEntry], mut incomplete_directories: Vec<PathBuf>) -> CollectedFiles {
    let mut collected = CollectedFiles {
        paths_by_identity: HashMap::new(),
        incomplete_directories: Vec::new(),
        identity_unavailable_paths: Vec::new(),
    };
    for file in files {
        let metadata = match fs::metadata(&file.path) {
            Ok(metadata) => metadata,
            Err(_) => {
                if let Some(parent) = file.path.parent() {
                    incomplete_directories.push(parent.to_path_buf());
                }
                continue;
            }
        };
        let Some((identity, system_link_count)) = file_identity(&metadata) else {
            collected.identity_unavailable_paths.push(file.path.clone());
            continue;
        };
        let observed = collected.paths_by_identity.entry(identity).or_default();
        if observed.paths.is_empty() {
            observed.logical_size = metadata.len();
            observed.unique_allocated_size = crate::allocated_size(&metadata);
            observed.system_link_count = system_link_count;
        }
        observed.paths.push(file.path.clone());
    }
    collected.incomplete_directories = incomplete_directories;
    collected.incomplete_directories.sort();
    collected.incomplete_directories.dedup();
    collected.identity_unavailable_paths.sort();
    collected
}

#[derive(Default)]
struct ObservedFile {
    logical_size: u64,
    unique_allocated_size: Option<u64>,
    system_link_count: Option<u64>,
    paths: Vec<PathBuf>,
}

#[derive(Eq, Hash, PartialEq)]
struct FileIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(windows)]
    volume: u32,
    #[cfg(windows)]
    index: u64,
}

#[cfg(unix)]
fn file_identity(metadata: &Metadata) -> Option<(FileIdentity, Option<u64>)> {
    use std::os::unix::fs::MetadataExt;
    Some((
        FileIdentity {
            device: metadata.dev(),
            inode: metadata.ino(),
        },
        Some(metadata.nlink()),
    ))
}

#[cfg(windows)]
fn file_identity(metadata: &Metadata) -> Option<(FileIdentity, Option<u64>)> {
    use std::os::windows::fs::MetadataExt;
    let identity = FileIdentity {
        volume: metadata.volume_serial_number()?,
        index: metadata.file_index()?,
    };
    Some((identity, metadata.number_of_links().map(u64::from)))
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_: &Metadata) -> Option<(FileIdentity, Option<u64>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::{inspect, scan};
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
                "spacehound-hardlink-test-{}-{id}",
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
    fn groups_same_file_paths_and_reports_size_and_system_link_count() {
        let temp = TempDir::new();
        let root = temp.0.join("scan");
        let nested = root.join("nested");
        let outside = temp.0.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let original = root.join("original.bin");
        fs::write(&original, b"same content").unwrap();
        let nested_link = nested.join("alias.bin");
        fs::hard_link(&original, &nested_link).unwrap();
        fs::hard_link(&original, outside.join("outside-link.bin")).unwrap();
        fs::write(temp.0.join("independent-copy.bin"), b"same content").unwrap();

        let report = scan(&root).unwrap();
        assert_eq!(report.groups.len(), 1);
        let group = &report.groups[0];
        assert_eq!(group.logical_size, 12);
        assert_eq!(group.observed_link_count, 2);
        assert_eq!(group.paths, [nested_link, original]);
        assert_eq!(group.system_link_count, Some(3));
        assert_eq!(group.links_not_found_under_root, Some(1));
        assert_eq!(
            group.unique_allocated_size,
            crate::allocated_size(&fs::metadata(&group.paths[0]).unwrap())
        );
        assert!(report.incomplete_directories.is_empty());
        assert!(!report.search_may_be_incomplete());
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_or_report_symbolic_links() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new();
        let target = temp.0.join("target.bin");
        fs::write(&target, b"target").unwrap();
        symlink(&target, temp.0.join("file-link.bin")).unwrap();
        symlink(&temp.0, temp.0.join("directory-link")).unwrap();

        let report = scan(&temp.0).unwrap();
        assert!(report.groups.is_empty());
        assert_eq!(report.identity_unavailable_paths.len(), 0);
        assert!(!report.search_may_be_incomplete());
    }

    #[test]
    fn rejects_a_file_as_scan_root() {
        let temp = TempDir::new();
        let file = temp.0.join("file.bin");
        fs::write(&file, b"file").unwrap();

        let error = scan(&file).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn inspects_one_path_inside_root_for_a_target_outside_root() {
        let temp = TempDir::new();
        let root = temp.0.join("scan");
        fs::create_dir_all(&root).unwrap();
        let target = temp.0.join("target.bin");
        let matching_path = root.join("alias.bin");
        fs::write(&target, b"same content").unwrap();
        fs::hard_link(&target, &matching_path).unwrap();
        fs::write(root.join("independent-copy.bin"), b"same content").unwrap();

        let report = inspect(&target, &root).unwrap();
        assert_eq!(report.logical_size, 12);
        assert_eq!(report.system_link_count, Some(2));
        assert_eq!(report.matching_paths, [matching_path]);
        assert_eq!(report.links_not_found_under_root, Some(1));
        assert!(!report.search_may_be_incomplete);
    }

    #[test]
    fn includes_a_single_target_path_found_under_root() {
        let temp = TempDir::new();
        let target = temp.0.join("target.bin");
        fs::write(&target, b"only path").unwrap();

        let report = inspect(&target, &temp.0).unwrap();
        assert_eq!(report.matching_paths, [target]);
        assert_eq!(report.system_link_count, Some(1));
        assert_eq!(report.links_not_found_under_root, Some(0));
        assert!(!report.search_may_be_incomplete);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symbolic_link_as_target() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new();
        let target = temp.0.join("target.bin");
        let link = temp.0.join("target-link.bin");
        fs::write(&target, b"target").unwrap();
        symlink(&target, &link).unwrap();

        let error = inspect(&link, &temp.0).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
}
