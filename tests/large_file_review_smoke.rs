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
        let path = std::env::current_dir().unwrap().join(format!(
            ".spacehound-large-file-smoke-{}-{id}",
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

fn post(address: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "POST /large-files.csv HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
    assert!(cli_stdout.contains("清理候选清单已写入"), "{cli_stdout}");
    assert!(cli_stdout.contains("不会删除"), "{cli_stdout}");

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
        "导出所选清理清单",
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
    let exported = post(&address, &body);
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
