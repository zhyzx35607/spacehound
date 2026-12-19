use crate::{FileEntry, ScanReport};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_FILE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

const MAGIC_V1: &[u8] = b"SPACEHOUND-SNAPSHOT\0\x01";
const MAGIC_V2: &[u8] = b"SPACEHOUND-SNAPSHOT\0\x02";
const MAGIC_V3: &[u8] = b"SPACEHOUND-SNAPSHOT\0\x03";
const MAGIC_V4: &[u8] = b"SPACEHOUND-SNAPSHOT\0\x04";
const MAX_PATH_BYTES: u32 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub root: PathBuf,
    pub captured_at: u64,
    pub files: Vec<FileEntry>,
    pub directories: Vec<PathBuf>,
    pub incomplete_directories: Vec<PathBuf>,
}

impl Snapshot {
    /// Builds a snapshot from the scan result, recording the current Unix time.
    pub fn from_report(report: &ScanReport) -> Self {
        Self {
            root: report.root.clone(),
            captured_at: unix_time(),
            files: report.files.clone(),
            directories: report.directories.clone(),
            incomplete_directories: report.incomplete_directories.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NamedSnapshot {
    pub name: String,
    pub path: PathBuf,
    pub captured_at: u64,
    pub files: usize,
    pub total_bytes: u64,
}

/// Stores a scan result in the platform-local v4 snapshot format.
pub fn save(report: &ScanReport, path: impl AsRef<Path>) -> io::Result<()> {
    save_snapshot(&Snapshot::from_report(report), path)
}

/// Writes a snapshot. Paths are stored relative to the scan root for files.
pub fn save_snapshot(snapshot: &Snapshot, path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    validate_snapshot_paths(snapshot)?;
    let mut entries = snapshot
        .files
        .iter()
        .map(|file| {
            let relative = file
                .path
                .strip_prefix(&snapshot.root)
                .map_err(|_| invalid_snapshot("快照文件路径不在扫描根目录内"))?;
            validate_relative_path(relative)?;
            Ok((
                relative.to_path_buf(),
                file.size,
                file.allocated_size,
                file.modified,
            ))
        })
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort_by(|left, right| left.0.cmp(&right.0));

    let mut directories = snapshot.directories.clone();
    directories.sort();
    directories.dedup();
    let mut incomplete_directories = snapshot.incomplete_directories.clone();
    incomplete_directories.sort();
    incomplete_directories.dedup();

    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "快照文件路径缺少文件名"))?;
    let mut temporary_name = file_name.to_os_string();
    temporary_name.push(format!(
        ".{}.{}.{}.tmp",
        std::process::id(),
        unix_time_nanos(),
        TEMP_FILE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary_path = parent.join(temporary_name);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary_path)?;

    let result = (|| {
        let mut writer = BufWriter::new(file);
        writer.write_all(MAGIC_V4)?;
        writer.write_all(&[platform_tag()])?;
        write_path(&mut writer, &snapshot.root)?;
        writer.write_all(&snapshot.captured_at.to_le_bytes())?;
        write_paths(&mut writer, &directories)?;
        write_paths(&mut writer, &incomplete_directories)?;
        writer.write_all(&(entries.len() as u64).to_le_bytes())?;
        for (relative, size, allocated_size, modified) in entries {
            let bytes = encode_path(&relative);
            write_length(&mut writer, bytes.len())?;
            writer.write_all(&size.to_le_bytes())?;
            writer.write_all(&system_time_nanos(modified).to_le_bytes())?;
            match allocated_size {
                Some(allocated_size) => {
                    writer.write_all(&[1])?;
                    writer.write_all(&allocated_size.to_le_bytes())?;
                }
                None => writer.write_all(&[0])?,
            }
            writer.write_all(&bytes)?;
        }
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        fs::hard_link(&temporary_path, path).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("快照文件已存在：{}", path.display()),
                )
            } else {
                error
            }
        })
    })();
    let _ = fs::remove_file(&temporary_path);
    if result.is_ok() {
        Ok(())
    } else {
        result
    }
}

/// Reads v1-v4 snapshots. Versions before v3 do not store per-file modification
/// times, and versions before v4 do not store allocated sizes.
pub fn load(path: impl AsRef<Path>) -> io::Result<Snapshot> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut magic = vec![0; MAGIC_V4.len()];
    reader.read_exact(&mut magic)?;
    let version = if magic == MAGIC_V4 {
        4
    } else if magic == MAGIC_V3 {
        3
    } else if magic == MAGIC_V2 {
        2
    } else if magic == MAGIC_V1 {
        1
    } else {
        return Err(invalid_snapshot("快照格式或版本不受支持"));
    };

    let mut tag = [0_u8; 1];
    reader.read_exact(&mut tag)?;
    if tag[0] != platform_tag() {
        return Err(invalid_snapshot("快照由不同平台生成，无法读取"));
    }

    let root = read_path(&mut reader)?;
    if !root.is_absolute() {
        return Err(invalid_snapshot("快照扫描根目录必须是绝对路径"));
    }
    let (captured_at, directories, incomplete_directories) = if version >= 2 {
        let mut timestamp = [0_u8; 8];
        reader.read_exact(&mut timestamp)?;
        let directories = read_paths(&mut reader, &root)?;
        let incomplete_directories = read_paths(&mut reader, &root)?;
        (
            u64::from_le_bytes(timestamp),
            directories,
            incomplete_directories,
        )
    } else {
        (0, Vec::new(), Vec::new())
    };

    let mut count = [0_u8; 8];
    reader.read_exact(&mut count)?;
    let count = u64::from_le_bytes(count);
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..count {
        let length = read_length(&mut reader)?;
        let mut size = [0_u8; 8];
        reader.read_exact(&mut size)?;
        let modified = if version >= 3 {
            let mut timestamp = [0_u8; 16];
            reader.read_exact(&mut timestamp)?;
            system_time_from_nanos(i128::from_le_bytes(timestamp))?
        } else {
            UNIX_EPOCH
        };
        let allocated_size = if version >= 4 {
            let mut present = [0_u8; 1];
            reader.read_exact(&mut present)?;
            match present[0] {
                0 => None,
                1 => {
                    let mut allocated_size = [0_u8; 8];
                    reader.read_exact(&mut allocated_size)?;
                    Some(u64::from_le_bytes(allocated_size))
                }
                _ => return Err(invalid_snapshot("快照包含无效的分配大小标记")),
            }
        } else {
            None
        };
        let mut bytes = vec![0; length as usize];
        reader.read_exact(&mut bytes)?;
        let relative = decode_path(&bytes)?;
        validate_relative_path(&relative)?;
        if !seen.insert(relative.clone()) {
            return Err(invalid_snapshot("快照包含重复文件路径"));
        }
        files.push(FileEntry {
            path: root.join(relative),
            size: u64::from_le_bytes(size),
            allocated_size,
            modified,
        });
    }

    let mut trailing = [0_u8; 1];
    if reader.read(&mut trailing)? != 0 {
        return Err(invalid_snapshot("快照末尾包含无效数据"));
    }
    let directories = if version == 1 {
        infer_directories(&root, &files)?
    } else {
        directories
    };
    let snapshot = Snapshot {
        root,
        captured_at,
        files,
        directories,
        incomplete_directories,
    };
    validate_snapshot_paths(&snapshot)?;
    Ok(snapshot)
}

/// Returns an adjacent store directory isolated to the canonical scan root.
pub fn store_dir(root: impl AsRef<Path>) -> io::Result<PathBuf> {
    let root = canonical_root(root.as_ref())?;
    let parent = root.parent().unwrap_or(&root);
    let basename = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "root".to_owned());
    let root_hash = blake3::hash(root.as_os_str().as_encoded_bytes()).to_hex();
    Ok(parent.join(format!(
        ".spacehound-{basename}-{}-snapshots",
        &root_hash[..12]
    )))
}

/// Saves a report under a simple user-supplied name in its root-scoped store.
pub fn save_named(report: &ScanReport, name: &str) -> io::Result<PathBuf> {
    validate_name(name)?;
    let directory = store_dir(&report.root)?;
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("{name}.snapshot"));
    save(report, &path)?;
    Ok(path)
}

/// Lists valid named snapshots associated with `root`, ordered by capture time.
pub fn list_named(root: impl AsRef<Path>) -> io::Result<Vec<NamedSnapshot>> {
    let canonical_root = canonical_root(root.as_ref())?;
    let directory = store_dir(&canonical_root)?;
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut snapshots = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("snapshot") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if validate_name(name).is_err() {
            continue;
        }
        let snapshot = load(&path)?;
        if snapshot.root != canonical_root {
            continue;
        }
        snapshots.push(NamedSnapshot {
            name: name.to_owned(),
            path,
            captured_at: snapshot.captured_at,
            files: snapshot.files.len(),
            total_bytes: snapshot.files.iter().map(|file| file.size).sum(),
        });
    }
    snapshots.sort_by(|left, right| {
        left.captured_at
            .cmp(&right.captured_at)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(snapshots)
}

/// Deletes one named snapshot from the root-scoped store.
pub fn delete_named(root: impl AsRef<Path>, name: &str) -> io::Result<PathBuf> {
    validate_name(name)?;
    let path = store_dir(root)?.join(format!("{name}.snapshot"));
    fs::remove_file(&path)?;
    Ok(path)
}

fn canonical_root(root: &Path) -> io::Result<PathBuf> {
    let root = fs::canonicalize(root)?;
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "快照扫描根目录必须是目录",
        ));
    }
    Ok(root)
}

fn validate_name(name: &str) -> io::Result<()> {
    if name.is_empty()
        || name.len() > 64
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "快照名称须以字母或数字开头，且只包含字母、数字、下划线或连字符（最多 64 个字符）",
        ));
    }
    Ok(())
}

fn validate_snapshot_paths(snapshot: &Snapshot) -> io::Result<()> {
    if !snapshot.root.is_absolute() {
        return Err(invalid_snapshot("快照扫描根目录必须是绝对路径"));
    }
    for path in snapshot
        .directories
        .iter()
        .chain(&snapshot.incomplete_directories)
    {
        if !path.is_absolute() || !path.starts_with(&snapshot.root) {
            return Err(invalid_snapshot("快照目录路径不在扫描根目录内"));
        }
    }
    let mut file_paths = std::collections::HashSet::new();
    for file in &snapshot.files {
        let relative = file
            .path
            .strip_prefix(&snapshot.root)
            .map_err(|_| invalid_snapshot("快照文件路径不在扫描根目录内"))?;
        validate_relative_path(relative)?;
        if !file_paths.insert(relative) {
            return Err(invalid_snapshot("快照包含重复文件路径"));
        }
    }
    Ok(())
}

fn infer_directories(root: &Path, files: &[FileEntry]) -> io::Result<Vec<PathBuf>> {
    let mut directories = std::collections::BTreeSet::from([root.to_path_buf()]);
    for file in files {
        let mut directory = file
            .path
            .parent()
            .ok_or_else(|| invalid_snapshot("快照文件缺少父目录"))?;
        loop {
            if !directory.starts_with(root) {
                return Err(invalid_snapshot("快照文件路径不在扫描根目录内"));
            }
            directories.insert(directory.to_path_buf());
            if directory == root {
                break;
            }
            directory = directory
                .parent()
                .ok_or_else(|| invalid_snapshot("快照文件路径未到达扫描根目录"))?;
        }
    }
    Ok(directories.into_iter().collect())
}

fn write_paths(writer: &mut impl Write, paths: &[PathBuf]) -> io::Result<()> {
    writer.write_all(&(paths.len() as u64).to_le_bytes())?;
    for path in paths {
        write_path(writer, path)?;
    }
    Ok(())
}

fn read_paths(reader: &mut impl Read, root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut count = [0_u8; 8];
    reader.read_exact(&mut count)?;
    let count = u64::from_le_bytes(count);
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..count {
        let path = read_path(reader)?;
        if !path.is_absolute() || !path.starts_with(root) {
            return Err(invalid_snapshot("快照目录路径不在扫描根目录内"));
        }
        if !seen.insert(path.clone()) {
            return Err(invalid_snapshot("快照包含重复目录路径"));
        }
        paths.push(path);
    }
    Ok(paths)
}

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn unix_time_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn system_time_nanos(time: SystemTime) -> i128 {
    let nanoseconds_per_second = 1_000_000_000_i128;
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::from(duration.as_secs()) * nanoseconds_per_second
                + i128::from(duration.subsec_nanos())
        }
        Err(error) => {
            let duration = error.duration();
            -(i128::from(duration.as_secs()) * nanoseconds_per_second
                + i128::from(duration.subsec_nanos()))
        }
    }
}

fn system_time_from_nanos(nanoseconds: i128) -> io::Result<SystemTime> {
    let absolute = nanoseconds.unsigned_abs();
    let seconds = u64::try_from(absolute / 1_000_000_000)
        .map_err(|_| invalid_snapshot("快照包含超出支持范围的修改时间"))?;
    let subsecond_nanos = (absolute % 1_000_000_000) as u32;
    let duration = std::time::Duration::new(seconds, subsecond_nanos);
    if nanoseconds >= 0 {
        UNIX_EPOCH
            .checked_add(duration)
            .ok_or_else(|| invalid_snapshot("快照包含超出支持范围的修改时间"))
    } else {
        UNIX_EPOCH
            .checked_sub(duration)
            .ok_or_else(|| invalid_snapshot("快照包含超出支持范围的修改时间"))
    }
}

fn invalid_snapshot(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn validate_relative_path(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(invalid_snapshot("快照包含不安全的相对路径"));
    }
    Ok(())
}

fn write_path(writer: &mut impl Write, path: &Path) -> io::Result<()> {
    let bytes = encode_path(path);
    write_length(writer, bytes.len())?;
    writer.write_all(&bytes)
}

fn read_path(reader: &mut impl Read) -> io::Result<PathBuf> {
    let length = read_length(reader)?;
    let mut bytes = vec![0; length as usize];
    reader.read_exact(&mut bytes)?;
    decode_path(&bytes)
}

fn write_length(writer: &mut impl Write, length: usize) -> io::Result<()> {
    let length =
        u32::try_from(length).map_err(|_| invalid_snapshot("快照中的路径长度超出支持范围"))?;
    if length > MAX_PATH_BYTES {
        return Err(invalid_snapshot("快照中的路径长度超出支持范围"));
    }
    writer.write_all(&length.to_le_bytes())
}

fn read_length(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0_u8; 4];
    reader.read_exact(&mut bytes)?;
    let length = u32::from_le_bytes(bytes);
    if length > MAX_PATH_BYTES {
        return Err(invalid_snapshot("快照中的路径长度超出支持范围"));
    }
    Ok(length)
}

#[cfg(unix)]
fn platform_tag() -> u8 {
    1
}

#[cfg(windows)]
fn platform_tag() -> u8 {
    2
}

#[cfg(not(any(unix, windows)))]
fn platform_tag() -> u8 {
    0
}

#[cfg(unix)]
fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn decode_path(bytes: &[u8]) -> io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(OsString::from_vec(bytes.to_vec())))
}

#[cfg(windows)]
fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn decode_path(bytes: &[u8]) -> io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    if bytes.len() % 2 != 0 {
        return Err(invalid_snapshot("快照包含无效的 Windows 路径"));
    }
    let wide = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    Ok(PathBuf::from(OsString::from_wide(&wide)))
}

#[cfg(not(any(unix, windows)))]
fn encode_path(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}

#[cfg(not(any(unix, windows)))]
fn decode_path(bytes: &[u8]) -> io::Result<PathBuf> {
    String::from_utf8(bytes.to_vec())
        .map(PathBuf::from)
        .map_err(|_| invalid_snapshot("快照包含无效路径"))
}

#[cfg(test)]
mod tests {
    use super::{
        delete_named, list_named, load, platform_tag, save, save_named, save_snapshot,
        write_length, write_path, write_paths, Snapshot, MAGIC_V2, MAGIC_V3,
    };
    use crate::{scan, FileEntry};
    use std::fs;
    use std::io::Write;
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
                "spacehound-snapshot-test-{}-{id}",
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
    fn snapshot_round_trip_preserves_root_paths_sizes_and_directories() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(root.join("目录/空目录")).unwrap();
        fs::write(root.join("目录/文件.bin"), b"known-size").unwrap();
        let report = scan(&root).unwrap();
        let snapshot_path = temp.0.join("first.snapshot");

        save(&report, &snapshot_path).unwrap();
        let snapshot = load(&snapshot_path).unwrap();

        assert_eq!(snapshot.root, report.root);
        assert_eq!(snapshot.files, report.files);
        assert_eq!(snapshot.directories, report.directories);
        assert_eq!(
            snapshot.incomplete_directories,
            report.incomplete_directories
        );
        assert!(snapshot.captured_at > 0);
    }

    #[test]
    fn saving_snapshot_does_not_replace_an_existing_file() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("file.bin"), b"first").unwrap();
        let first_report = scan(&root).unwrap();
        let snapshot_path = temp.0.join("baseline.snapshot");
        save(&first_report, &snapshot_path).unwrap();
        let original_contents = fs::read(&snapshot_path).unwrap();

        fs::write(root.join("file.bin"), b"second version").unwrap();
        let second_report = scan(&root).unwrap();
        let error = save(&second_report, &snapshot_path).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(error.to_string().contains("快照文件已存在"));
        assert_eq!(fs::read(&snapshot_path).unwrap(), original_contents);
        assert_eq!(load(&snapshot_path).unwrap().files[0].size, 5);
    }

    #[test]
    fn saving_duplicate_file_paths_is_rejected_before_writing() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("duplicate.bin");
        let snapshot = Snapshot {
            root: root.clone(),
            captured_at: 1,
            files: vec![
                FileEntry {
                    path: path.clone(),
                    size: 1,
                    allocated_size: None,
                    modified: UNIX_EPOCH,
                },
                FileEntry {
                    path,
                    size: 2,
                    allocated_size: None,
                    modified: UNIX_EPOCH,
                },
            ],
            directories: vec![root],
            incomplete_directories: Vec::new(),
        };
        let snapshot_path = temp.0.join("invalid.snapshot");

        let error = save_snapshot(&snapshot, &snapshot_path).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(!snapshot_path.exists());
    }

    #[test]
    fn reads_v2_snapshots_without_per_file_modification_times() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(&root).unwrap();
        let snapshot_path = temp.0.join("legacy.snapshot");
        let mut bytes = Vec::new();
        bytes.write_all(MAGIC_V2).unwrap();
        bytes.write_all(&[platform_tag()]).unwrap();
        write_path(&mut bytes, &root).unwrap();
        bytes.write_all(&17_u64.to_le_bytes()).unwrap();
        write_paths(&mut bytes, &[]).unwrap();
        write_paths(&mut bytes, &[]).unwrap();
        bytes.write_all(&1_u64.to_le_bytes()).unwrap();
        let relative = PathBuf::from("old.bin");
        let encoded = super::encode_path(&relative);
        write_length(&mut bytes, encoded.len()).unwrap();
        bytes.write_all(&9_u64.to_le_bytes()).unwrap();
        bytes.write_all(&encoded).unwrap();
        fs::write(&snapshot_path, bytes).unwrap();

        let snapshot = load(&snapshot_path).unwrap();

        assert_eq!(snapshot.captured_at, 17);
        assert_eq!(snapshot.files[0].path, root.join("old.bin"));
        assert_eq!(snapshot.files[0].size, 9);
        assert_eq!(snapshot.files[0].allocated_size, None);
        assert_eq!(snapshot.files[0].modified, UNIX_EPOCH);
    }

    #[test]
    fn reads_v3_snapshots_without_allocated_sizes() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(&root).unwrap();
        let snapshot_path = temp.0.join("legacy-v3.snapshot");
        let mut bytes = Vec::new();
        bytes.write_all(MAGIC_V3).unwrap();
        bytes.write_all(&[platform_tag()]).unwrap();
        write_path(&mut bytes, &root).unwrap();
        bytes.write_all(&17_u64.to_le_bytes()).unwrap();
        write_paths(&mut bytes, &[]).unwrap();
        write_paths(&mut bytes, &[]).unwrap();
        bytes.write_all(&1_u64.to_le_bytes()).unwrap();
        let relative = PathBuf::from("old.bin");
        let encoded = super::encode_path(&relative);
        write_length(&mut bytes, encoded.len()).unwrap();
        bytes.write_all(&9_u64.to_le_bytes()).unwrap();
        bytes.write_all(&0_i128.to_le_bytes()).unwrap();
        bytes.write_all(&encoded).unwrap();
        fs::write(&snapshot_path, bytes).unwrap();

        let snapshot = load(&snapshot_path).unwrap();

        assert_eq!(snapshot.files[0].path, root.join("old.bin"));
        assert_eq!(snapshot.files[0].size, 9);
        assert_eq!(snapshot.files[0].allocated_size, None);
        assert_eq!(snapshot.files[0].modified, UNIX_EPOCH);
    }

    #[test]
    fn named_snapshot_can_be_listed_and_deleted() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("file"), b"data").unwrap();
        let report = scan(&root).unwrap();

        let path = save_named(&report, "baseline_1").unwrap();
        let listed = list_named(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "baseline_1");
        assert_eq!(listed[0].path, path);

        delete_named(&root, "baseline_1").unwrap();
        assert!(list_named(&root).unwrap().is_empty());
    }
}
