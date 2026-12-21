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

#[test]
fn scan_command_exports_full_json_report_when_report_options_are_present() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("second.txt"), b"duplicate-data").unwrap();
    fs::write(root.join("first.txt"), b"duplicate-data").unwrap();
    fs::write(root.join("other.bin"), b"other").unwrap();
    let output_path = temp.0.join("spacehound-report.json");

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan"])
        .arg(&root)
        .args(["--group-by", "extension", "--duplicates", "--output"])
        .arg(&output_path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let report = fs::read_to_string(output_path).unwrap();
    assert!(report.contains("\"group_by\": \"extension\""), "{report}");
    assert!(report.contains("\"type_stats\""), "{report}");
    assert!(report.contains("\"duplicate_groups\": ["), "{report}");
    assert!(report.contains("\"reclaimable_bytes\": 14"), "{report}");
}

#[test]
fn scan_command_exports_csv_report_and_sorts_files_by_size() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("small.txt"), b"a").unwrap();
    fs::write(root.join("large.bin"), b"larger").unwrap();
    let output_path = temp.0.join("spacehound-report.csv");

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan"])
        .arg(&root)
        .args(["--group-by", "size", "--output"])
        .arg(&output_path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = fs::read_to_string(output_path).unwrap();
    assert!(
        report.starts_with("\u{feff}record_type,root,path"),
        "{report}"
    );
    assert!(report.contains("\"report\","), "{report}");
    let large_position = report.find("large.bin").unwrap();
    let small_position = report.find("small.txt").unwrap();
    assert!(large_position < small_position, "{report}");
}

#[test]
fn scan_command_filters_files_exports_csv_and_reports_no_matches() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    let matching_directory = root.join("media/photos");
    let outside_directory = root.join("media/other");
    fs::create_dir_all(&matching_directory).unwrap();
    fs::create_dir_all(&outside_directory).unwrap();
    let matching_file = matching_directory.join("keep,\"cover\".JPG");
    let small_file = matching_directory.join("small.jpg");
    let other_extension = matching_directory.join("keep.png");
    let outside_file = outside_directory.join("outside.jpg");
    fs::write(&matching_file, vec![b'a'; 32]).unwrap();
    fs::write(&small_file, vec![b'b'; 8]).unwrap();
    fs::write(&other_extension, vec![b'c'; 32]).unwrap();
    fs::write(&outside_file, vec![b'd'; 32]).unwrap();
    let modified = UNIX_EPOCH + Duration::from_secs(1_760_000_000);
    set_modified(&matching_file, modified);
    let export_path = temp.0.join("filtered.csv");

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan"])
        .arg(&root)
        .args([
            "--file-type",
            "image",
            "--extension",
            ".jpg",
            "--directory",
            "media/photos",
            "--min-size",
            "16",
            "--export-filtered-csv",
        ])
        .arg(&export_path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let matching_path = matching_file.canonicalize().unwrap();
    assert!(stdout.contains("匹配文件：1 个"), "{stdout}");
    assert!(stdout.contains("32 B"), "{stdout}");
    assert!(stdout.contains("2025-10-09T08:53:20Z"), "{stdout}");
    assert!(stdout.contains("图片"), "{stdout}");
    assert!(
        stdout.contains(&matching_path.display().to_string()),
        "{stdout}"
    );
    assert!(!stdout.contains("small.jpg"), "{stdout}");
    assert!(!stdout.contains("keep.png"), "{stdout}");
    assert!(!stdout.contains("outside.jpg"), "{stdout}");

    let csv = fs::read_to_string(export_path).unwrap();
    assert!(
        csv.starts_with("\u{feff}路径,大小_字节,最后修改时间,文件类型\r\n"),
        "{csv}"
    );
    assert!(
        csv.contains(&format!(
            "\"{}\",\"32\",\"2025-10-09T08:53:20Z\",\"图片\"\r\n",
            matching_path.display().to_string().replace('"', "\"\"")
        )),
        "{csv}"
    );
    assert!(!csv.contains("small.jpg"), "{csv}");

    let no_match = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan"])
        .arg(&root)
        .args(["--file-type", "image", "--extension", ".gif"])
        .output()
        .unwrap();
    assert!(
        no_match.status.success(),
        "{}",
        String::from_utf8_lossy(&no_match.stderr)
    );
    let no_match_stdout = String::from_utf8_lossy(&no_match.stdout);
    assert!(
        no_match_stdout.contains("没有匹配的文件"),
        "{no_match_stdout}"
    );
}

#[test]
fn scan_command_output_remains_a_snapshot_without_report_options() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("sample.txt"), b"snapshot input").unwrap();
    let json_snapshot = temp.0.join("snapshot.json");
    let binary_snapshot = temp.0.join("snapshot.bin");

    for path in [&json_snapshot, &binary_snapshot] {
        let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args(["scan"])
            .arg(&root)
            .args(["--output"])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let json_snapshot = fs::read_to_string(json_snapshot).unwrap();
    assert!(json_snapshot.contains("\"captured_at\""), "{json_snapshot}");
    assert!(
        !json_snapshot.contains("\"duplicate_groups\""),
        "{json_snapshot}"
    );
    let binary_snapshot = fs::read(binary_snapshot).unwrap();
    assert!(binary_snapshot.starts_with(b"SPACEHOUND-SNAPSHOT\0"));
}

#[test]
fn snapshot_help_describes_the_save_select_compare_workflow() {
    for (arguments, expected) in [
        (
            ["snapshot", "--help"].as_slice(),
            [
                "spacehound snapshot /资料 --name baseline",
                "spacehound snapshots /资料",
                "spacehound compare baseline current --root /资料",
                "也可将快照文件路径与当前目录直接比较",
            ]
            .as_slice(),
        ),
        (
            ["snapshots", "--help"].as_slice(),
            [
                "spacehound snapshots /资料",
                "spacehound compare baseline current --root /资料",
            ]
            .as_slice(),
        ),
        (
            ["compare", "--help"].as_slice(),
            [
                "增长目录按净增长量从大到小排列",
                "缩减目录按缩减量从大到小单独排列",
            ]
            .as_slice(),
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let help = String::from_utf8(output.stdout).unwrap();
        for snippet in expected {
            assert!(help.contains(snippet), "missing {snippet:?} in:\n{help}");
        }
    }
}

#[test]
fn snapshot_comparison_lists_directories_by_growth_amount() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    let small_directory = root.join("small-growth");
    let large_directory = root.join("large-growth");
    fs::create_dir_all(&small_directory).unwrap();
    fs::create_dir_all(&large_directory).unwrap();
    let root_argument = root.to_str().unwrap();

    let baseline = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["snapshot", root_argument, "--name", "baseline"])
        .output()
        .unwrap();
    assert!(
        baseline.status.success(),
        "{}",
        String::from_utf8_lossy(&baseline.stderr)
    );

    fs::write(small_directory.join("small.txt"), b"small!!").unwrap();
    fs::write(large_directory.join("large.txt"), vec![b'l'; 31]).unwrap();
    let current = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["snapshot", root_argument, "--name", "current"])
        .output()
        .unwrap();
    assert!(
        current.status.success(),
        "{}",
        String::from_utf8_lossy(&current.stderr)
    );

    let compared = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["compare", "baseline", "current", "--root", root_argument])
        .output()
        .unwrap();
    assert!(
        compared.status.success(),
        "{}",
        String::from_utf8_lossy(&compared.stderr)
    );
    let report = String::from_utf8(compared.stdout).unwrap();
    let large_position = report
        .find(
            &large_directory
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
        )
        .unwrap();
    let small_position = report
        .find(
            &small_directory
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
        )
        .unwrap();
    assert!(large_position < small_position, "{report}");
}

fn set_modified(path: &Path, modified: SystemTime) {
    File::open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
}
