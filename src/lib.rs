use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub mod archive_candidates;
pub mod directory_compare;
pub mod directory_usage;
pub mod duplicate_files;
pub mod empty_folder_finder;
pub mod file_age;
pub mod filetype_map;
pub mod filetype_usage;
pub mod folder_treemap;
pub mod growth_compare;
pub mod hardlink_inspect;
pub mod large_file_review;
pub mod open_deleted;
pub mod orbit_filter;
pub mod pass_windows;
pub mod scan_report;
pub mod snapshots;
pub mod stale_large_files;
pub mod target_scan_diff;
pub mod web;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub size: u64,
    pub allocated_size: Option<u64>,
    pub modified: SystemTime,
}

pub(crate) fn allocated_size(metadata: &fs::Metadata) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(metadata.blocks().saturating_mul(512))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Some(metadata.allocation_size())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        None
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateGroup {
    /// Logical size of each file path in the group.
    pub size: u64,
    /// Files with byte-for-byte identical contents, ordered by path.
    pub files: Vec<FileEntry>,
    /// Filesystem identities represented by the paths in `files`.
    pub file_identities: Vec<DuplicateFileIdentity>,
    /// Total logical bytes represented by all paths in this group.
    pub duplicate_bytes: u64,
    /// Estimated logical bytes made reclaimable by retaining one physical copy.
    /// The estimate uses known filesystem identities and hard-link counts. It is
    /// zero when those identities cannot be determined reliably.
    pub reclaimable_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateFileIdentity {
    /// Paths in this duplicate group that refer to the same filesystem object.
    pub paths: Vec<PathBuf>,
    /// System-wide hard-link count, when provided by the filesystem.
    pub system_links: Option<u64>,
}

impl DuplicateFileIdentity {
    pub fn relation_label(&self) -> String {
        let Some(system_links) = self.system_links else {
            return "文件身份未知，无法确认硬链接关系".to_owned();
        };
        let scanned_paths = self.paths.len() as u64;
        if self.paths.len() > 1 {
            let mut label = format!("硬链接：本组内 {} 个路径指向同一文件", self.paths.len());
            if system_links > scanned_paths {
                label.push_str(&format!(
                    "；系统链接数 {system_links}，另有 {} 个链接路径未在本次扫描中确认（可能位于扫描范围外或未完整读取位置）",
                    system_links - scanned_paths
                ));
            } else {
                label.push_str(&format!("；系统链接数 {system_links}"));
            }
            label
        } else if system_links > scanned_paths {
            format!(
                "本组内仅见 1 个路径；系统链接数 {system_links}，其他链接路径未在本次扫描中确认（可能位于扫描范围外或未完整读取位置）"
            )
        } else {
            "独立文件（本组内未发现其他硬链接路径）".to_owned()
        }
    }
}

impl DuplicateGroup {
    pub fn identity_for_path(&self, path: &Path) -> Option<&DuplicateFileIdentity> {
        self.file_identities.iter().find(|identity| {
            identity
                .paths
                .iter()
                .any(|identity_path| identity_path == path)
        })
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TypeStat {
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ScanReport {
    pub root: PathBuf,
    pub excluded_directories: Vec<PathBuf>,
    pub files: Vec<FileEntry>,
    pub directories: Vec<PathBuf>,
    /// Directories whose contents could not be enumerated completely.
    pub incomplete_directories: Vec<PathBuf>,
    pub dir_sizes: BTreeMap<PathBuf, u64>,
    /// Filesystem-reported allocated bytes per directory, deduplicated by file identity.
    /// A value is unknown when allocation data or a complete directory listing is unavailable.
    pub allocated_dir_sizes: BTreeMap<PathBuf, Option<u64>>,
    pub total_bytes: u64,
    pub type_stats: BTreeMap<String, TypeStat>,
    pub largest_files: Vec<FileEntry>,
    pub duplicate_groups: Vec<DuplicateGroup>,
}

impl ScanReport {
    /// Sum the logical bytes represented by all duplicate paths.
    pub fn duplicate_bytes(&self) -> u64 {
        self.duplicate_groups.iter().fold(0_u64, |total, group| {
            total.saturating_add(group.duplicate_bytes)
        })
    }

    /// Sum the estimated logical bytes reclaimable across duplicate groups.
    pub fn reclaimable_bytes(&self) -> u64 {
        self.duplicate_groups.iter().fold(0_u64, |total, group| {
            total.saturating_add(group.reclaimable_bytes)
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScanScope {
    pub root: PathBuf,
    pub excluded_directories: Vec<PathBuf>,
}

pub(crate) struct FileInventory {
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
    pub directories: Vec<PathBuf>,
    pub incomplete_directories: Vec<PathBuf>,
    pub dir_sizes: BTreeMap<PathBuf, u64>,
    pub allocated_dir_sizes: BTreeMap<PathBuf, Option<u64>>,
}

/// Recursively scans a directory without following symbolic links.
///
/// File sizes are collected first, then files of equal size are hashed with
/// BLAKE3 so that duplicate detection only reads possible candidates.
pub fn scan(root: impl AsRef<Path>) -> io::Result<ScanReport> {
    scan_with_exclusions(root, &[])
}

pub fn resolve_scan_scope(root: impl AsRef<Path>, exclusions: &[PathBuf]) -> io::Result<ScanScope> {
    let root = fs::canonicalize(root)?;
    if !fs::metadata(&root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("扫描路径不是目录: {}", root.display()),
        ));
    }

    let mut excluded_directories = Vec::with_capacity(exclusions.len());
    for exclusion in exclusions {
        let path = if exclusion.is_absolute() {
            exclusion.clone()
        } else {
            root.join(exclusion)
        };
        let path = fs::canonicalize(path)?;
        if path == root {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "不能排除扫描根目录本身",
            ));
        }
        if !path.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("排除目录不在扫描根目录内: {}", path.display()),
            ));
        }
        if !fs::metadata(&path)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("排除路径不是目录: {}", path.display()),
            ));
        }
        excluded_directories.push(path);
    }
    excluded_directories.sort();
    excluded_directories.dedup();

    Ok(ScanScope {
        root,
        excluded_directories,
    })
}

pub fn scan_with_exclusions(
    root: impl AsRef<Path>,
    exclusions: &[PathBuf],
) -> io::Result<ScanReport> {
    let scope = resolve_scan_scope(root, exclusions)?;
    let inventory = scan_inventory_for_scope(&scope)?;
    let FileInventory {
        root,
        mut files,
        mut directories,
        mut incomplete_directories,
        dir_sizes,
        allocated_dir_sizes,
    } = inventory;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    directories.sort();
    incomplete_directories.sort();
    incomplete_directories.dedup();
    let total_bytes = files.iter().map(|file| file.size).sum();

    let mut type_stats = BTreeMap::<String, TypeStat>::new();
    for file in &files {
        let extension = file
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .filter(|ext| !ext.is_empty())
            .map(|ext| format!(".{}", ext.to_lowercase()))
            .unwrap_or_else(|| "[无扩展名]".to_owned());
        let stat = type_stats.entry(extension).or_default();
        stat.files += 1;
        stat.bytes += file.size;
    }

    let mut largest_files = files.clone();
    largest_files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    largest_files.truncate(10);

    let duplicate_groups = find_duplicates(&files)?;

    Ok(ScanReport {
        root,
        excluded_directories: scope.excluded_directories,
        files,
        directories,
        incomplete_directories,
        dir_sizes,
        allocated_dir_sizes,
        total_bytes,
        type_stats,
        largest_files,
        duplicate_groups,
    })
}

pub(crate) fn scan_inventory(root: impl AsRef<Path>) -> io::Result<FileInventory> {
    let scope = resolve_scan_scope(root, &[])?;
    scan_inventory_for_scope(&scope)
}

fn scan_inventory_for_scope(scope: &ScanScope) -> io::Result<FileInventory> {
    let root = scope.root.clone();
    let snapshot_store = crate::snapshots::store_dir(&root)
        .ok()
        .filter(|directory| directory.starts_with(&root));
    let mut context = WalkContext::new(snapshot_store.as_deref(), &scope.excluded_directories);
    context.walk(&root)?;
    let WalkContext {
        files,
        directories,
        incomplete_directories,
        dir_sizes,
        allocated_dir_sizes,
        ..
    } = context;

    Ok(FileInventory {
        root,
        files,
        directories,
        incomplete_directories,
        dir_sizes,
        allocated_dir_sizes,
    })
}

#[derive(Eq, Hash, PartialEq)]
enum AllocatedFileIdentity {
    Filesystem(FileIdentity),
}

struct WalkSummary {
    logical_size: u64,
    allocated_files: HashMap<AllocatedFileIdentity, u64>,
    allocated_complete: bool,
}

struct WalkContext<'a> {
    snapshot_store: Option<&'a Path>,
    excluded_directories: &'a [PathBuf],
    files: Vec<FileEntry>,
    directories: Vec<PathBuf>,
    incomplete_directories: Vec<PathBuf>,
    dir_sizes: BTreeMap<PathBuf, u64>,
    allocated_dir_sizes: BTreeMap<PathBuf, Option<u64>>,
}

impl<'a> WalkContext<'a> {
    fn new(snapshot_store: Option<&'a Path>, excluded_directories: &'a [PathBuf]) -> Self {
        Self {
            snapshot_store,
            excluded_directories,
            files: Vec::new(),
            directories: Vec::new(),
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::new(),
            allocated_dir_sizes: BTreeMap::new(),
        }
    }

    fn walk(&mut self, directory: &Path) -> io::Result<WalkSummary> {
        self.directories.push(directory.to_path_buf());
        let mut summary = WalkSummary {
            logical_size: 0,
            allocated_files: HashMap::new(),
            allocated_complete: true,
        };

        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(_) => {
                self.incomplete_directories.push(directory.to_path_buf());
                self.dir_sizes.insert(directory.to_path_buf(), 0);
                self.allocated_dir_sizes
                    .insert(directory.to_path_buf(), None);
                summary.allocated_complete = false;
                return Ok(summary);
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    self.incomplete_directories.push(directory.to_path_buf());
                    summary.allocated_complete = false;
                    continue;
                }
            };
            let path = entry.path();
            if Some(path.as_path()) == self.snapshot_store
                || self.excluded_directories.binary_search(&path).is_ok()
            {
                continue;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => {
                    self.incomplete_directories.push(directory.to_path_buf());
                    summary.allocated_complete = false;
                    continue;
                }
            };
            if file_type.is_dir() {
                let child = self.walk(&path)?;
                summary.logical_size = summary.logical_size.saturating_add(child.logical_size);
                summary.allocated_complete &= child.allocated_complete;
                for (identity, allocated_size) in child.allocated_files {
                    summary
                        .allocated_files
                        .entry(identity)
                        .or_insert(allocated_size);
                }
            } else if file_type.is_file() {
                let metadata = match entry.metadata() {
                    Ok(metadata) => metadata,
                    Err(_) => {
                        self.incomplete_directories.push(directory.to_path_buf());
                        summary.allocated_complete = false;
                        continue;
                    }
                };
                let modified = match metadata.modified() {
                    Ok(modified) => modified,
                    Err(_) => {
                        self.incomplete_directories.push(directory.to_path_buf());
                        summary.allocated_complete = false;
                        continue;
                    }
                };
                let file_size = metadata.len();
                let file_allocated_size = allocated_size(&metadata);
                self.files.push(FileEntry {
                    path: path.clone(),
                    size: file_size,
                    allocated_size: file_allocated_size,
                    modified,
                });
                summary.logical_size = summary.logical_size.saturating_add(file_size);
                if let Some(allocated_size) = file_allocated_size {
                    if let Some(identity) = allocated_file_identity(&metadata) {
                        summary
                            .allocated_files
                            .entry(identity)
                            .or_insert(allocated_size);
                    } else {
                        summary.allocated_complete = false;
                    }
                } else {
                    summary.allocated_complete = false;
                }
            }
        }

        self.dir_sizes
            .insert(directory.to_path_buf(), summary.logical_size);
        let allocated_size = summary.allocated_complete.then(|| {
            summary
                .allocated_files
                .values()
                .fold(0_u64, |total, size| total.saturating_add(*size))
        });
        self.allocated_dir_sizes
            .insert(directory.to_path_buf(), allocated_size);
        Ok(summary)
    }
}

#[cfg(unix)]
fn allocated_file_identity(metadata: &fs::Metadata) -> Option<AllocatedFileIdentity> {
    use std::os::unix::fs::MetadataExt;
    Some(AllocatedFileIdentity::Filesystem(FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        identity_known: true,
        links: 0,
    }))
}

#[cfg(windows)]
fn allocated_file_identity(metadata: &fs::Metadata) -> Option<AllocatedFileIdentity> {
    use std::os::windows::fs::MetadataExt;
    match (metadata.volume_serial_number(), metadata.file_index()) {
        (Some(volume), Some(index)) => Some(AllocatedFileIdentity::Filesystem(FileIdentity {
            volume,
            index,
            fallback_path: None,
            identity_known: true,
            links: 0,
        })),
        _ => None,
    }
}

#[cfg(not(any(unix, windows)))]
fn allocated_file_identity(_: &fs::Metadata) -> Option<AllocatedFileIdentity> {
    None
}

fn find_duplicates(files: &[FileEntry]) -> io::Result<Vec<DuplicateGroup>> {
    let mut by_size = BTreeMap::<u64, Vec<&FileEntry>>::new();
    for file in files {
        by_size.entry(file.size).or_default().push(file);
    }

    let mut by_content = HashMap::<(u64, blake3::Hash), Vec<FileEntry>>::new();
    for (size, candidates) in by_size.into_iter().filter(|(_, files)| files.len() > 1) {
        for file in candidates {
            by_content
                .entry((size, hash_file(&file.path)?))
                .or_default()
                .push(file.clone());
        }
    }

    let mut groups = Vec::new();
    for ((size, _), candidates) in by_content {
        for mut files in partition_content_matches(candidates, size)? {
            if files.len() < 2 {
                continue;
            }
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let mut paths_by_file = HashMap::<FileIdentity, Vec<PathBuf>>::new();
            for file in &files {
                paths_by_file
                    .entry(file_identity(&file.path)?)
                    .or_default()
                    .push(file.path.clone());
            }
            let mut file_identities = paths_by_file
                .into_iter()
                .map(|(identity, paths)| DuplicateFileIdentity {
                    paths,
                    system_links: identity.identity_known.then_some(identity.links),
                })
                .collect::<Vec<_>>();
            file_identities.sort_by(|left, right| left.paths[0].cmp(&right.paths[0]));
            let identities_known = file_identities
                .iter()
                .all(|identity| identity.system_links.is_some());
            let reclaimable_bytes = if identities_known {
                let reclaimable_copies = file_identities
                    .iter()
                    .filter(|identity| identity.system_links == Some(identity.paths.len() as u64))
                    .count();
                let has_outside_links = file_identities
                    .iter()
                    .any(|identity| identity.system_links.unwrap() > identity.paths.len() as u64);
                size.saturating_mul(
                    reclaimable_copies.saturating_sub(usize::from(!has_outside_links)) as u64,
                )
            } else {
                0
            };
            groups.push(DuplicateGroup {
                size,
                duplicate_bytes: size.saturating_mul(files.len() as u64),
                reclaimable_bytes,
                files,
                file_identities,
            });
        }
    }
    groups.sort_by(|a, b| {
        b.reclaimable_bytes
            .cmp(&a.reclaimable_bytes)
            .then_with(|| b.duplicate_bytes.cmp(&a.duplicate_bytes))
            .then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
    Ok(groups)
}

/// Split one size-and-hash bucket into byte-for-byte equal content groups.
/// Hashes are a candidate filter and do not establish content equality by themselves.
fn partition_content_matches(
    mut candidates: Vec<FileEntry>,
    size: u64,
) -> io::Result<Vec<Vec<FileEntry>>> {
    candidates.sort_by(|left, right| left.path.cmp(&right.path));
    let mut groups = Vec::<Vec<FileEntry>>::new();
    for candidate in candidates {
        let mut matching_group = None;
        for (index, group) in groups.iter().enumerate() {
            if files_have_equal_content(&candidate.path, &group[0].path, size)? {
                matching_group = Some(index);
                break;
            }
        }
        if let Some(index) = matching_group {
            groups[index].push(candidate);
        } else {
            groups.push(vec![candidate]);
        }
    }
    Ok(groups)
}

fn files_have_equal_content(left: &Path, right: &Path, expected_size: u64) -> io::Result<bool> {
    let mut left = File::open(left)?;
    let mut right = File::open(right)?;
    if left.metadata()?.len() != expected_size || right.metadata()?.len() != expected_size {
        return Ok(false);
    }

    let mut left_buffer = [0_u8; 64 * 1024];
    let mut right_buffer = [0_u8; 64 * 1024];
    let mut remaining = expected_size;
    while remaining > 0 {
        let chunk_size = remaining.min(left_buffer.len() as u64) as usize;
        if !read_exact_or_eof(&mut left, &mut left_buffer[..chunk_size])?
            || !read_exact_or_eof(&mut right, &mut right_buffer[..chunk_size])?
        {
            return Ok(false);
        }
        if left_buffer[..chunk_size] != right_buffer[..chunk_size] {
            return Ok(false);
        }
        remaining -= chunk_size as u64;
    }

    let mut trailing_byte = [0_u8; 1];
    Ok(left.read(&mut trailing_byte)? == 0 && right.read(&mut trailing_byte)? == 0)
}

fn read_exact_or_eof(reader: &mut File, buffer: &mut [u8]) -> io::Result<bool> {
    match reader.read_exact(buffer) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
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
    #[cfg(windows)]
    fallback_path: Option<PathBuf>,
    #[cfg(not(any(unix, windows)))]
    path: PathBuf,
    identity_known: bool,
    links: u64,
}

#[cfg(unix)]
fn file_identity(path: &Path) -> io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::metadata(path)?;
    Ok(FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        identity_known: true,
        links: metadata.nlink(),
    })
}

#[cfg(windows)]
fn file_identity(path: &Path) -> io::Result<FileIdentity> {
    use std::os::windows::fs::MetadataExt;
    let metadata = fs::metadata(path)?;
    match (
        metadata.volume_serial_number(),
        metadata.file_index(),
        metadata.number_of_links(),
    ) {
        (Some(volume), Some(index), Some(links)) => Ok(FileIdentity {
            volume,
            index,
            fallback_path: None,
            identity_known: true,
            links: u64::from(links),
        }),
        _ => Ok(FileIdentity {
            volume: 0,
            index: 0,
            fallback_path: Some(fs::canonicalize(path)?),
            identity_known: false,
            links: 0,
        }),
    }
}

#[cfg(not(any(unix, windows)))]
fn file_identity(path: &Path) -> io::Result<FileIdentity> {
    Ok(FileIdentity {
        path: fs::canonicalize(path)?,
        identity_known: false,
        links: 0,
    })
}

fn hash_file(path: &Path) -> io::Result<blake3::Hash> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::{
        partition_content_matches, resolve_scan_scope, scan, scan_with_exclusions, FileEntry,
    };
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
            let path =
                std::env::temp_dir().join(format!("spacehound-test-{}-{id}", std::process::id()));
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
    fn scans_real_files_and_finds_content_duplicates() {
        let temp = TempDir::new();
        let a = temp.0.join("a");
        let b = temp.0.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("demo.txt"), b"spacehound-test").unwrap();
        fs::write(b.join("demo.txt"), b"spacehound-test").unwrap();
        fs::write(b.join("other.bin"), b"different").unwrap();

        let report = scan(&temp.0).unwrap();
        assert_eq!(report.files.len(), 3);
        for file in &report.files {
            assert_eq!(
                file.modified,
                fs::metadata(&file.path).unwrap().modified().unwrap()
            );
        }
        assert_eq!(report.total_bytes, 39);
        assert_eq!(report.dir_sizes[&temp.0.join("a")], 15);
        assert_eq!(report.duplicate_groups.len(), 1);
        assert_eq!(report.duplicate_groups[0].files.len(), 2);
        assert_eq!(report.duplicate_groups[0].duplicate_bytes, 30);
        assert_eq!(report.duplicate_groups[0].reclaimable_bytes, 15);
        assert_eq!(report.duplicate_bytes(), 30);
        assert_eq!(report.reclaimable_bytes(), 15);
        assert_eq!(report.type_stats[".txt"].files, 2);
        assert!(report.excluded_directories.is_empty());
    }

    #[test]
    fn equal_hash_candidates_are_partitioned_by_exact_content() {
        let temp = TempDir::new();
        let contents = [
            ("a-copy.txt", b"same bytes".as_slice()),
            ("a-original.txt", b"same bytes".as_slice()),
            ("b-copy.txt", b"other text".as_slice()),
            ("b-original.txt", b"other text".as_slice()),
        ];
        let candidates = contents
            .iter()
            .map(|(name, bytes)| {
                let path = temp.0.join(name);
                fs::write(&path, bytes).unwrap();
                let metadata = fs::metadata(&path).unwrap();
                FileEntry {
                    path,
                    size: metadata.len(),
                    allocated_size: None,
                    modified: metadata.modified().unwrap(),
                }
            })
            .collect();

        // All files are passed as if their hashes collided. Only exact matches
        // should remain in the same content group.
        let groups = partition_content_matches(candidates, 10).unwrap();
        assert_eq!(groups.len(), 2);
        let group_names: Vec<Vec<String>> = groups
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|file| {
                        file.path
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            group_names,
            [
                vec!["a-copy.txt".to_owned(), "a-original.txt".to_owned()],
                vec!["b-copy.txt".to_owned(), "b-original.txt".to_owned()],
            ]
        );
    }

    #[test]
    fn empty_files_with_equal_contents_form_a_duplicate_group() {
        let temp = TempDir::new();
        fs::write(temp.0.join("empty-a"), []).unwrap();
        fs::write(temp.0.join("empty-b"), []).unwrap();

        let report = scan(&temp.0).unwrap();
        assert_eq!(report.duplicate_groups.len(), 1);
        assert_eq!(report.duplicate_groups[0].size, 0);
        assert_eq!(report.duplicate_groups[0].files.len(), 2);
        assert_eq!(report.duplicate_bytes(), 0);
        assert_eq!(report.reclaimable_bytes(), 0);
    }

    #[test]
    fn excluded_directories_are_normalized_deduplicated_and_pruned() {
        let temp = TempDir::new();
        let excluded = temp.0.join("excluded");
        fs::create_dir_all(excluded.join("nested")).unwrap();
        fs::create_dir_all(temp.0.join("included")).unwrap();
        fs::write(excluded.join("secret.txt"), b"hidden").unwrap();
        fs::write(excluded.join("nested/also-secret.txt"), b"hidden").unwrap();
        fs::write(temp.0.join("included/visible.txt"), b"visible").unwrap();

        let report = scan_with_exclusions(
            &temp.0,
            &[
                PathBuf::from("excluded/../excluded"),
                PathBuf::from("excluded"),
            ],
        )
        .unwrap();
        let expected_excluded = fs::canonicalize(excluded).unwrap();

        assert_eq!(
            report.excluded_directories.as_slice(),
            std::slice::from_ref(&expected_excluded)
        );
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].path, temp.0.join("included/visible.txt"));
        assert!(!report.directories.contains(&expected_excluded));
        assert_eq!(report.total_bytes, 7);
        assert_eq!(report.dir_sizes[&report.root], 7);
    }

    #[test]
    fn scan_scope_rejects_root_file_and_outside_exclusions() {
        let temp = TempDir::new();
        let root = temp.0.join("root");
        let outside = temp.0.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("file.txt"), b"file").unwrap();

        assert!(resolve_scan_scope(&root, &[PathBuf::from(".")]).is_err());
        assert!(resolve_scan_scope(&root, &[PathBuf::from("file.txt")]).is_err());
        assert!(resolve_scan_scope(&root, &[outside]).is_err());
        assert!(resolve_scan_scope(&root, &[PathBuf::from("missing")]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn allocated_directory_totals_deduplicate_hard_links_per_subtree() {
        use std::os::unix::fs::MetadataExt;

        let temp = TempDir::new();
        let left = temp.0.join("left");
        let right = temp.0.join("right");
        fs::create_dir(&left).unwrap();
        fs::create_dir(&right).unwrap();
        let original = left.join("shared.bin");
        let same_subtree_alias = left.join("shared-link.bin");
        let other_subtree_alias = right.join("shared-link.bin");
        let unique = right.join("unique.bin");
        fs::write(&original, vec![b'x'; 8193]).unwrap();
        fs::hard_link(&original, &same_subtree_alias).unwrap();
        fs::hard_link(&original, &other_subtree_alias).unwrap();
        fs::write(&unique, b"unique file").unwrap();

        let original_allocated = fs::metadata(&original).unwrap().blocks() * 512;
        let unique_allocated = fs::metadata(&unique).unwrap().blocks() * 512;
        let report = scan(&temp.0).unwrap();
        let root = report.root.clone();

        assert_eq!(report.dir_sizes[&root], 8193 * 3 + 11);
        assert_eq!(report.dir_sizes[&left], 8193 * 2);
        assert_eq!(report.dir_sizes[&right], 8193 + 11);
        assert_eq!(
            report.allocated_dir_sizes[&root],
            Some(original_allocated + unique_allocated)
        );
        assert_eq!(report.allocated_dir_sizes[&left], Some(original_allocated));
        assert_eq!(
            report.allocated_dir_sizes[&right],
            Some(original_allocated + unique_allocated)
        );
    }

    #[test]
    fn duplicate_groups_sort_by_reclaimable_bytes_then_size_and_path() {
        let temp = TempDir::new();
        for name in ["z-top-1", "z-top-2", "z-top-3"] {
            fs::write(temp.0.join(name), b"top!").unwrap();
        }
        for name in ["a-tie-1", "a-tie-2"] {
            fs::write(temp.0.join(name), b"abcdef").unwrap();
        }
        for name in ["b-tie-1", "b-tie-2"] {
            fs::write(temp.0.join(name), b"ghijkl").unwrap();
        }
        for name in ["c-low-1", "c-low-2", "c-low-3"] {
            fs::write(temp.0.join(name), b"xyz").unwrap();
        }

        let report = scan(&temp.0).unwrap();
        let first_paths: Vec<_> = report
            .duplicate_groups
            .iter()
            .map(|group| {
                group.files[0]
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(first_paths, ["z-top-1", "a-tie-1", "b-tie-1", "c-low-1"]);
        assert_eq!(report.duplicate_groups[0].reclaimable_bytes, 8);
        assert_eq!(report.duplicate_groups[1].duplicate_bytes, 12);
        assert_eq!(report.duplicate_groups[2].duplicate_bytes, 12);
        assert_eq!(report.duplicate_groups[3].duplicate_bytes, 9);
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_are_not_counted_as_reclaimable_bytes() {
        let temp = TempDir::new();
        let original = temp.0.join("original.bin");
        fs::write(&original, b"same bytes").unwrap();
        fs::hard_link(&original, temp.0.join("hard-link.bin")).unwrap();
        fs::write(temp.0.join("independent-copy.bin"), b"same bytes").unwrap();

        let report = scan(&temp.0).unwrap();
        let group = &report.duplicate_groups[0];
        assert_eq!(group.files.len(), 3);
        assert_eq!(group.duplicate_bytes, 30);
        assert_eq!(group.reclaimable_bytes, 10);
    }

    #[cfg(unix)]
    #[test]
    fn outside_hard_links_are_not_counted_as_reclaimable_bytes() {
        let temp = TempDir::new();
        let root = temp.0.join("scan");
        let outside = temp.0.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let original = root.join("original.bin");
        let copy = root.join("copy.bin");
        fs::write(&original, b"same content").unwrap();
        fs::hard_link(&original, outside.join("outside-link.bin")).unwrap();
        fs::write(&copy, b"same content").unwrap();

        let report = scan(&root).unwrap();
        let group = &report.duplicate_groups[0];
        assert_eq!(group.duplicate_bytes, 24);
        assert_eq!(group.reclaimable_bytes, 12);

        fs::hard_link(&copy, outside.join("outside-copy-link.bin")).unwrap();
        let report = scan(&root).unwrap();
        assert_eq!(report.duplicate_groups[0].reclaimable_bytes, 0);
    }
}
