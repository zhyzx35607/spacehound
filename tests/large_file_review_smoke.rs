use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "spacehound-large-file-smoke-{}-{id}",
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

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn post(address: &str, endpoint: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "POST {endpoint} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn form_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write as _;
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

#[test]
fn cli_filters_and_exports_a_manifest_while_web_displays_selectable_large_files() {
    let temp = TempDir::new();
    let root = temp.0.join("扫描目录");
    let keep = root.join("保留目录");
    let other = root.join("其他目录");
    fs::create_dir_all(&keep).unwrap();
    fs::create_dir_all(&other).unwrap();

    let largest = keep.join("较大-20.txt");
    let next = keep.join("较小-12.txt");
    let wrong_type = keep.join("排除-40.bin");
    let too_small = keep.join("排除-4.txt");
    let wrong_directory = other.join("排除-99.txt");
    for (path, size, byte) in [
        (&largest, 20, b'a'),
        (&next, 12, b'b'),
        (&wrong_type, 40, b'c'),
        (&too_small, 4, b'd'),
        (&wrong_directory, 99, b'e'),
    ] {
        fs::write(path, vec![byte; size]).unwrap();
    }

    let manifest = temp.0.join("清理候选.csv");
    let cli = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "large-files",
            root.to_str().unwrap(),
            "--min-size",
            "10",
            "--directory",
            "保留目录",
            "--type",
            ".txt",
            "--output",
            manifest.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let cli_stdout = String::from_utf8_lossy(&cli.stdout);
    assert!(cli_stdout.contains("大文件报告已写入"), "{cli_stdout}");
    assert!(cli_stdout.contains("格式：CSV"), "{cli_stdout}");
    assert!(cli_stdout.contains("仅报告，不删除文件"), "{cli_stdout}");

    let csv = fs::read_to_string(&manifest).unwrap();
    assert!(csv.contains("路径"), "{csv}");
    assert!(csv.contains("大小"), "{csv}");
    assert!(csv.contains("类型"), "{csv}");
    assert!(csv.contains(largest.to_str().unwrap()), "{csv}");
    assert!(csv.contains(next.to_str().unwrap()), "{csv}");
    for excluded in [&wrong_type, &too_small, &wrong_directory] {
        assert!(!csv.contains(excluded.to_str().unwrap()), "{csv}");
    }
    assert!(
        csv.find(largest.to_str().unwrap()).unwrap() < csv.find(next.to_str().unwrap()).unwrap(),
        "清单应按文件大小从大到小排列：{csv}"
    );

    let markdown_manifest = temp.0.join("清理候选.md");
    let markdown_cli = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "large-files",
            root.to_str().unwrap(),
            "--min-size",
            "10",
            "--directory",
            "保留目录",
            "--type",
            ".txt",
            "--output",
            markdown_manifest.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        markdown_cli.status.success(),
        "{}",
        String::from_utf8_lossy(&markdown_cli.stderr)
    );
    let markdown_cli_stdout = String::from_utf8_lossy(&markdown_cli.stdout);
    assert!(
        markdown_cli_stdout.contains("格式：Markdown"),
        "{markdown_cli_stdout}"
    );
    let markdown = fs::read_to_string(&markdown_manifest).unwrap();
    assert!(
        markdown.contains("| 文件路径 | 大小_字节 | 文件类型 |"),
        "{markdown}"
    );
    assert!(
        markdown.contains(&format!("| {} | 20 | .txt |", largest.display())),
        "{markdown}"
    );
    assert!(
        markdown.contains(&format!("| {} | 12 | .txt |", next.display())),
        "{markdown}"
    );
    assert!(
        !markdown.contains(wrong_type.to_str().unwrap()),
        "{markdown}"
    );
    assert!(
        !markdown.contains(too_small.to_str().unwrap()),
        "{markdown}"
    );
    assert!(
        markdown.find(largest.to_str().unwrap()).unwrap()
            < markdown.find(next.to_str().unwrap()).unwrap(),
        "Markdown 清单应按文件大小从大到小排列：{markdown}"
    );

    let hard_link_alias = temp.0.join("扫描文件的外部硬链接.csv");
    fs::hard_link(&largest, &hard_link_alias).unwrap();
    let overwrite_alias = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "large-files",
            root.to_str().unwrap(),
            "--output",
            hard_link_alias.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        overwrite_alias.status.success(),
        "{}",
        String::from_utf8_lossy(&overwrite_alias.stderr)
    );
    assert!(fs::read_to_string(&hard_link_alias)
        .unwrap()
        .contains("路径"));
    assert_eq!(fs::read(&largest).unwrap(), vec![b'a'; 20]);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args(["web", root.to_str().unwrap(), "--bind", &address])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    let mut page = None;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        match TcpStream::connect(&address) {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                stream
                    .write_all(b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n")
                    .unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).unwrap();
                page = Some(response);
                break;
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
    let page = page.expect("内嵌网页服务未能启动");
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    for marker in [
        "id=\"large-min-size\"",
        "id=\"large-directory\"",
        "id=\"large-type\"",
        "class=\"large-row\"",
        "class=\"large-select\"",
        "id=\"large-export-markdown\"",
        "导出所选 CSV 清单",
        "导出所选 Markdown 清单",
        "不会删除文件",
    ] {
        assert!(
            page.contains(marker),
            "缺少大文件筛选或导出界面元素 {marker}: {page}"
        );
    }
    for candidate in [&largest, &next, &wrong_type, &too_small, &wrong_directory] {
        assert!(page.contains(candidate.to_str().unwrap()), "{page}");
    }

    let body = [&largest, &wrong_type]
        .iter()
        .map(|path| format!("path={}", form_encode(path.to_str().unwrap())))
        .collect::<Vec<_>>()
        .join("&");
    let exported = post(&address, "/large-files.csv", &body);
    assert!(exported.starts_with("HTTP/1.1 200 OK"), "{exported}");
    assert!(
        exported.contains("Content-Disposition: attachment"),
        "{exported}"
    );
    let exported_csv = exported.split_once("\r\n\r\n").unwrap().1;
    assert!(
        exported_csv.contains(largest.to_str().unwrap()),
        "{exported_csv}"
    );
    assert!(
        exported_csv.contains(wrong_type.to_str().unwrap()),
        "{exported_csv}"
    );
    assert!(
        !exported_csv.contains(next.to_str().unwrap()),
        "{exported_csv}"
    );
    assert!(
        !exported_csv.contains(wrong_directory.to_str().unwrap()),
        "{exported_csv}"
    );

    let exported_markdown = post(&address, "/large-files.md", &body);
    assert!(
        exported_markdown.starts_with("HTTP/1.1 200 OK"),
        "{exported_markdown}"
    );
    assert!(
        exported_markdown.contains("Content-Type: text/markdown; charset=utf-8"),
        "{exported_markdown}"
    );
    assert!(
        exported_markdown.contains("filename=spacehound-large-files.md"),
        "{exported_markdown}"
    );
    let exported_markdown_body = exported_markdown.split_once("\r\n\r\n").unwrap().1;
    assert!(
        exported_markdown_body.contains(&format!("| {} | 20 | .txt |", largest.display())),
        "{exported_markdown_body}"
    );
    assert!(
        exported_markdown_body.contains(&format!("| {} | 40 | .bin |", wrong_type.display())),
        "{exported_markdown_body}"
    );
    assert!(
        !exported_markdown_body.contains(next.to_str().unwrap()),
        "{exported_markdown_body}"
    );

    // Export creates a review list only; the source files must remain intact.
    for (path, size, byte) in [
        (&largest, 20, b'a'),
        (&next, 12, b'b'),
        (&wrong_type, 40, b'c'),
        (&too_small, 4, b'd'),
        (&wrong_directory, 99, b'e'),
    ] {
        assert_eq!(fs::read(path).unwrap(), vec![byte; size]);
    }
}

#[cfg(unix)]
#[test]
fn allocated_sort_displays_metadata_and_orders_sparse_files_by_allocated_size() {
    use std::io::{Seek, SeekFrom};
    use std::os::unix::fs::MetadataExt;

    let temp = TempDir::new();
    let root = temp.0.join("allocated-size-scan");
    fs::create_dir_all(&root).unwrap();

    let sparse_path = root.join("sparse.bin");
    let sparse_length = 32 * 1024 * 1024_u64;
    let mut sparse_file = fs::File::create(&sparse_path).unwrap();
    sparse_file.set_len(sparse_length).unwrap();
    sparse_file
        .seek(SeekFrom::Start(sparse_length - 1))
        .unwrap();
    sparse_file.write_all(b"s").unwrap();
    drop(sparse_file);

    let dense_path = root.join("dense.bin");
    let dense_length = 4 * 1024 * 1024;
    let mut state = 0x1234_5678_u32;
    let dense_content = (0..dense_length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect::<Vec<_>>();
    fs::write(&dense_path, dense_content).unwrap();

    let sparse_allocated = fs::metadata(&sparse_path).unwrap().blocks() * 512;
    let dense_allocated = fs::metadata(&dense_path).unwrap().blocks() * 512;
    assert!(
        dense_allocated > sparse_allocated,
        "test filesystem did not distinguish allocated blocks: dense={dense_allocated}, sparse={sparse_allocated}"
    );

    let mut expected = vec![
        (&sparse_path, sparse_allocated),
        (&dense_path, dense_allocated),
    ];
    expected.sort_by(|(left_path, left_size), (right_path, right_size)| {
        right_size
            .cmp(left_size)
            .then_with(|| left_path.cmp(right_path))
    });

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "large-files",
            root.to_str().unwrap(),
            "--sort-by",
            "allocated",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("实际分配空间从大到小"), "{stdout}");
    assert!(stdout.contains("分配大小"), "{stdout}");

    let rows = stdout
        .lines()
        .filter(|line| {
            line.contains(sparse_path.to_str().unwrap())
                || line.contains(dense_path.to_str().unwrap())
        })
        .collect::<Vec<_>>();
    let actual_paths = rows
        .iter()
        .map(|row| {
            if row.contains(sparse_path.to_str().unwrap()) {
                &sparse_path
            } else {
                &dense_path
            }
        })
        .collect::<Vec<_>>();
    let expected_paths = expected.iter().map(|(path, _)| *path).collect::<Vec<_>>();
    assert_eq!(actual_paths, expected_paths, "{stdout}");

    for (path, allocated) in expected {
        let row = rows
            .iter()
            .find(|row| row.contains(path.to_str().unwrap()))
            .unwrap();
        assert!(
            row.contains(&format_allocated_bytes(allocated)),
            "expected allocation metadata for {} in row {row}",
            path.display()
        );
    }
}

#[cfg(unix)]
fn format_allocated_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
