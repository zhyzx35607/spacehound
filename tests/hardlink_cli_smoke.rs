#[cfg(unix)]
#[test]
fn links_command_reports_scope_and_surviving_paths_without_promising_space_savings() {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("hardlink-cli-smoke-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn inspect(target: &Path, root: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args([
                "links",
                target.to_str().unwrap(),
                "--root",
                root.to_str().unwrap(),
            ])
            .output()
            .unwrap()
    }

    fn successful_output(output: Output) -> String {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir(&root).unwrap();
    let original = root.join("original.bin");
    let in_scope_link = root.join("inside-link.bin");
    let outside_link = temp.0.join("outside-link.bin");
    let symbolic_link = root.join("symbolic-link.bin");
    let independent_copy = root.join("same-content-copy.bin");
    let content = b"temporary hard-link inspection sample";
    fs::write(&original, content).unwrap();
    fs::hard_link(&original, &in_scope_link).unwrap();
    fs::hard_link(&original, &outside_link).unwrap();
    symlink(&original, &symbolic_link).unwrap();
    fs::write(&independent_copy, content).unwrap();

    let output = successful_output(inspect(&original, &root));
    assert!(
        output.contains("查找目录内找到 2 个同一文件路径"),
        "{output}"
    );
    assert!(output.contains("文件系统报告的硬链接总数：3"), "{output}");
    assert!(output.contains(original.to_str().unwrap()), "{output}");
    assert!(output.contains(in_scope_link.to_str().unwrap()), "{output}");
    assert!(!output.contains(outside_link.to_str().unwrap()), "{output}");
    assert!(
        !output.contains(symbolic_link.to_str().unwrap()),
        "{output}"
    );
    assert!(
        !output.contains(independent_copy.to_str().unwrap()),
        "{output}"
    );
    assert!(output.contains("1 个硬链接未在查找目录内找到"), "{output}");
    assert!(output.contains("不估算可释放空间"), "{output}");

    fs::remove_file(&original).unwrap();
    assert_eq!(fs::read(&in_scope_link).unwrap(), content);
    assert_eq!(fs::read(&outside_link).unwrap(), content);
    let output = successful_output(inspect(&in_scope_link, &root));
    assert!(
        output.contains("查找目录内找到 1 个同一文件路径"),
        "{output}"
    );
    assert!(output.contains("文件系统报告的硬链接总数：2"), "{output}");
    assert!(output.contains("1 个硬链接未在查找目录内找到"), "{output}");

    fs::remove_file(&outside_link).unwrap();
    assert_eq!(fs::read(&in_scope_link).unwrap(), content);
    let output = successful_output(inspect(&in_scope_link, &root));
    assert!(
        output.contains("查找目录内找到 1 个同一文件路径"),
        "{output}"
    );
    assert!(output.contains("文件系统报告的硬链接总数：1"), "{output}");
    assert!(output.contains("硬链接均已在查找目录内找到"), "{output}");
}
