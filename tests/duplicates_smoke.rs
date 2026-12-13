use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("duplicates-smoke-{}-{id}", std::process::id()));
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
fn duplicates_command_reports_content_and_hardlink_reclaimable_space() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();
    let left = root.join("left");
    let right = root.join("right");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();

    let same_name_a = left.join("same.txt");
    let same_name_b = right.join("same.txt");
    fs::write(&same_name_a, b"content-alpha").unwrap();
    fs::write(&same_name_b, b"content-bravo").unwrap();

    let original = root.join("photo.bin");
    let copy = root.join("archive-copy.dat");
    let hard_link = root.join("photo-hardlink.bin");
    fs::write(&original, b"copy-content").unwrap();
    fs::write(&copy, b"copy-content").unwrap();
    fs::hard_link(&original, &hard_link).unwrap();
    let larger_saving_a = root.join("other-a.bin");
    let larger_saving_b = root.join("other-b.bin");
    let larger_saving_content = b"some text 12345";
    fs::write(&larger_saving_a, larger_saving_content).unwrap();
    fs::write(&larger_saving_b, larger_saving_content).unwrap();
    let ordinary = root.join("ordinary.txt");
    fs::write(&ordinary, b"single file").unwrap();
    let csv_path = temp.0.join("duplicates.csv");

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "duplicates",
            root.to_str().unwrap(),
            "--output",
            csv_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();

    assert!(stdout.contains("2 组"), "{stdout}");
    assert!(stdout.contains("重复文件占用 66 B"), "{stdout}");
    assert!(stdout.contains("可释放空间 27 B"), "{stdout}");
    assert!(
        stdout.find(larger_saving_a.to_str().unwrap()).unwrap()
            < stdout.find(original.to_str().unwrap()).unwrap(),
        "重复组应按可释放空间排序：{stdout}"
    );
    for path in [&original, &copy, &hard_link] {
        assert!(stdout.contains(path.to_str().unwrap()), "{stdout}");
    }
    assert!(
        stdout.contains("硬链接：本组内 2 个路径指向同一文件"),
        "{stdout}"
    );
    assert!(
        stdout.contains("独立文件（本组内未发现其他硬链接路径）"),
        "{stdout}"
    );
    assert!(
        stdout.contains(larger_saving_a.to_str().unwrap()),
        "{stdout}"
    );
    assert!(
        stdout.contains(larger_saving_b.to_str().unwrap()),
        "{stdout}"
    );
    assert!(stdout.contains("重复文件清单已导出"), "{stdout}");
    assert!(!stdout.contains(same_name_a.to_str().unwrap()), "{stdout}");
    assert!(!stdout.contains(same_name_b.to_str().unwrap()), "{stdout}");
    assert!(!stdout.contains(ordinary.to_str().unwrap()), "{stdout}");

    let csv = fs::read_to_string(&csv_path).unwrap();
    assert!(csv.starts_with('\u{feff}'), "{csv}");
    assert!(
        csv.contains(
            "重复组,单个文件大小_字节,文件数,文件占用合计_字节,可释放空间_字节,硬链接关系,文件路径"
        ),
        "{csv}"
    );
    assert!(csv.contains("硬链接：本组内 2 个路径指向同一文件"), "{csv}");
    assert!(
        csv.contains("独立文件（本组内未发现其他硬链接路径）"),
        "{csv}"
    );
    for path in [
        &original,
        &copy,
        &hard_link,
        &larger_saving_a,
        &larger_saving_b,
    ] {
        assert!(csv.contains(&format!("\"{}\"", path.display())), "{csv}");
    }
    assert!(!csv.contains(same_name_a.to_str().unwrap()), "{csv}");
    assert!(!csv.contains(same_name_b.to_str().unwrap()), "{csv}");
    assert!(!csv.contains(ordinary.to_str().unwrap()), "{csv}");
    assert!(
        csv.find(larger_saving_a.to_str().unwrap()).unwrap()
            < csv.find(original.to_str().unwrap()).unwrap(),
        "CSV 应按可释放空间排序：{csv}"
    );

    assert_eq!(fs::read(&same_name_a).unwrap(), b"content-alpha");
    assert_eq!(fs::read(&same_name_b).unwrap(), b"content-bravo");
    assert_eq!(fs::read(&original).unwrap(), b"copy-content");
    assert_eq!(fs::read(&copy).unwrap(), b"copy-content");
    assert_eq!(fs::read(&hard_link).unwrap(), b"copy-content");
    assert_eq!(fs::read(&larger_saving_a).unwrap(), larger_saving_content);
    assert_eq!(fs::read(&larger_saving_b).unwrap(), larger_saving_content);
    assert_eq!(fs::read(&ordinary).unwrap(), b"single file");

    let inside_scan_csv = root.join("inside.csv");
    let inside_scan_export = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "duplicates",
            root.to_str().unwrap(),
            "--output",
            inside_scan_csv.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!inside_scan_export.status.success());
    assert!(!inside_scan_csv.exists());

    #[cfg(unix)]
    {
        let dangling_target = root.join("dangling-target.csv");
        let dangling_link = temp.0.join("dangling-link.csv");
        symlink(&dangling_target, &dangling_link).unwrap();
        let symlink_export = Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args([
                "duplicates",
                root.to_str().unwrap(),
                "--output",
                dangling_link.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!symlink_export.status.success());
        assert!(!dangling_target.exists());
    }
}
