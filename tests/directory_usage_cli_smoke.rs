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
            "spacehound-directory-usage-cli-smoke-{}-{id}",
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
fn empty_scan_feedback_does_not_pollute_csv_stdout() {
    let temp = TempDir::new();
    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["directory-usage"])
        .arg(&temp.0)
        .args(["--format", "csv"])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stdout.starts_with("\u{feff}路径,层级,文件数,总大小_字节\r\n"),
        "{stdout}"
    );
    assert!(stdout.contains("\r\n"), "{stdout}");
    assert!(!stdout.contains("扫描目录为空"), "{stdout}");
    assert!(stderr.contains("扫描目录为空"), "{stderr}");
}

#[test]
fn zero_rank_limit_feedback_does_not_pollute_csv_stdout() {
    let temp = TempDir::new();
    fs::write(temp.0.join("file.txt"), "content").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["directory-usage"])
        .arg(&temp.0)
        .args(["--limit", "0", "--format", "csv"])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stdout, "\u{feff}路径,层级,文件数,总大小_字节\r\n");
    assert!(stderr.contains("排行上限为 0"), "{stderr}");
}
