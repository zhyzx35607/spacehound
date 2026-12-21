use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = temp_root.join(format!("growth-compare-smoke-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(args)
        .output()
        .unwrap()
}

fn path_arg(path: &std::path::Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn named_scans_can_be_selected_and_compared_from_the_cli() {
    let temp = TempDir::new();
    let root = temp.0.join("扫描目录");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("保留.txt"), b"old").unwrap();

    for name in ["before", "after"] {
        if name == "after" {
            fs::write(root.join("保留.txt"), b"newer").unwrap();
            fs::write(root.join("新增.bin"), b"added").unwrap();
        }
        let saved = cli(&["snapshot", path_arg(&root), "--name", name]);
        assert!(
            saved.status.success(),
            "{}",
            String::from_utf8_lossy(&saved.stderr)
        );
    }

    let listed = cli(&["snapshots", path_arg(&root)]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listing = String::from_utf8(listed.stdout).unwrap();
    assert!(listing.contains("before"), "{listing}");
    assert!(listing.contains("after"), "{listing}");

    let compared = cli(&[
        "compare",
        "before",
        "after",
        "--root",
        path_arg(&root),
        "--format",
        "json",
    ]);
    assert!(
        compared.status.success(),
        "{}",
        String::from_utf8_lossy(&compared.stderr)
    );
    let report = String::from_utf8(compared.stdout).unwrap();
    assert!(report.contains("\"old_total_bytes\": 3"), "{report}");
    assert!(report.contains("\"current_total_bytes\": 10"), "{report}");
    assert!(report.contains("\"total_delta\": 7"), "{report}");
    assert!(report.contains("新增.bin"), "{report}");

    let missing = cli(&["compare", "before", "missing", "--root", path_arg(&root)]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("未找到扫描目录"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
}

#[test]
fn named_snapshot_comparison_reports_empty_directory_additions_and_deletions() {
    let temp = TempDir::new();
    let root = temp.0.join("扫描目录");
    let empty_removed = root.join("删除的空目录");
    let empty_added = root.join("新增的空目录");
    fs::create_dir_all(&empty_removed).unwrap();

    let before = cli(&["snapshot", path_arg(&root), "--name", "before"]);
    assert!(
        before.status.success(),
        "{}",
        String::from_utf8_lossy(&before.stderr)
    );

    fs::remove_dir(&empty_removed).unwrap();
    fs::create_dir(&empty_added).unwrap();
    let after = cli(&["snapshot", path_arg(&root), "--name", "after"]);
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );

    let compared = cli(&["compare", "before", "after", "--root", path_arg(&root)]);
    assert!(
        compared.status.success(),
        "{}",
        String::from_utf8_lossy(&compared.stderr)
    );
    let output = String::from_utf8(compared.stdout).unwrap();
    for (status, path) in [("新增", empty_added), ("消失", empty_removed)] {
        assert!(
            output
                .lines()
                .any(|line| line.contains(status) && line.contains(&path.display().to_string())),
            "CLI 输出未报告{status}空目录 {}：\n{output}",
            path.display()
        );
    }
}

#[test]
fn snapshots_compare_exact_growth_resize_and_deletion_and_reject_different_roots() {
    let temp = TempDir::new();
    let root = temp.0.join("扫描目录");
    let growth = root.join("增长");
    let shrink = root.join("缩减");
    let unchanged = root.join("保持");
    fs::create_dir_all(&growth).unwrap();
    fs::create_dir_all(&shrink).unwrap();
    fs::create_dir_all(&unchanged).unwrap();

    let resized = growth.join("扩写小文件.txt");
    let added = growth.join("新增大文件.bin");
    let removed = shrink.join("删除旧文件.dat");
    fs::write(&resized, b"abc").unwrap();
    fs::write(&removed, vec![b'r'; 11]).unwrap();
    fs::write(unchanged.join("保持原样.dat"), vec![b'u'; 17]).unwrap();

    let old_snapshot = temp.0.join("旧快照.snapshot");
    let save_old = cli(&[
        "snapshot",
        path_arg(&root),
        "--output",
        path_arg(&old_snapshot),
    ]);
    assert!(
        save_old.status.success(),
        "{}",
        String::from_utf8_lossy(&save_old.stderr)
    );

    fs::write(&added, vec![b'n'; 257]).unwrap();
    fs::write(&resized, b"abcdefgh").unwrap();
    fs::remove_file(&removed).unwrap();

    let new_snapshot = temp.0.join("新快照.snapshot");
    let save_new = cli(&["scan", path_arg(&root), "--output", path_arg(&new_snapshot)]);
    assert!(
        save_new.status.success(),
        "{}",
        String::from_utf8_lossy(&save_new.stderr)
    );
    assert!(new_snapshot.is_file());

    let changes_csv = temp.0.join("变化.csv");
    let compared = cli(&[
        "compare",
        path_arg(&old_snapshot),
        path_arg(&new_snapshot),
        "--output",
        path_arg(&changes_csv),
    ]);
    assert!(
        compared.status.success(),
        "{}",
        String::from_utf8_lossy(&compared.stderr)
    );
    let stdout = String::from_utf8(compared.stdout).unwrap();
    assert!(
        stdout.contains("扫描目录净变化：+251 B · 当前总占用 282 B"),
        "{stdout}"
    );
    assert!(stdout.contains("+262 B  当前      265 B"), "{stdout}");
    assert!(stdout.contains("−11 B  当前        0 B"), "{stdout}");

    let expected_csv = format!(
        "变化类型,路径,之前大小字节,当前大小字节,变化字节\n新增,{},,257,257\n消失,{},11,,-11\n大小变化,{},3,8,5\n",
        added.display(),
        removed.display(),
        resized.display()
    );
    assert_eq!(fs::read_to_string(&changes_csv).unwrap(), expected_csv);

    let table_output = temp.0.join("比较结果.txt");
    let table = cli(&[
        "compare",
        path_arg(&old_snapshot),
        path_arg(&new_snapshot),
        "--format",
        "table",
        "--output",
        path_arg(&table_output),
    ]);
    assert!(
        table.status.success(),
        "{}",
        String::from_utf8_lossy(&table.stderr)
    );
    let table = fs::read_to_string(table_output).unwrap();
    assert!(table.starts_with("磁盘变化比较："), "{table}");
    assert!(
        table.contains("扫描目录净变化：+251 B · 当前总占用 282 B"),
        "{table}"
    );
    assert!(table.contains(&added.display().to_string()), "{table}");

    let json_output = temp.0.join("比较结果.json");
    let json = cli(&[
        "compare",
        path_arg(&old_snapshot),
        path_arg(&new_snapshot),
        "--format",
        "json",
        "--output",
        path_arg(&json_output),
    ]);
    assert!(
        json.status.success(),
        "{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let json = fs::read_to_string(json_output).unwrap();
    assert!(json.starts_with("{\n"), "{json}");
    assert!(json.contains("\"old_total_bytes\": 31"), "{json}");
    assert!(json.contains("\"current_total_bytes\": 282"), "{json}");
    assert!(json.contains("\"total_delta\": 251"), "{json}");
    assert!(
        json.contains(&format!(
            "\"path\": {}",
            json_string(&added.display().to_string())
        )),
        "{json}"
    );
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let removed_path = removed.display().to_string();
    let removed_change = report["file_changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["path"].as_str() == Some(removed_path.as_str()))
        .unwrap();
    assert_eq!(removed_change["type"], "消失");
    assert_eq!(removed_change["previous_size"], 11);
    assert!(removed_change["current_size"].is_null());
    assert_eq!(removed_change["delta"], -11);

    let explicit_csv_output = temp.0.join("比较结果-explicit.csv");
    let explicit_csv = cli(&[
        "compare",
        path_arg(&old_snapshot),
        path_arg(&new_snapshot),
        "--format",
        "csv",
        "--output",
        path_arg(&explicit_csv_output),
    ]);
    assert!(
        explicit_csv.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit_csv.stderr)
    );
    assert_eq!(
        fs::read_to_string(explicit_csv_output).unwrap(),
        expected_csv
    );

    let other_root = temp.0.join("另一个扫描目录");
    fs::create_dir_all(&other_root).unwrap();
    fs::write(other_root.join("不同根目录文件"), b"other").unwrap();
    let other_snapshot = temp.0.join("其他根目录.snapshot");
    let save_other = cli(&[
        "snapshot",
        path_arg(&other_root),
        "--output",
        path_arg(&other_snapshot),
    ]);
    assert!(
        save_other.status.success(),
        "{}",
        String::from_utf8_lossy(&save_other.stderr)
    );

    let rejected_csv = temp.0.join("不应生成.csv");
    let rejected = cli(&[
        "compare",
        path_arg(&old_snapshot),
        path_arg(&other_snapshot),
        "--output",
        path_arg(&rejected_csv),
    ]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains(
            "两个快照对应的扫描根目录范围不同，无法可靠比较；新增、消失和大小变化均不可判定"
        ),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    assert!(!rejected_csv.exists());
}

fn json_string(value: &str) -> String {
    let mut encoded = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => encoded.push_str("\\\""),
            '\\' => encoded.push_str("\\\\"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            character => encoded.push(character),
        }
    }
    encoded.push('"');
    encoded
}
