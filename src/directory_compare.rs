use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryCompareReport {
    pub old_root: PathBuf,
    pub new_root: PathBuf,
    pub added: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    pub content_changed: Vec<PathBuf>,
    pub metadata_only: Vec<PathBuf>,
    pub unreadable: Vec<UnreadableFile>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnreadableFile {
    pub path: PathBuf,
    pub side: String,
    pub error: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FileRecord {
    hash: blake3::Hash,
    modified: SystemTime,
    permissions: u64,
}

#[derive(Default)]
struct Inventory {
    files: BTreeMap<PathBuf, FileRecord>,
    unreadable: Vec<UnreadableFile>,
    uncertain_paths: Vec<PathBuf>,
}

/// Recursively compares regular files without following child symbolic links.
///
/// The roots are canonicalized before scanning. If a directory cannot be read,
/// its relative path is reported as unreadable and changes beneath that path
/// are omitted because they cannot be determined safely.
pub fn compare(
    old_root: impl AsRef<Path>,
    new_root: impl AsRef<Path>,
) -> io::Result<DirectoryCompareReport> {
    let old_root = fs::canonicalize(old_root.as_ref())?;
    let new_root = fs::canonicalize(new_root.as_ref())?;
    validate_root(&old_root)?;
    validate_root(&new_root)?;

    let mut old = Inventory::default();
    let mut new = Inventory::default();
    scan_directory(&old_root, PathBuf::new(), "old", &mut old);
    scan_directory(&new_root, PathBuf::new(), "new", &mut new);

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut content_changed = Vec::new();
    let mut metadata_only = Vec::new();
    let paths = old
        .files
        .keys()
        .chain(new.files.keys())
        .cloned()
        .collect::<BTreeSet<_>>();

    for path in paths {
        if is_uncertain(&path, &old.uncertain_paths) || is_uncertain(&path, &new.uncertain_paths) {
            continue;
        }

        match (old.files.get(&path), new.files.get(&path)) {
            (None, Some(_)) => added.push(path),
            (Some(_), None) => removed.push(path),
            (Some(previous), Some(current)) if previous.hash != current.hash => {
                content_changed.push(path)
            }
            (Some(previous), Some(current))
                if previous.modified != current.modified
                    || previous.permissions != current.permissions =>
            {
                metadata_only.push(path)
            }
            _ => {}
        }
    }

    let mut unreadable = old.unreadable;
    unreadable.extend(new.unreadable);
    unreadable.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.side.cmp(&right.side))
            .then_with(|| left.error.cmp(&right.error))
    });

    Ok(DirectoryCompareReport {
        old_root,
        new_root,
        added,
        removed,
        content_changed,
        metadata_only,
        unreadable,
    })
}

fn validate_root(root: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("comparison root is not a directory: {}", root.display()),
        ));
    }
    Ok(())
}

fn scan_directory(root: &Path, relative: PathBuf, side: &str, inventory: &mut Inventory) {
    let directory = root.join(&relative);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => match entries.collect::<io::Result<Vec<_>>>() {
            Ok(entries) => entries,
            Err(error) => {
                mark_uncertain(inventory, relative, side, error);
                return;
            }
        },
        Err(error) => {
            mark_uncertain(inventory, relative, side, error);
            return;
        }
    };
    let mut entries = entries;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let child_relative = relative.join(entry.file_name());
        let child_path = root.join(&child_relative);
        let metadata = match fs::symlink_metadata(&child_path) {
            Ok(metadata) => metadata,
            Err(error) => {
                mark_uncertain(inventory, child_relative, side, error);
                continue;
            }
        };

        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            scan_directory(root, child_relative, side, inventory);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        let modified = match metadata.modified() {
            Ok(modified) => modified,
            Err(error) => {
                mark_uncertain(inventory, child_relative, side, error);
                continue;
            }
        };
        let hash = match hash_file(&child_path) {
            Ok(hash) => hash,
            Err(error) => {
                mark_uncertain(inventory, child_relative, side, error);
                continue;
            }
        };
        inventory.files.insert(
            child_relative,
            FileRecord {
                hash,
                modified,
                permissions: permission_signature(&metadata),
            },
        );
    }
}

fn mark_uncertain(inventory: &mut Inventory, path: PathBuf, side: &str, error: io::Error) {
    inventory.uncertain_paths.push(path.clone());
    inventory.unreadable.push(UnreadableFile {
        path,
        side: side.to_owned(),
        error: error.to_string(),
    });
}

fn is_uncertain(path: &Path, uncertain_paths: &[PathBuf]) -> bool {
    uncertain_paths.iter().any(|uncertain| {
        uncertain.as_os_str().is_empty() || path == uncertain || path.starts_with(uncertain)
    })
}

fn hash_file(path: &Path) -> io::Result<blake3::Hash> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    Ok(hasher.finalize())
}

#[cfg(unix)]
fn permission_signature(metadata: &Metadata) -> u64 {
    use std::os::unix::fs::PermissionsExt;
    u64::from(metadata.permissions().mode())
}

#[cfg(windows)]
fn permission_signature(metadata: &Metadata) -> u64 {
    if metadata.permissions().readonly() {
        1
    } else {
        0
    }
}

#[cfg(not(any(unix, windows)))]
fn permission_signature(metadata: &Metadata) -> u64 {
    if metadata.permissions().readonly() {
        1
    } else {
        0
    }
}
