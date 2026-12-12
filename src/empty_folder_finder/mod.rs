use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Finds descendant directories whose subtrees contain no non-directory entries.
///
/// Symbolic links are not followed and count as entries. Results are sorted
/// deepest-first, then by path, so they can be considered safely for bottom-up
/// cleanup.
pub fn find_empty_folders(root: &Path) -> io::Result<Vec<PathBuf>> {
    let root_type = fs::symlink_metadata(root)?.file_type();
    if !root_type.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("扫描路径不是目录: {}", root.display()),
        ));
    }

    let mut empty_folders = Vec::new();
    visit_directory(root, root, &mut empty_folders)?;
    empty_folders.sort_by(|left, right| {
        right
            .components()
            .count()
            .cmp(&left.components().count())
            .then_with(|| left.cmp(right))
    });
    Ok(empty_folders)
}

fn visit_directory(
    root: &Path,
    directory: &Path,
    empty_folders: &mut Vec<PathBuf>,
) -> io::Result<bool> {
    let mut contains_non_directory_entry = false;

    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let entry_type = entry.file_type()?;
        if entry_type.is_dir() {
            let child_path = entry.path();
            if visit_directory(root, &child_path, empty_folders)? {
                contains_non_directory_entry = true;
            }
        } else {
            contains_non_directory_entry = true;
        }
    }

    if directory != root && !contains_non_directory_entry {
        empty_folders.push(directory.to_path_buf());
    }

    Ok(contains_non_directory_entry)
}

/// Writes the folder paths to a UTF-8 CSV file with a spreadsheet-friendly BOM.
pub fn write_csv(path: &Path, folders: &[PathBuf]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(b"\xEF\xBB\xBF")?;
    write_csv_field(&mut file, "空文件夹路径")?;
    file.write_all(b"\r\n")?;

    for folder in folders {
        write_csv_field(&mut file, &folder.to_string_lossy())?;
        file.write_all(b"\r\n")?;
    }

    file.flush()
}

fn write_csv_field(writer: &mut impl Write, value: &str) -> io::Result<()> {
    writer.write_all(b"\"")?;
    for (index, part) in value.split('"').enumerate() {
        if index > 0 {
            writer.write_all(b"\"\"")?;
        }
        writer.write_all(part.as_bytes())?;
    }
    writer.write_all(b"\"")
}

/// Removes a directory only if it is still empty.
pub fn remove_empty_folder(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("路径不是目录: {}", path.display()),
        ));
    }

    fs::remove_dir(path)
}
