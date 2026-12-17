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

#[test]
fn cleaning_manifest_exports_separate_directory_and_file_rankings() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::create_dir_all(root.join("beta")).unwrap();
    let largest = root.join("alpha").join("largest,one.bin");
    let second = root.join("beta").join("second.bin");
    let third = root.join("beta").join("third.bin");
    fs::write(&largest, vec![b'x'; 120]).unwrap();
    fs::write(&second, vec![b'x'; 80]).unwrap();
    fs::write(&third, vec![b'x'; 40]).unwrap();

    let report = temp.0.join("directory-report.csv");
    let manifest = temp.0.join("cleaning-manifest.csv");
    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["directory-usage"])
        .arg(&root)
        .args(["--limit", "2", "--format", "csv", "--output"])
        .arg(&report)
        .arg("--cleaning-manifest")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(report.exists());

    let csv = fs::read_to_string(manifest).unwrap();
    assert!(csv.starts_with("\u{feff}类型,路径,大小_字节\r\n"), "{csv}");
    assert_eq!(csv.lines().count(), 5, "{csv}");
    assert!(
        csv.contains(&format!("目录（累计）,{},240", root.display())),
        "{csv}"
    );
    assert!(
        csv.contains(&format!(
            "目录（累计）,{},120",
            root.join("alpha").display()
        )),
        "{csv}"
    );
    assert!(
        csv.contains(&format!("文件（逻辑大小）,\"{}\",120", largest.display())),
        "{csv}"
    );
    assert!(
        csv.contains(&format!("文件（逻辑大小）,{},80", second.display())),
        "{csv}"
    );
    assert!(!csv.contains(third.to_str().unwrap()), "{csv}");
}

#[test]
fn cleaning_manifest_markdown_escapes_paths_and_zero_limit_has_header_only() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::write(root.join("alpha").join("has|pipe.txt"), b"content").unwrap();

    let markdown_path = temp.0.join("cleaning-manifest.Md");
    let markdown_output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["directory-usage"])
        .arg(&root)
        .arg("--cleaning-manifest")
        .arg(&markdown_path)
        .output()
        .unwrap();
    assert!(
        markdown_output.status.success(),
        "{}",
        String::from_utf8_lossy(&markdown_output.stderr)
    );
    let markdown = fs::read_to_string(markdown_path).unwrap();
    assert!(markdown.contains("# 目录与文件排行清理清单"), "{markdown}");
    assert!(markdown.contains("目录大小为累计值"), "{markdown}");
    assert!(markdown.contains("has\\|pipe.txt"), "{markdown}");
    assert!(markdown.contains("文件（逻辑大小）"), "{markdown}");

    let zero_path = temp.0.join("zero-limit.csv");
    let zero_output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["directory-usage"])
        .arg(&root)
        .args(["--limit", "0", "--cleaning-manifest"])
        .arg(&zero_path)
        .output()
        .unwrap();
    assert!(
        zero_output.status.success(),
        "{}",
        String::from_utf8_lossy(&zero_output.stderr)
    );
    assert_eq!(
        fs::read_to_string(zero_path).unwrap(),
        "\u{feff}类型,路径,大小_字节\r\n"
    );
}

#[test]
fn cleaning_manifest_must_be_written_outside_scan_root() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["directory-usage"])
        .arg(&root)
        .arg("--cleaning-manifest")
        .arg(root.join("manifest.csv"))
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("必须保存在扫描目录之外"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!root.join("manifest.csv").exists());
}
