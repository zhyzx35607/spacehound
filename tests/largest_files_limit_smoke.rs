use std::fs;
use std::path::{Path, PathBuf};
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
            "spacehound-largest-files-limit-smoke-{}-{id}",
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

fn create_fixture_file(root: &Path, directory: &str, name: &str, size: usize) -> PathBuf {
    let directory = root.join(directory);
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    fs::write(&path, vec![b'x'; size]).unwrap();
    path
}

fn run_large_files(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn large_files_supports_size_and_directory_ordering_with_limits_and_csv() {
    let temp = TempDir::new();
    let root = temp.0.join("扫描 目录");
    let alpha_a = create_fixture_file(&root, "alpha 目录", "a 最大 文件.bin", 120);
    let alpha_m = create_fixture_file(&root, "alpha 目录", "m 中间 文件.bin", 10);
    let alpha_z = create_fixture_file(&root, "alpha 目录", "z 较小 文件.bin", 110);
    let beta_a = create_fixture_file(&root, "beta 目录", "a 最大 文件.bin", 90);
    let beta_m = create_fixture_file(&root, "beta 目录", "m 中间 文件.bin", 20);
    let beta_z = create_fixture_file(&root, "beta 目录", "z 较小 文件.bin", 80);
    let gamma_a = create_fixture_file(&root, "gamma 目录", "a 最大 文件.bin", 70);
    let gamma_m = create_fixture_file(&root, "gamma 目录", "m 中间 文件.bin", 30);
    let gamma_z = create_fixture_file(&root, "gamma 目录", "z 较小 文件.bin", 60);
    let zeta_a = create_fixture_file(&root, "zeta 目录", "a 最大 文件.bin", 50);
    let zeta_m = create_fixture_file(&root, "zeta 目录", "m 中间 文件.bin", 1);
    let zeta_z = create_fixture_file(&root, "zeta 目录", "z 较小 文件.bin", 40);

    let terminal_limit = run_large_files(&["large-files", root.to_str().unwrap(), "--limit", "2"]);
    assert!(
        terminal_limit.status.success(),
        "{}",
        String::from_utf8_lossy(&terminal_limit.stderr)
    );
    let terminal_stdout = String::from_utf8_lossy(&terminal_limit.stdout);
    assert!(
        terminal_stdout.contains("2 个符合条件的文件（按大小从大到小；不会删除文件）："),
        "{terminal_stdout}"
    );
    assert_eq!(
        terminal_stdout
            .lines()
            .filter(|line| line.contains(".bin"))
            .count(),
        2,
        "{terminal_stdout}"
    );
    assert!(
        terminal_stdout.contains(&format!(
            "{:>12}  {:<14}  {}",
            "120 B",
            ".bin",
            alpha_a.display()
        )),
        "终端应输出精确容量和含中文、空格的路径：{terminal_stdout}"
    );
    assert!(
        terminal_stdout.contains(&format!(
            "{:>12}  {:<14}  {}",
            "110 B",
            ".bin",
            alpha_z.display()
        )),
        "终端应按大小降序显示容量及完整路径：{terminal_stdout}"
    );
    assert!(
        terminal_stdout.find(alpha_a.to_str().unwrap()).unwrap()
            < terminal_stdout.find(alpha_z.to_str().unwrap()).unwrap(),
        "终端结果应按文件大小从大到小排列：{terminal_stdout}"
    );

    let default_csv_path = temp.0.join("默认 限制 清单.csv");
    let default_limit = run_large_files(&[
        "large-files",
        root.to_str().unwrap(),
        "--output",
        default_csv_path.to_str().unwrap(),
    ]);
    assert!(
        default_limit.status.success(),
        "{}",
        String::from_utf8_lossy(&default_limit.stderr)
    );
    let default_stdout = String::from_utf8_lossy(&default_limit.stdout);
    assert!(default_stdout.contains("10 个文件"), "{default_stdout}");
    assert!(
        default_stdout.contains("按大小从大到小排序"),
        "{default_stdout}"
    );
    let default_csv = fs::read_to_string(default_csv_path).unwrap();
    assert!(default_csv.starts_with('\u{feff}'), "{default_csv}");
    assert!(
        default_csv.contains("文件路径,大小_字节,文件类型"),
        "{default_csv}"
    );
    assert_eq!(default_csv.lines().count(), 11, "{default_csv}");
    let size_order = [
        (&alpha_a, 120),
        (&alpha_z, 110),
        (&beta_a, 90),
        (&beta_z, 80),
        (&gamma_a, 70),
        (&gamma_z, 60),
        (&zeta_a, 50),
        (&zeta_z, 40),
        (&gamma_m, 30),
        (&beta_m, 20),
    ];
    for (path, size) in size_order {
        assert!(
            default_csv.contains(&format!("\"{}\"", path.display())),
            "{default_csv}"
        );
        assert!(
            default_csv.contains(&format!("\"{}\",{},\".bin\"", path.display(), size)),
            "清单应保留精确字节数及含中文、空格的路径：{default_csv}"
        );
    }
    for path in [&alpha_m, &zeta_m] {
        assert!(
            !default_csv.contains(path.to_str().unwrap()),
            "{default_csv}"
        );
    }
    assert!(
        default_csv.find(alpha_a.to_str().unwrap()).unwrap()
            < default_csv.find(alpha_z.to_str().unwrap()).unwrap()
            && default_csv.find(alpha_z.to_str().unwrap()).unwrap()
                < default_csv.find(beta_a.to_str().unwrap()).unwrap(),
        "CSV 清单应按文件大小从大到小排列：{default_csv}"
    );

    let directory_csv_path = temp.0.join("目录 排序 清单.csv");
    let directory_order = run_large_files(&[
        "large-files",
        root.to_str().unwrap(),
        "--sort-by",
        "directory",
        "--limit",
        "4",
        "--output",
        directory_csv_path.to_str().unwrap(),
    ]);
    assert!(
        directory_order.status.success(),
        "{}",
        String::from_utf8_lossy(&directory_order.stderr)
    );
    let directory_stdout = String::from_utf8_lossy(&directory_order.stdout);
    assert!(directory_stdout.contains("4 个文件"), "{directory_stdout}");
    assert!(
        directory_stdout.contains("按父目录和完整路径升序排序"),
        "{directory_stdout}"
    );
    let directory_csv = fs::read_to_string(directory_csv_path).unwrap();
    assert_eq!(directory_csv.lines().count(), 5, "{directory_csv}");
    let directory_ordered_paths = [&alpha_a, &alpha_m, &alpha_z, &beta_a];
    for (index, path) in directory_ordered_paths.iter().enumerate() {
        assert!(
            directory_csv.contains(&format!("\"{}\"", path.display())),
            "{directory_csv}"
        );
        if let Some(next_path) = directory_ordered_paths.get(index + 1) {
            assert!(
                directory_csv.find(path.to_str().unwrap()).unwrap()
                    < directory_csv.find(next_path.to_str().unwrap()).unwrap(),
                "清单应先按父目录、再按完整路径排序：{directory_csv}"
            );
        }
    }
    assert!(
        !directory_csv.contains(beta_z.to_str().unwrap()),
        "{directory_csv}"
    );
}
