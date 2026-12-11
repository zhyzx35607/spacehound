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
            .join(format!(".folder-treemap-smoke-{}-{id}", std::process::id()));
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

fn get_page(address: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    write!(
        stream,
        "GET / HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

#[test]
fn treemap_command_and_embedded_web_show_size_sorted_folder_tree() {
    let temp = TempDir::new();
    let root = temp.0.join("待检查");
    let nested = root.join("资料").join("深层");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(root.join("媒体")).unwrap();
    fs::write(root.join("资料").join("大文件.bin"), vec![b'a'; 23]).unwrap();
    fs::write(nested.join("嵌套.txt"), vec![b'b'; 7]).unwrap();
    fs::write(root.join("媒体").join("片段.bin"), vec![b'c'; 13]).unwrap();
    fs::write(root.join("小文件.bin"), vec![b'd'; 3]).unwrap();

    let scan = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["treemap", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    let stdout = String::from_utf8(scan.stdout).unwrap();
    let tree_start = stdout.find("目录树状图").expect("命令结果缺少目录树状图");
    let tree = &stdout[tree_start..];
    let root_entry = format!("{} (46 B)", root.display());
    assert!(
        tree.contains(&root_entry),
        "扫描树缺少 {root_entry}：{tree}"
    );
    for (path, kind, size) in [
        (root.join("资料"), "目录", 30),
        (nested.clone(), "目录", 7),
        (root.join("资料").join("大文件.bin"), "文件", 23),
        (nested.join("嵌套.txt"), "文件", 7),
        (root.join("媒体"), "目录", 13),
        (root.join("媒体").join("片段.bin"), "文件", 13),
        (root.join("小文件.bin"), "文件", 3),
    ] {
        let entry = format!("{}  {kind} ({size} B)", path.display());
        assert!(tree.contains(&entry), "扫描树缺少 {entry}：{tree}");
    }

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

    let mut response = None;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if let Ok(page) = get_page(&address) {
            response = Some(page);
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let response = response.expect("内嵌网页服务未能启动");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    let page = response.split_once("\r\n\r\n").unwrap().1;
    let tree_start = page
        .find("id=\"folder-treemap\"")
        .expect("网页缺少目录树状图");
    let tree = &page[tree_start..];
    assert!(tree.contains("class=\"treemap-directory\""), "{tree}");
    for size in [46, 30, 23, 7, 13, 3] {
        assert!(tree.contains(&format!("data-size=\"{size}\"")), "{tree}");
        assert!(tree.contains(&format!("{size} B（{size} 字节）")), "{tree}");
    }
    assert!(
        tree.contains("<details class=\"treemap-directory\""),
        "{tree}"
    );
    let parent_directory = tree.find("<details class=\"treemap-directory\"").unwrap();
    let nested_directory = tree[parent_directory + 1..]
        .find("<details class=\"treemap-directory\"")
        .map(|offset| parent_directory + 1 + offset)
        .expect("网页未显示可继续展开的子目录");
    assert!(
        tree[parent_directory..nested_directory].contains("资料")
            && tree[nested_directory..].contains("深层"),
        "网页目录展开层级不正确：{tree}"
    );
    assert!(tree.contains("data-order=\"desc\""), "{tree}");
    assert!(tree.contains("资料") && tree.contains("深层"), "{tree}");
    assert!(
        tree.contains("大文件.bin") && tree.contains("嵌套.txt"),
        "{tree}"
    );
    assert!(
        tree.contains("媒体") && tree.contains("片段.bin") && tree.contains("小文件.bin"),
        "{tree}"
    );
    assert!(
        tree.contains("class=\"treemap-sort\""),
        "网页缺少大小排序控件：{tree}"
    );
    assert!(
        tree.contains("class=\"open-location\""),
        "网页缺少位置打开控件：{tree}"
    );
    assert!(
        tree.contains("href=\"/open?path="),
        "网页缺少打开位置路由：{tree}"
    );
    assert!(
        page.contains("treemap-sort"),
        "网页缺少目录树排序交互：{page}"
    );
    assert!(
        page.contains("list.dataset.order==='desc'?'asc':'desc'")
            && page.contains("list.append(...entries)")
            && page.contains("按大小排序 ↑"),
        "网页排序控件未实现升降序切换：{page}"
    );

    let root_level = tree
        .split("<ul class=\"treemap-list\" data-order=\"desc\">")
        .nth(1)
        .unwrap()
        .split("</ul>")
        .next()
        .unwrap();
    let largest_directory = root_level.find("data-size=\"30\"").unwrap();
    let next_directory = root_level.find("data-size=\"13\"").unwrap();
    let smallest_file = root_level.find("data-size=\"3\"").unwrap();
    assert!(
        largest_directory < next_directory && next_directory < smallest_file,
        "网页根目录同级项目未按占用降序排列：{root_level}"
    );
}
