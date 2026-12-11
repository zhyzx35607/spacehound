use crate::{FileEntry, ScanReport};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

const MAGIC: &[u8] = b"SPACEHOUND-SNAPSHOT\0\x01";
const MAX_PATH_BYTES: u32 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
}

/// 将扫描结果保存为平台内可读的二进制快照。
/// 路径相对快照根目录存储，文件大小使用扫描时记录的值。
pub fn save(report: &ScanReport, path: impl AsRef<Path>) -> io::Result<()> {
    let mut entries = report
        .files
        .iter()
        .map(|file| {
            let relative = file.path.strip_prefix(&report.root).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "扫描文件路径不在扫描根目录内")
            })?;
            validate_relative_path(relative)?;
            Ok((relative.to_path_buf(), file.size))
        })
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort_by(|left, right| left.0.cmp(&right.0));

    let mut writer = BufWriter::new(File::create(path)?);
    writer.write_all(MAGIC)?;
    writer.write_all(&[platform_tag()])?;
    write_path(&mut writer, &report.root)?;
    writer.write_all(&(entries.len() as u64).to_le_bytes())?;
    for (relative, size) in entries {
        let bytes = encode_path(&relative);
        write_length(&mut writer, bytes.len())?;
        writer.write_all(&size.to_le_bytes())?;
        writer.write_all(&bytes)?;
    }
    writer.flush()
}

/// 读取并验证快照格式，所有文件路径都会还原为根目录下的完整路径。
pub fn load(path: impl AsRef<Path>) -> io::Result<Snapshot> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut magic = vec![0; MAGIC.len()];
    reader.read_exact(&mut magic)?;
    if magic != MAGIC {
        return Err(invalid_snapshot("快照格式或版本不受支持"));
    }

    let mut tag = [0_u8; 1];
    reader.read_exact(&mut tag)?;
    if tag[0] != platform_tag() {
        return Err(invalid_snapshot("快照由不同平台生成，无法读取"));
    }

    let root = read_path(&mut reader)?;
    let mut count = [0_u8; 8];
    reader.read_exact(&mut count)?;
    let count = u64::from_le_bytes(count);
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..count {
        let length = read_length(&mut reader)?;
        let mut size = [0_u8; 8];
        reader.read_exact(&mut size)?;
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
        });
    }

    let mut trailing = [0_u8; 1];
    if reader.read(&mut trailing)? != 0 {
        return Err(invalid_snapshot("快照末尾包含无效数据"));
    }
    Ok(Snapshot { root, files })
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
    use super::{load, save};
    use crate::scan;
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
    fn snapshot_round_trip_preserves_root_paths_and_sizes() {
        let temp = TempDir::new();
        let root = temp.0.join("tree");
        fs::create_dir_all(root.join("目录")).unwrap();
        fs::write(root.join("目录/文件.bin"), b"known-size").unwrap();
        let report = scan(&root).unwrap();
        let snapshot_path = temp.0.join("first.snapshot");

        save(&report, &snapshot_path).unwrap();
        let snapshot = load(&snapshot_path).unwrap();

        assert_eq!(snapshot.root, report.root);
        assert_eq!(snapshot.files, report.files);
    }
}
