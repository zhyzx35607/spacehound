use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::current_dir()
            .unwrap()
            .join(format!(".duplicates-smoke-{}-{id}", std::process::id()));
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
    let left = temp.0.join("left");
    let right = temp.0.join("right");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();

    let same_name_a = left.join("same.txt");
    let same_name_b = right.join("same.txt");
    fs::write(&same_name_a, b"content-alpha").unwrap();
    fs::write(&same_name_b, b"content-bravo").unwrap();

    let original = temp.0.join("photo.bin");
    let copy = temp.0.join("archive-copy.dat");
    let hard_link = temp.0.join("photo-hardlink.bin");
    fs::write(&original, b"copy-content").unwrap();
    fs::write(&copy, b"copy-content").unwrap();
    fs::hard_link(&original, &hard_link).unwrap();
    let larger_saving_a = temp.0.join("other-a.bin");
    let larger_saving_b = temp.0.join("other-b.bin");
    let larger_saving_content = b"some text 12345";
    fs::write(&larger_saving_a, larger_saving_content).unwrap();
    fs::write(&larger_saving_b, larger_saving_content).unwrap();
    let ordinary = temp.0.join("ordinary.txt");
    fs::write(&ordinary, b"single file").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["duplicates", temp.0.to_str().unwrap()])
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
        stdout.contains(larger_saving_a.to_str().unwrap()),
        "{stdout}"
    );
    assert!(
        stdout.contains(larger_saving_b.to_str().unwrap()),
        "{stdout}"
    );
    assert!(!stdout.contains(same_name_a.to_str().unwrap()), "{stdout}");
    assert!(!stdout.contains(same_name_b.to_str().unwrap()), "{stdout}");
    assert!(!stdout.contains(ordinary.to_str().unwrap()), "{stdout}");

    assert_eq!(fs::read(&same_name_a).unwrap(), b"content-alpha");
    assert_eq!(fs::read(&same_name_b).unwrap(), b"content-bravo");
    assert_eq!(fs::read(&original).unwrap(), b"copy-content");
    assert_eq!(fs::read(&copy).unwrap(), b"copy-content");
    assert_eq!(fs::read(&hard_link).unwrap(), b"copy-content");
    assert_eq!(fs::read(&larger_saving_a).unwrap(), larger_saving_content);
    assert_eq!(fs::read(&larger_saving_b).unwrap(), larger_saving_content);
    assert_eq!(fs::read(&ordinary).unwrap(), b"single file");
}
