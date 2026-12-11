use std::collections::BTreeMap;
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
            .join(format!(".filetype-smoke-{}-{id}", std::process::id()));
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

fn request(address: &str) -> std::io::Result<String> {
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
fn scan_and_web_report_file_type_space_from_the_same_file_set() {
    let temp = TempDir::new();
    let video_dir = temp.0.join("资料").join("视频");
    fs::create_dir_all(&video_dir).unwrap();
    fs::create_dir_all(temp.0.join("资料").join("图片")).unwrap();
    fs::create_dir_all(temp.0.join("归档")).unwrap();

    let largest_video = video_dir.join("片段.mKv");
    fs::write(video_dir.join("电影.MP4"), vec![b'v'; 17]).unwrap();
    fs::write(&largest_video, vec![b'V'; 29]).unwrap();
    fs::write(
        temp.0.join("资料").join("图片").join("照片.PnG"),
        vec![b'i'; 13],
    )
    .unwrap();
    fs::write(temp.0.join("声音.Mp3"), vec![b'a'; 19]).unwrap();
    fs::write(temp.0.join("归档").join("备份.ZiP"), vec![b'z'; 31]).unwrap();
    fs::write(temp.0.join("无扩展名"), vec![b'n'; 11]).unwrap();
    fs::write(temp.0.join("说明.txt"), vec![b't'; 23]).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["scan", temp.0.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut categories = BTreeMap::<String, (u64, u64)>::new();
    for line in stdout.lines().map(str::trim) {
        for label in ["视频", "图片", "音频", "压缩包", "其他"] {
            if let Some(rest) = line.strip_prefix(label) {
                let mut fields = rest.split_whitespace();
                let files = fields.next().unwrap().parse::<u64>().unwrap();
                assert_eq!(fields.next(), Some("个文件"), "{line}");
                let bytes = fields.next().unwrap().parse::<u64>().unwrap();
                assert_eq!(fields.next(), Some("B"), "{line}");
                categories.insert(label.to_owned(), (files, bytes));
            }
        }
    }
    assert_eq!(
        categories,
        BTreeMap::from([
            ("视频".to_owned(), (2, 46)),
            ("图片".to_owned(), (1, 13)),
            ("音频".to_owned(), (1, 19)),
            ("压缩包".to_owned(), (1, 31)),
            ("其他".to_owned(), (2, 34)),
        ])
    );
    assert_eq!(categories.values().map(|(files, _)| files).sum::<u64>(), 7);
    let total_bytes = categories.values().map(|(_, bytes)| bytes).sum::<u64>();
    assert_eq!(total_bytes, 143);
    assert!(stdout.contains("143 B"), "{stdout}");
    assert!(stdout.contains(".mkv"), "{stdout}");
    assert!(stdout.contains("[无扩展名]"), "{stdout}");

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

    let mut response = None;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if let Ok(page) = request(&address) {
            response = Some(page);
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let response = response.expect("内嵌网页服务未能启动");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    for label in ["视频", "图片", "音频", "压缩包", "其他"] {
        assert!(
            response.contains(&format!("data-category=\"{label}\"")),
            "网页缺少 {label} 分类：{response}"
        );
    }
    let page = response.split_once("\r\n\r\n").unwrap().1;
    for (label, (files, bytes)) in &categories {
        let category_start = page
            .find(&format!("data-category=\"{label}\""))
            .unwrap_or_else(|| panic!("网页缺少 {label} 分类"));
        let summary_end = page[category_start..]
            .find("</summary>")
            .map(|offset| category_start + offset)
            .expect("文件类型摘要没有结束标记");
        let summary = &page[category_start..summary_end];
        assert!(
            summary.contains(&format!("{files} 个文件")),
            "{label}: {summary}"
        );
        assert!(
            summary.contains(&format!("{bytes} B（{bytes} 字节）")),
            "{label}: {summary}"
        );
        assert!(
            summary.contains(&format!(
                "占全部空间 {:.1}%",
                *bytes as f64 * 100.0 / total_bytes as f64
            )),
            "{label}: {summary}"
        );
    }
    assert!(response.contains("data-extension=\".mkv\""), "{response}");

    let video_section_start = page
        .find("data-category=\"视频\"")
        .expect("网页缺少视频分类");
    let video_section = &page[video_section_start..];
    let max_path = largest_video.to_str().unwrap();
    let max_position = video_section
        .find(max_path)
        .expect("网页视频列表未显示最大视频的完整路径");
    let row_start = video_section[..max_position]
        .rfind("<tr class=\"type-file-row\"")
        .expect("最大视频不在文件类型表格行中");
    let row_end = video_section[max_position..]
        .find("</tr>")
        .map(|offset| max_position + offset + "</tr>".len())
        .expect("最大视频表格行没有结束标记");
    let row = &video_section[row_start..row_end];
    assert!(
        row.contains("data-size=\"29\""),
        "最大视频没有对应的类型行和真实大小：{row}"
    );
    assert!(
        row.contains("location-link") && row.contains("href=\"#treemap-directory-"),
        "最大视频没有目录跳转链接：{}",
        row
    );
    let directory_link = row
        .split("href=\"#")
        .nth(1)
        .and_then(|value| value.split('"').next())
        .expect("未找到最大视频的目录锚点");
    assert!(
        page.contains(&format!("id=\"{directory_link}\"")),
        "目录跳转目标不存在：{directory_link}"
    );
    assert!(
        row.contains(&format!("data-copy-path=\"{max_path}\"")),
        "最大视频没有完整路径复制操作：{}",
        row
    );
}
