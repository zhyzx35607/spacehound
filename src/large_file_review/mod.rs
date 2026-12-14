use std::io;
use std::path::{Path, PathBuf};

use crate::{filetype_map, FileEntry, ScanReport};

/// Filters for the files already collected by a scan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Filters {
    pub min_size: u64,
    pub directory: Option<PathBuf>,
    pub file_type: Option<String>,
}

/// Return matching files ordered from largest to smallest, then by path.
pub fn filter_files(report: &ScanReport, filters: &Filters) -> Vec<FileEntry> {
    let directory = filters.directory.as_ref().map(|path| {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            report.root.join(path)
        };
        std::fs::canonicalize(&path).unwrap_or(path)
    });
    let wanted_type = filters.file_type.as_deref().map(normalize_file_type);

    let mut files = report
        .files
        .iter()
        .filter(|file| file.size >= filters.min_size)
        .filter(|file| {
            directory
                .as_ref()
                .map(|directory| file.path.starts_with(directory))
                .unwrap_or(true)
        })
        .filter(|file| {
            wanted_type
                .as_deref()
                .map(|wanted| file_type(&file.path) == wanted)
                .unwrap_or(true)
        })
        .cloned()
        .collect::<Vec<_>>();
    files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    files
}

/// Return files ordered by allocated disk space, then by path.
///
/// Unix reports allocated blocks in 512-byte units. Other platforms return an
/// explicit unsupported error rather than substituting logical file length.
pub fn sort_by_allocated_size(files: Vec<FileEntry>) -> io::Result<Vec<FileEntry>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let files = files
            .into_iter()
            .map(|file| {
                let metadata = std::fs::metadata(&file.path)?;
                let allocated_size = metadata.blocks().saturating_mul(512);
                Ok((file, allocated_size))
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(sort_allocated_size_entries(files))
    }
    #[cfg(not(unix))]
    {
        let _ = files;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "按实际分配空间排序当前仅支持 Unix 系统",
        ))
    }
}

#[cfg(unix)]
fn sort_allocated_size_entries(mut files: Vec<(FileEntry, u64)>) -> Vec<FileEntry> {
    files.sort_by(|(left, left_allocated), (right, right_allocated)| {
        right_allocated
            .cmp(left_allocated)
            .then_with(|| left.path.cmp(&right.path))
    });
    files.into_iter().map(|(file, _)| file).collect()
}

/// Return the normalized extension used by the file type summary.
pub fn file_type(path: &Path) -> String {
    filetype_map::extension_for_path(path)
}

/// Build a CSV inventory for manual review. This function never removes files.
pub fn cleaning_manifest(files: &[FileEntry]) -> String {
    let mut csv = String::from("\u{feff}文件路径,大小_字节,文件类型\r\n");
    for file in files {
        csv.push_str(&format!(
            "{},{},{}\r\n",
            csv_field(&file.path.display().to_string()),
            file.size,
            csv_field(&file_type(&file.path))
        ));
    }
    csv
}

/// Build a Markdown inventory for manual review. This function never removes files.
pub fn markdown_manifest(files: &[FileEntry]) -> String {
    let mut markdown = String::from("| 文件路径 | 大小_字节 | 文件类型 |\n| --- | ---: | --- |\n");
    for file in files {
        markdown.push_str(&format!(
            "| {} | {} | {} |\n",
            markdown_field(&file.path.display().to_string()),
            file.size,
            markdown_field(&file_type(&file.path))
        ));
    }
    markdown
}

fn normalize_file_type(file_type: &str) -> String {
    let file_type = file_type.trim();
    if file_type.eq_ignore_ascii_case(filetype_map::NO_EXTENSION) {
        filetype_map::NO_EXTENSION.to_owned()
    } else {
        format!(".{}", file_type.trim_start_matches('.').to_lowercase())
    }
}

fn csv_field(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn markdown_field(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\r', '\n'], "<br>")
}

#[cfg(test)]
mod manifest_tests {
    use super::markdown_manifest;
    use crate::FileEntry;
    use std::path::PathBuf;
    use std::time::SystemTime;

    #[test]
    fn markdown_manifest_preserves_path_and_byte_size_and_escapes_cells() {
        let files = [FileEntry {
            path: PathBuf::from("dir\\with|pipe\r\nreport.txt"),
            size: 42,
            allocated_size: None,
            modified: SystemTime::UNIX_EPOCH,
        }];

        assert_eq!(
            markdown_manifest(&files),
            "| 文件路径 | 大小_字节 | 文件类型 |\n| --- | ---: | --- |\n| dir\\\\with\\|pipe<br>report.txt | 42 | .txt |\n"
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::sort_allocated_size_entries;
    use crate::FileEntry;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    fn entry(name: &str) -> FileEntry {
        FileEntry {
            path: PathBuf::from(name),
            size: 0,
            allocated_size: None,
            modified: SystemTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn allocated_size_sort_is_descending_with_path_tiebreaker() {
        let sorted = sort_allocated_size_entries(vec![
            (entry("zeta"), 1024),
            (entry("beta"), 2048),
            (entry("alpha"), 2048),
        ]);

        assert_eq!(
            sorted
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("alpha"), Path::new("beta"), Path::new("zeta")]
        );
    }
}
