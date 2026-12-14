use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "spacehound-scan-cli-smoke-{}-{id}",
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
fn scan_command_reports_files_sizes_directories_and_empty_folders() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    let nested = root.join("nested");
    let empty = root.join("empty");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir(&empty).unwrap();
    let root_file = root.join("sample.bin");
    let nested_file = nested.join("notes.txt");
    fs::write(&root_file, b"abc").unwrap();
    fs::write(&nested_file, b"12345").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let canonical_root = root.canonicalize().unwrap();

    assert!(
        stdout.contains(&format!(
            "Spacehound 扫描结果：{}",
            canonical_root.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("总占用 8 B · 2 个文件 · 3 个目录"),
        "{stdout}"
    );
    assert!(
        stdout.contains(&root_file.canonicalize().unwrap().display().to_string()),
        "{stdout}"
    );
    assert!(
        stdout.contains(&nested_file.canonicalize().unwrap().display().to_string()),
        "{stdout}"
    );
    assert!(stdout.contains("空目录："), "{stdout}");
    assert!(
        stdout.contains(&empty.canonicalize().unwrap().display().to_string()),
        "{stdout}"
    );
}

#[test]
fn scan_command_summarizes_duplicate_groups_and_reclaimable_space() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("first.bin"), b"duplicate-data").unwrap();
    fs::write(root.join("second.bin"), b"duplicate-data").unwrap();
    fs::write(root.join("different.bin"), b"unique-data").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();

    assert!(
        stdout.contains("重复文件：1 组，可释放空间 14 B"),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "运行 `spacehound duplicates {}` 查看详情。",
            root.canonicalize().unwrap().display()
        )),
        "{stdout}"
    );
}

#[test]
fn scan_command_exports_modified_candidates_without_changing_files() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();

    let old_file = root.join("old-archive.txt");
    let older_file = root.join("older-archive.txt");
    let recent_file = root.join("recent-not-archive.txt");
    fs::write(&old_file, b"old archive fixture\n").unwrap();
    fs::write(&older_file, b"older archive fixture with more bytes\n").unwrap();
    fs::write(&recent_file, b"recent fixture should be excluded\n").unwrap();

    let now = SystemTime::now();
    set_modified(&old_file, now - Duration::from_secs(45 * 24 * 60 * 60));
    set_modified(&older_file, now - Duration::from_secs(60 * 24 * 60 * 60));
    set_modified(&recent_file, now - Duration::from_secs(5 * 24 * 60 * 60));

    let fixture_state = [&old_file, &older_file, &recent_file].map(|path| {
        (
            path.to_path_buf(),
            fs::read(path).unwrap(),
            fs::metadata(path).unwrap().modified().unwrap(),
        )
    });

    let old_path = old_file.canonicalize().unwrap().display().to_string();
    let older_path = older_file.canonicalize().unwrap().display().to_string();
    let recent_path = recent_file.canonicalize().unwrap().display().to_string();
    for (format, export_name) in [
        ("csv", "archive-candidates.csv"),
        ("markdown", "archive-candidates.md"),
    ] {
        let export = temp.0.join(export_name);
        let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args(["scan"])
            .arg(&root)
            .args(["--modified-before", "30d", "--format", format, "--export"])
            .arg(&export)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let manifest = fs::read_to_string(export).unwrap();
        assert_eq!(manifest, stdout);
        assert!(manifest.contains("路径"), "{manifest}");
        assert!(manifest.contains(&old_path), "{manifest}");
        assert!(manifest.contains(&older_path), "{manifest}");
        assert!(!manifest.contains(&recent_path), "{manifest}");
    }

    for (path, contents, modified) in fixture_state {
        assert_eq!(fs::read(&path).unwrap(), contents, "{}", path.display());
        assert_eq!(
            fs::metadata(&path).unwrap().modified().unwrap(),
            modified,
            "{}",
            path.display()
        );
    }
}

fn set_modified(path: &Path, modified: SystemTime) {
    File::open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
}
