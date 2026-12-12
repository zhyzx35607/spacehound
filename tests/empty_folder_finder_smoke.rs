use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(unix)]
use std::{fs::create_dir, os::unix::fs::symlink};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "spacehound-empty-folders-smoke-{}-{id}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn manifest_paths(csv: &str, known_directories: &[PathBuf]) -> Vec<PathBuf> {
    csv.lines()
        .skip(1)
        .filter_map(|line| {
            line.split(',').find_map(|field| {
                let field = field.trim().trim_matches('"');
                known_directories
                    .iter()
                    .find(|path| path.to_str() == Some(field))
                    .cloned()
            })
        })
        .collect()
}

#[test]
fn empty_folders_finds_exports_and_interactively_deletes_only_confirmed_directories() {
    let temp = TempDir::new();
    let root = temp.0.join("扫描目录");
    let nested_parent = root.join("a-nested");
    let nested_empty = nested_parent.join("child-empty");
    let selected = root.join("b-selected-empty");
    let contains_file = root.join("m-contains-file");
    let declined = root.join("z-declined-empty");
    for directory in [&nested_empty, &selected, &contains_file, &declined] {
        fs::create_dir_all(directory).unwrap();
    }
    fs::write(contains_file.join("keep.txt"), b"keep this directory").unwrap();
    #[cfg(unix)]
    let contains_symlink = {
        let directory = root.join("contains-symlink");
        create_dir(&directory).unwrap();
        symlink(contains_file.join("keep.txt"), directory.join("linked.txt")).unwrap();
        directory
    };

    let scan = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["empty-folders", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    let scan_stdout = String::from_utf8(scan.stdout).unwrap();
    for candidate in [&nested_empty, &selected, &declined] {
        assert!(
            scan_stdout.contains(candidate.to_str().unwrap()),
            "扫描结果缺少空目录 {}：{scan_stdout}",
            candidate.display()
        );
    }
    assert!(
        !scan_stdout.contains(contains_file.to_str().unwrap()),
        "含文件目录不应列为空目录：{scan_stdout}"
    );
    #[cfg(unix)]
    assert!(
        !scan_stdout.contains(contains_symlink.to_str().unwrap()),
        "含符号链接目录不应列为空目录：{scan_stdout}"
    );

    let csv_path = temp.0.join("empty-folders.csv");
    let export = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "empty-folders",
            root.to_str().unwrap(),
            "--output",
            csv_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    let csv = fs::read_to_string(&csv_path).unwrap();
    let header = csv.lines().next().unwrap_or_default();
    assert!(header.contains("空文件夹路径"), "{csv}");
    assert!(csv.contains(nested_empty.to_str().unwrap()), "{csv}");
    assert!(csv.contains(selected.to_str().unwrap()), "{csv}");
    assert!(csv.contains(declined.to_str().unwrap()), "{csv}");
    assert!(
        !csv.contains(contains_file.to_str().unwrap()),
        "含文件目录不应列入 CSV：{csv}"
    );
    #[cfg(unix)]
    assert!(
        !csv.contains(contains_symlink.to_str().unwrap()),
        "含符号链接目录不应列入 CSV：{csv}"
    );

    let known_directories = [
        nested_parent,
        nested_empty.clone(),
        selected.clone(),
        declined.clone(),
    ];
    let ordered_candidates = manifest_paths(&csv, &known_directories);
    assert!(
        ordered_candidates.iter().any(|path| path == &selected),
        "CSV 未提供待确认空目录的顺序：{csv}"
    );
    assert!(
        ordered_candidates.iter().any(|path| path == &declined),
        "CSV 未提供待确认空目录的顺序：{csv}"
    );
    let confirmations = ordered_candidates
        .iter()
        .map(|path| if path == &selected { "y" } else { "n" })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";

    let mut delete = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["empty-folders", root.to_str().unwrap(), "--delete"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    delete
        .stdin
        .take()
        .unwrap()
        .write_all(confirmations.as_bytes())
        .unwrap();
    let deleted = delete.wait_with_output().unwrap();
    assert!(
        deleted.status.success(),
        "{}",
        String::from_utf8_lossy(&deleted.stderr)
    );
    assert!(!selected.exists(), "已确认的空目录仍存在");
    assert!(declined.exists(), "已拒绝的空目录被删除");
    assert!(contains_file.exists(), "含文件目录被删除");
    assert_eq!(
        fs::read(contains_file.join("keep.txt")).unwrap(),
        b"keep this directory"
    );
}
