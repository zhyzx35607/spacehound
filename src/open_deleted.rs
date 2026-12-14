#[cfg(target_os = "linux")]
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenDeletedProcess {
    pub pid: u32,
    pub name: Option<String>,
    pub file_descriptors: Vec<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenDeletedFile {
    pub paths: Vec<PathBuf>,
    pub logical_size: u64,
    pub allocated_size: Option<u64>,
    pub processes: Vec<OpenDeletedProcess>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenDeletedReport {
    pub filesystem_path: PathBuf,
    pub supported: bool,
    pub inaccessible_entries: usize,
    pub files: Vec<OpenDeletedFile>,
}

#[cfg(target_os = "linux")]
pub fn scan(path: &Path) -> io::Result<OpenDeletedReport> {
    scan_linux(path)
}

#[cfg(not(target_os = "linux"))]
pub fn scan(path: &Path) -> io::Result<OpenDeletedReport> {
    std::fs::metadata(path)?;
    Ok(OpenDeletedReport {
        filesystem_path: path.to_path_buf(),
        supported: false,
        inaccessible_entries: 0,
        files: Vec::new(),
    })
}

#[cfg(target_os = "linux")]
fn scan_linux(path: &Path) -> io::Result<OpenDeletedReport> {
    use std::collections::HashMap;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::fs::MetadataExt;

    let filesystem_metadata = std::fs::metadata(path)?;
    let filesystem_device = filesystem_metadata.dev();
    let mut inaccessible_entries = 0;
    let mut process_names = HashMap::new();
    let mut files = BTreeMap::new();

    for process_entry in std::fs::read_dir("/proc")? {
        let process_entry = match process_entry {
            Ok(entry) => entry,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    inaccessible_entries += 1;
                }
                continue;
            }
        };
        let Some(pid) = process_entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let descriptor_directory = process_entry.path().join("fd");
        let descriptors = match std::fs::read_dir(&descriptor_directory) {
            Ok(descriptors) => descriptors,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    inaccessible_entries += 1;
                }
                continue;
            }
        };

        for descriptor_entry in descriptors {
            let descriptor_entry = match descriptor_entry {
                Ok(entry) => entry,
                Err(error) => {
                    if error.kind() != io::ErrorKind::NotFound {
                        inaccessible_entries += 1;
                    }
                    continue;
                }
            };
            let Some(descriptor) = descriptor_entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let descriptor_path = descriptor_entry.path();
            let target = match std::fs::read_link(&descriptor_path) {
                Ok(target) => target,
                Err(error) => {
                    if error.kind() != io::ErrorKind::NotFound {
                        inaccessible_entries += 1;
                    }
                    continue;
                }
            };
            let metadata = match std::fs::metadata(&descriptor_path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    if error.kind() != io::ErrorKind::NotFound {
                        inaccessible_entries += 1;
                    }
                    continue;
                }
            };
            if !metadata.file_type().is_file()
                || metadata.nlink() != 0
                || metadata.dev() != filesystem_device
            {
                continue;
            }
            let Some(original_path) = target.as_os_str().as_bytes().strip_suffix(b" (deleted)")
            else {
                continue;
            };
            let original_path = PathBuf::from(std::ffi::OsString::from_vec(original_path.to_vec()));

            let name = process_names.entry(pid).or_insert_with(|| {
                std::fs::read_to_string(process_entry.path().join("comm"))
                    .ok()
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty())
            });
            record_descriptor(
                &mut files,
                DescriptorRecord {
                    identity: (metadata.dev(), metadata.ino()),
                    path: original_path,
                    logical_size: metadata.len(),
                    allocated_size: Some(metadata.blocks().saturating_mul(512)),
                    pid,
                    name: name.clone(),
                    descriptor,
                },
            );
        }
    }

    Ok(OpenDeletedReport {
        filesystem_path: path.to_path_buf(),
        supported: true,
        inaccessible_entries,
        files: files.into_values().collect(),
    })
}

#[cfg(target_os = "linux")]
struct DescriptorRecord {
    identity: (u64, u64),
    path: PathBuf,
    logical_size: u64,
    allocated_size: Option<u64>,
    pid: u32,
    name: Option<String>,
    descriptor: u32,
}

#[cfg(target_os = "linux")]
fn record_descriptor(files: &mut BTreeMap<(u64, u64), OpenDeletedFile>, record: DescriptorRecord) {
    let DescriptorRecord {
        identity,
        path,
        logical_size,
        allocated_size,
        pid,
        name,
        descriptor,
    } = record;
    let file = files.entry(identity).or_insert_with(|| OpenDeletedFile {
        paths: Vec::new(),
        logical_size,
        allocated_size,
        processes: Vec::new(),
    });
    if !file.paths.contains(&path) {
        file.paths.push(path);
        file.paths.sort();
    }
    let process = match file.processes.iter_mut().find(|process| process.pid == pid) {
        Some(process) => process,
        None => {
            file.processes.push(OpenDeletedProcess {
                pid,
                name,
                file_descriptors: Vec::new(),
            });
            file.processes.last_mut().expect("process was just added")
        }
    };
    if !process.file_descriptors.contains(&descriptor) {
        process.file_descriptors.push(descriptor);
        process.file_descriptors.sort_unstable();
    }
    file.processes.sort_by_key(|process| process.pid);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{record_descriptor, DescriptorRecord, OpenDeletedFile};
    use std::collections::BTreeMap;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    #[cfg(target_os = "linux")]
    #[test]
    fn linked_file_named_deleted_is_not_reported_as_deleted() {
        use std::fs::OpenOptions;
        use std::os::unix::fs::MetadataExt;

        let temporary_root = std::env::temp_dir().join(format!(
            "spacehound-open-deleted-regression-{}",
            std::process::id()
        ));
        let path = temporary_root.join("live (deleted)");
        std::fs::create_dir_all(&temporary_root).unwrap();
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let descriptor_path = format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd());
        let target = std::fs::read_link(descriptor_path).unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        assert_eq!(metadata.nlink(), 1);
        assert!(target.as_os_str().as_bytes().ends_with(b" (deleted)"));
        drop(file);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(temporary_root).unwrap();
    }

    #[test]
    fn descriptors_for_the_same_file_are_grouped_and_counted_once() {
        let mut files = BTreeMap::new();
        record_descriptor(
            &mut files,
            DescriptorRecord {
                identity: (8, 42),
                path: PathBuf::from("/var/log/app.log"),
                logical_size: 2048,
                allocated_size: Some(4096),
                pid: 100,
                name: Some("app".to_owned()),
                descriptor: 3,
            },
        );
        record_descriptor(
            &mut files,
            DescriptorRecord {
                identity: (8, 42),
                path: PathBuf::from("/var/log/app.log"),
                logical_size: 2048,
                allocated_size: Some(4096),
                pid: 100,
                name: Some("app".to_owned()),
                descriptor: 4,
            },
        );

        assert_eq!(files.len(), 1);
        let file: &OpenDeletedFile = files.values().next().unwrap();
        assert_eq!(file.logical_size, 2048);
        assert_eq!(file.allocated_size, Some(4096));
        assert_eq!(file.paths, [PathBuf::from("/var/log/app.log")]);
        assert_eq!(file.processes.len(), 1);
        assert_eq!(file.processes[0].file_descriptors, [3, 4]);
    }
}
