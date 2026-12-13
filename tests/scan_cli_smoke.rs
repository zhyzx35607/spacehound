use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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
