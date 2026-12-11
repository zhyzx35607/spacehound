use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::current_dir()
            .unwrap()
            .join(format!(".web-smoke-{}-{id}", std::process::id()));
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

fn get(address: &str, route: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "GET {route} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn real_web_server_renders_duplicate_paths_and_downloads_csv() {
    let temp = TempDir::new();
    let first = temp.0.join("照片-原件.txt");
    let second = temp.0.join("备份-copy.dat");
    fs::write(&first, b"same complete contents").unwrap();
    fs::write(&second, b"same complete contents").unwrap();
    let content = b"same complete contents";

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args(["web", temp.0.to_str().unwrap(), "--bind", &address])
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
    assert!(page.contains("<details class=\"group\""), "{page}");
    assert!(page.contains(first.to_str().unwrap()), "{page}");
    assert!(page.contains(second.to_str().unwrap()), "{page}");
    assert!(page.contains("复制路径"), "{page}");

    let csv = get(&address, "/duplicates.csv");
    assert!(csv.starts_with("HTTP/1.1 200 OK"), "{csv}");
    assert!(
        csv.to_ascii_lowercase()
            .contains("content-disposition: attachment; filename=spacehound-duplicates.csv"),
        "{csv}"
    );
    assert!(csv.contains("文件路径"), "{csv}");
    assert!(csv.contains(first.to_str().unwrap()), "{csv}");
    assert!(csv.contains(second.to_str().unwrap()), "{csv}");

    assert_eq!(fs::read(&first).unwrap(), content);
    assert_eq!(fs::read(&second).unwrap(), content);
}
