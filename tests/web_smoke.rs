use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        Self::new_in(std::env::temp_dir())
    }

    fn new_in(parent: impl AsRef<std::path::Path>) -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = parent
            .as_ref()
            .join(format!("web-smoke-{}-{id}", std::process::id()));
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

fn post(address: &str, route: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "POST {route} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn response_body(response: &str) -> &str {
    response.split_once("\r\n\r\n").unwrap().1
}

fn encode_query_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[test]
fn archive_candidate_page_and_exports_preserve_time_filters_without_mutating_files() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir_all(&root).unwrap();
    let old = root.join("older-than-range.bin");
    let candidate = root.join("in-range-candidate.txt");
    let recent = root.join("newer-than-range.mp4");
    let now = SystemTime::now();
    let fixtures = [
        (&old, b"old file".as_slice(), 12),
        (&candidate, b"candidate file".as_slice(), 8),
        (&recent, b"recent file".as_slice(), 3),
    ];
    let mut original = Vec::new();
    for (path, contents, days_ago) in fixtures {
        fs::write(path, contents).unwrap();
        let modified = now - Duration::from_secs(days_ago * 24 * 60 * 60);
        fs::File::open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let actual_modified = fs::metadata(path).unwrap().modified().unwrap();
        original.push((path.to_path_buf(), contents.to_vec(), actual_modified));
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

    let mut ready = false;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if TcpStream::connect(&address).is_ok() {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "内嵌网页服务未能启动");

    let page = get(&address, "/?after=10d&before=5d");
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    let candidates = page
        .split_once("<section id=\"archive-candidates\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(candidates.contains("name=\"after\" type=\"text\" value=\"10d\""));
    assert!(candidates.contains("name=\"before\" type=\"text\" value=\"5d\""));
    assert!(candidates.contains("href=\"/archive-candidates.csv?after=10d&amp;before=5d\""));
    assert!(candidates.contains("href=\"/archive-candidates.md?after=10d&amp;before=5d\""));
    assert!(candidates.contains("路径</th><th>大小</th><th>最后修改时间</th>"));
    assert!(candidates.contains(candidate.file_name().unwrap().to_str().unwrap()));
    assert!(!candidates.contains(old.file_name().unwrap().to_str().unwrap()));
    assert!(!candidates.contains(recent.file_name().unwrap().to_str().unwrap()));

    let csv = get(&address, "/archive-candidates.csv?after=10d&before=5d");
    assert!(csv.starts_with("HTTP/1.1 200 OK"), "{csv}");
    assert!(csv.contains("路径,大小_字节,最后修改时间"), "{csv}");
    assert!(
        csv.contains(candidate.file_name().unwrap().to_str().unwrap()),
        "{csv}"
    );
    assert!(
        !csv.contains(old.file_name().unwrap().to_str().unwrap()),
        "{csv}"
    );
    assert!(
        !csv.contains(recent.file_name().unwrap().to_str().unwrap()),
        "{csv}"
    );

    let markdown = get(&address, "/archive-candidates.md?after=10d&before=5d");
    assert!(markdown.starts_with("HTTP/1.1 200 OK"), "{markdown}");
    assert!(
        markdown.contains("| 路径 | 大小_字节 | 最后修改时间 |"),
        "{markdown}"
    );
    assert!(
        markdown.contains(candidate.file_name().unwrap().to_str().unwrap()),
        "{markdown}"
    );
    assert!(
        !markdown.contains(old.file_name().unwrap().to_str().unwrap()),
        "{markdown}"
    );
    assert!(
        !markdown.contains(recent.file_name().unwrap().to_str().unwrap()),
        "{markdown}"
    );

    let invalid = get(&address, "/?after=not-a-date");
    assert!(invalid.starts_with("HTTP/1.1 400 Bad Request"), "{invalid}");

    for (path, contents, modified) in original {
        assert_eq!(fs::read(&path).unwrap(), contents);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    }
}

#[test]
fn directory_usage_page_and_exports_use_live_scan_results() {
    let temp = TempDir::new();
    let root = temp.0.join("目录占用");
    let fixtures = [
        ("根目录文件.txt", 7),
        ("zeta/大文件.bin", 43),
        ("zeta/nested/深层.bin", 12),
        ("alpha/小文件.bin", 23),
    ];
    for (relative, size) in fixtures {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![b'x'; size]).unwrap();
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

    let mut ready = false;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if TcpStream::connect(&address).is_ok() {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "内嵌网页服务未能启动");

    let home = get(&address, "/");
    assert!(home.starts_with("HTTP/1.1 200 OK"), "{home}");
    assert!(
        home.contains("/directory-usage"),
        "首页缺少目录占用入口：{home}"
    );

    let page = get(&address, "/directory-usage?depth=1&sort=size");
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    assert!(page.contains("目录占用层级报告"), "{page}");
    assert!(page.contains("同级目录按大小从大到小排序"), "{page}");
    let usage_tree = page
        .split_once("<div id=\"directory-usage-tree\" class=\"usage-tree\">")
        .unwrap()
        .1
        .split_once("</div></section></main>")
        .unwrap()
        .0;
    assert!(
        !usage_tree.contains("zeta/nested"),
        "深度 1 不应列出深层目录：{page}"
    );
    assert!(
        usage_tree.find("zeta").unwrap() < usage_tree.find("alpha").unwrap(),
        "同级目录应按占用大小排序：{page}"
    );
    assert!(page.contains("2 个文件"), "{page}");
    assert!(page.contains("55 B（55 字节）"), "{page}");

    let rankings = page
        .split_once("<div class=\"usage-rankings\">")
        .unwrap()
        .1
        .split_once("</div><div id=\"directory-usage-tree\"")
        .unwrap()
        .0;
    let (directory_ranking, file_ranking) = rankings
        .split_once("<h2>最大文件排行（前 10）</h2>")
        .unwrap();
    assert!(
        directory_ranking.contains("目录占用排行（前 10）"),
        "{page}"
    );
    assert!(
        directory_ranking.find("/目录占用/zeta</td>").unwrap()
            < directory_ranking.find("/目录占用/alpha</td>").unwrap(),
        "目录排行应依累计占用排序：{page}"
    );
    assert!(
        file_ranking.contains("/large-files.csv")
            && file_ranking.contains("/large-files.md")
            && file_ranking.contains("下载 CSV 清理清单")
            && file_ranking.contains("下载 Markdown 清理清单"),
        "文件排行应提供两种清理清单导出：{page}"
    );
    let ranked_files = [
        root.canonicalize().unwrap().join("zeta/大文件.bin"),
        root.canonicalize().unwrap().join("alpha/小文件.bin"),
        root.canonicalize().unwrap().join("zeta/nested/深层.bin"),
        root.canonicalize().unwrap().join("根目录文件.txt"),
    ];
    for (earlier, later) in ranked_files.iter().zip(&ranked_files[1..]) {
        assert!(
            file_ranking
                .find(&earlier.to_string_lossy().to_string())
                .unwrap()
                < file_ranking
                    .find(&later.to_string_lossy().to_string())
                    .unwrap(),
            "文件排行应按大小从大到小：{page}"
        );
    }
    let export_form = ranked_files
        .iter()
        .map(|path| format!("path={}", encode_query_component(&path.to_string_lossy())))
        .collect::<Vec<_>>()
        .join("&");
    let large_files_csv = post(&address, "/large-files.csv", &export_form);
    assert!(
        large_files_csv.starts_with("HTTP/1.1 200 OK"),
        "{large_files_csv}"
    );
    assert!(
        large_files_csv
            .to_ascii_lowercase()
            .contains("content-disposition: attachment; filename=spacehound-large-files.csv"),
        "{large_files_csv}"
    );
    for (earlier, later) in ranked_files.iter().zip(&ranked_files[1..]) {
        assert!(
            large_files_csv
                .find(&earlier.to_string_lossy().to_string())
                .unwrap()
                < large_files_csv
                    .find(&later.to_string_lossy().to_string())
                    .unwrap(),
            "CSV 清理清单应保留排行顺序：{large_files_csv}"
        );
    }
    let large_files_markdown = post(&address, "/large-files.md", &export_form);
    assert!(
        large_files_markdown.starts_with("HTTP/1.1 200 OK"),
        "{large_files_markdown}"
    );
    assert!(
        large_files_markdown
            .to_ascii_lowercase()
            .contains("content-disposition: attachment; filename=spacehound-large-files.md"),
        "{large_files_markdown}"
    );

    let csv = get(&address, "/directory-usage.csv?depth=1&sort=size");
    assert!(csv.starts_with("HTTP/1.1 200 OK"), "{csv}");
    let csv_headers = csv.split("\r\n\r\n").next().unwrap().to_ascii_lowercase();
    assert!(
        csv_headers
            .contains("content-disposition: attachment; filename=spacehound-directory-usage.csv"),
        "{csv}"
    );
    assert!(csv.contains("路径,层级,文件数,总大小_字节"), "{csv}");
    assert!(csv.contains("zeta"), "{csv}");
    assert!(csv.contains(",2,55\r\n"), "{csv}");

    let markdown = get(&address, "/directory-usage.md?depth=2&sort=path");
    assert!(markdown.starts_with("HTTP/1.1 200 OK"), "{markdown}");
    let markdown_headers = markdown
        .split("\r\n\r\n")
        .next()
        .unwrap()
        .to_ascii_lowercase();
    assert!(
        markdown_headers
            .contains("content-disposition: attachment; filename=spacehound-directory-usage.md"),
        "{markdown}"
    );
    assert!(
        markdown.contains("| 路径 | 层级 | 文件数 | 总大小（字节） |"),
        "{markdown}"
    );
    assert!(markdown.contains("zeta/nested"), "{markdown}");
    assert!(
        markdown.contains("/zeta/nested | 2 | 1 | 12 |"),
        "{markdown}"
    );

    let ranked = get(&address, "/directory-usage?depth=0&sort=path&top=4");
    assert!(ranked.starts_with("HTTP/1.1 200 OK"), "{ranked}");
    assert!(ranked.contains("name=\"limit\""), "{ranked}");
    assert!(ranked.contains("value=\"4\""), "{ranked}");
    assert!(
        ranked.contains("/directory-usage.csv?depth=0&amp;sort=path&amp;limit=4"),
        "{ranked}"
    );
    assert!(
        ranked.contains("/directory-usage.md?depth=0&amp;sort=path&amp;limit=4"),
        "{ranked}"
    );
    assert!(
        ranked.find("/目录占用/alpha").unwrap() < ranked.find("/目录占用/zeta/nested").unwrap(),
        "排行必须按累计占用从大到小：{ranked}"
    );

    let limited_csv = get(&address, "/directory-usage.csv?depth=0&sort=path&n=3");
    assert!(limited_csv.starts_with("HTTP/1.1 200 OK"), "{limited_csv}");
    assert!(limited_csv.contains("/alpha,1,1,23\r\n"), "{limited_csv}");
    assert!(!limited_csv.contains("/zeta/nested"), "{limited_csv}");

    let zero_limit = get(&address, "/directory-usage?limit=0");
    assert!(
        zero_limit.contains("显示上限为 0（limit=0）"),
        "{zero_limit}"
    );
    assert!(
        zero_limit.contains("没有符合条件的目录占用结果"),
        "{zero_limit}"
    );

    let invalid_limit = get(&address, "/directory-usage?limit=-1");
    assert!(
        invalid_limit.starts_with("HTTP/1.1 400 Bad Request"),
        "{invalid_limit}"
    );
}

#[test]
fn directory_usage_empty_scan_has_chinese_feedback() {
    let temp = TempDir::new();
    let root = temp.0.join("空扫描");
    fs::create_dir_all(root.join("空目录")).unwrap();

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

    let mut ready = false;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if TcpStream::connect(&address).is_ok() {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "内嵌网页服务未能启动");

    let page = get(&address, "/directory-usage");
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    assert!(page.contains("扫描目录中没有扫描到文件"), "{page}");
    assert!(page.contains("空目录"), "{page}");
}

#[test]
fn real_web_server_renders_duplicate_paths_and_downloads_csv() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir(&root).unwrap();
    let first = root.join("照片-原件.txt");
    let second = root.join("备份-copy.dat");
    let hard_link = root.join("原件-硬链接.txt");
    let content = b"same complete contents";
    fs::write(&first, content).unwrap();
    fs::write(&second, content).unwrap();
    fs::hard_link(&first, &hard_link).unwrap();
    let another_first = root.join("另一组-原件.txt");
    let another_second = root.join("another-copy.dat");
    let another_content = b"second sample text is longer";
    fs::write(&another_first, another_content).unwrap();
    fs::write(&another_second, another_content).unwrap();
    let same_name_a = root.join("左侧").join("同名.txt");
    let same_name_b = root.join("右侧").join("同名.txt");
    fs::create_dir_all(same_name_a.parent().unwrap()).unwrap();
    fs::create_dir_all(same_name_b.parent().unwrap()).unwrap();
    fs::write(&same_name_a, b"different contents A").unwrap();
    fs::write(&same_name_b, b"different contents B").unwrap();
    let ordinary = root.join("普通单例.txt");
    fs::write(&ordinary, b"ordinary file").unwrap();

    let snapshot_path = temp.0.join("before.snapshot");
    let snapshot = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "snapshot",
            root.to_str().unwrap(),
            "--output",
            snapshot_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );
    let new_file = root.join("新文件.txt");
    fs::write(&new_file, b"added after the baseline").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_spacehound"))
            .args([
                "web",
                root.to_str().unwrap(),
                "--compare",
                snapshot_path.to_str().unwrap(),
                "--bind",
                &address,
            ])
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
    assert!(page.contains(hard_link.to_str().unwrap()), "{page}");
    assert!(
        page.contains(&format!(
            "扫描范围：<span class=\"file\">{}</span>",
            root.display()
        )),
        "{page}"
    );
    assert!(
        page.contains("硬链接：本组内 2 个路径指向同一文件"),
        "{page}"
    );
    assert!(
        page.contains("独立文件（本组内未发现其他硬链接路径）"),
        "{page}"
    );
    assert!(page.contains("不等同实际物理磁盘块回收量"), "{page}");
    assert!(
        page.contains(&format!(
            "href=\"/hardlinks?path={}\">查看硬链接</a>",
            encode_query_component(&first.to_string_lossy())
        )),
        "扫描文件结果应提供硬链接检查入口：{page}"
    );
    assert!(page.contains(another_first.to_str().unwrap()), "{page}");
    assert!(page.contains(another_second.to_str().unwrap()), "{page}");
    assert!(page.contains("value=\"reclaimable\">可释放空间"), "{page}");
    assert!(page.contains("value=\"occupied\">重复文件占用"), "{page}");
    assert!(
        page.contains("id=\"duplicate-export\" class=\"button\" href=\"/duplicates.csv\""),
        "{page}"
    );
    assert!(
        page.contains("id=\"duplicate-markdown-export\" class=\"button\" href=\"/duplicates.md\""),
        "{page}"
    );
    assert!(
        page.contains(
            "duplicateMarkdownExport.href=query?`/duplicates.md?${query}`:'/duplicates.md';"
        ),
        "{page}"
    );
    assert!(page.contains("复制路径"), "{page}");
    assert!(page.contains("<h2>增长与缩减</h2>"), "{page}");
    assert!(page.contains("新增大文件"), "{page}");
    assert!(page.contains("消失文件（相对基线当前未发现）"), "{page}");
    assert!(page.contains("不代表物理空间已释放"), "{page}");
    assert!(page.contains(new_file.to_str().unwrap()), "{page}");
    let duplicate_bytes = content.len() as u64 * 3 + another_content.len() as u64 * 2;
    let reclaimable_bytes = content.len() as u64 + another_content.len() as u64;
    assert!(
        page.contains(&format!(
            "<strong>{duplicate_bytes} B</strong><span>重复文件占用</span>"
        )),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<strong>{reclaimable_bytes} B</strong><span>可释放空间</span>"
        )),
        "{page}"
    );
    assert_eq!(page.matches("function bindFilter(").count(), 1, "{page}");
    assert!(page.contains("bindFilter('large-filter','large-min-size','.large-row')"));
    assert!(page.contains("bindFilter('dupe-filter','min-size','.group')"));
    assert!(page.contains(
        "const directoryMatches=!directoryTerm||item.dataset.directory.includes(directoryTerm);"
    ));
    assert!(
        page.contains("left.dataset[key]"),
        "网页应支持按所选指标切换排序"
    );
    let duplicate_view = page
        .split_once("<section id=\"duplicate-groups\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(
        !duplicate_view.contains(same_name_a.to_str().unwrap()),
        "{duplicate_view}"
    );
    assert!(
        !duplicate_view.contains(same_name_b.to_str().unwrap()),
        "{duplicate_view}"
    );
    assert!(
        !duplicate_view.contains(ordinary.to_str().unwrap()),
        "{duplicate_view}"
    );
    assert!(
        duplicate_view
            .find(another_first.to_str().unwrap())
            .unwrap()
            < duplicate_view.find(first.to_str().unwrap()).unwrap(),
        "网页默认应按可释放空间排序：{duplicate_view}"
    );
    assert!(
        duplicate_view.contains("data-reclaimable=\"28\""),
        "{duplicate_view}"
    );
    assert!(
        duplicate_view.contains("data-occupied=\"66\""),
        "{duplicate_view}"
    );

    let hardlink_detail = get(
        &address,
        &format!(
            "/hardlinks?path={}",
            encode_query_component(&first.to_string_lossy())
        ),
    );
    assert!(
        hardlink_detail.starts_with("HTTP/1.1 200 OK"),
        "{hardlink_detail}"
    );
    assert!(
        hardlink_detail.contains("<h1>硬链接路径与共享占用</h1>"),
        "{hardlink_detail}"
    );
    assert!(
        hardlink_detail.contains(first.to_str().unwrap()),
        "{hardlink_detail}"
    );
    assert!(
        hardlink_detail.contains(hard_link.to_str().unwrap()),
        "{hardlink_detail}"
    );
    assert!(hardlink_detail.contains("系统链接数（可能包含扫描目录外的路径）：2"));
    assert!(
        hardlink_detail.contains("扫描不会跟随符号链接")
            && hardlink_detail.contains("内容相同但属于独立文件的副本不属于硬链接"),
        "{hardlink_detail}"
    );
    assert!(hardlink_detail.contains("删除所选路径只会删除这个路径名"));
    assert!(hardlink_detail.contains("其他硬链接仍可访问同一文件数据"));

    let outside_file = temp.0.join("outside-scan.txt");
    fs::write(&outside_file, b"outside the scan root").unwrap();
    let outside_response = get(
        &address,
        &format!(
            "/hardlinks?path={}",
            encode_query_component(&outside_file.to_string_lossy())
        ),
    );
    assert!(
        outside_response.starts_with("HTTP/1.1 404 Not Found"),
        "{outside_response}"
    );

    let csv = get(&address, "/duplicates.csv");
    assert!(csv.starts_with("HTTP/1.1 200 OK"), "{csv}");
    assert!(
        csv.to_ascii_lowercase()
            .contains("content-disposition: attachment; filename=spacehound-duplicates.csv"),
        "{csv}"
    );
    assert!(csv.contains("文件路径"), "{csv}");
    assert!(csv.contains("硬链接关系"), "{csv}");
    assert!(csv.contains(first.to_str().unwrap()), "{csv}");
    assert!(csv.contains(second.to_str().unwrap()), "{csv}");
    assert!(csv.contains(hard_link.to_str().unwrap()), "{csv}");
    assert!(csv.contains(another_first.to_str().unwrap()), "{csv}");
    assert!(csv.contains(another_second.to_str().unwrap()), "{csv}");
    assert!(!csv.contains(same_name_a.to_str().unwrap()), "{csv}");
    assert!(!csv.contains(same_name_b.to_str().unwrap()), "{csv}");
    assert!(!csv.contains(ordinary.to_str().unwrap()), "{csv}");
    let first_group_row = csv
        .find(&format!("\"{}\"", another_first.display()))
        .unwrap();
    let second_group_row = csv.find(&format!("\"{}\"", first.display())).unwrap();
    assert!(
        first_group_row < second_group_row,
        "CSV 应遵循默认可释放空间顺序：{csv}"
    );

    let filtered_csv = get(
        &address,
        &format!(
            "/duplicates.csv?path={}&min_size=24&sort=occupied&order=asc",
            encode_query_component("another-copy")
        ),
    );
    assert!(
        filtered_csv.starts_with("HTTP/1.1 200 OK"),
        "{filtered_csv}"
    );
    assert!(
        filtered_csv.contains(another_first.to_str().unwrap()),
        "{filtered_csv}"
    );
    assert!(
        filtered_csv.contains(another_second.to_str().unwrap()),
        "{filtered_csv}"
    );
    assert!(
        !filtered_csv.contains(first.to_str().unwrap()),
        "{filtered_csv}"
    );
    assert!(
        !filtered_csv.contains(second.to_str().unwrap()),
        "{filtered_csv}"
    );

    let invalid_sort = get(&address, "/duplicates.csv?sort=unknown");
    assert!(
        invalid_sort.starts_with("HTTP/1.1 400 Bad Request"),
        "{invalid_sort}"
    );

    for row in [
        format!(
            "1,{},2,56,28,\"独立文件（本组内未发现其他硬链接路径）\",\"{}\"",
            another_content.len(),
            another_first.display()
        ),
        format!(
            "1,{},2,56,28,\"独立文件（本组内未发现其他硬链接路径）\",\"{}\"",
            another_content.len(),
            another_second.display()
        ),
        format!(
            "2,{},3,66,22,\"硬链接：本组内 2 个路径指向同一文件；系统链接数 2\",\"{}\"",
            content.len(),
            first.display()
        ),
        format!(
            "2,{},3,66,22,\"独立文件（本组内未发现其他硬链接路径）\",\"{}\"",
            content.len(),
            second.display()
        ),
        format!(
            "2,{},3,66,22,\"硬链接：本组内 2 个路径指向同一文件；系统链接数 2\",\"{}\"",
            content.len(),
            hard_link.display()
        ),
    ] {
        assert!(csv.contains(&row), "CSV 缺少完整组字段 {row:?}：{csv}");
    }

    let markdown = get(&address, "/duplicates.md");
    assert!(markdown.starts_with("HTTP/1.1 200 OK"), "{markdown}");
    let markdown_headers = markdown
        .split("\r\n\r\n")
        .next()
        .unwrap()
        .to_ascii_lowercase();
    assert!(
        markdown_headers.contains("content-type: text/markdown; charset=utf-8"),
        "{markdown}"
    );
    assert!(
        markdown_headers
            .contains("content-disposition: attachment; filename=spacehound-duplicates.md"),
        "{markdown}"
    );
    assert!(markdown.contains("# Spacehound 重复文件清单"), "{markdown}");
    assert!(
        markdown.contains("| 重复组 | 单个文件大小（字节） | 文件数 | 文件占用合计（字节） | 可释放空间（字节） | 硬链接关系 | 文件路径 |"),
        "{markdown}"
    );
    assert!(markdown.contains(first.to_str().unwrap()), "{markdown}");
    assert!(markdown.contains(second.to_str().unwrap()), "{markdown}");
    assert!(markdown.contains(hard_link.to_str().unwrap()), "{markdown}");
    assert!(
        markdown.contains(another_first.to_str().unwrap()),
        "{markdown}"
    );
    assert!(
        markdown.contains(another_second.to_str().unwrap()),
        "{markdown}"
    );
    let markdown_first_group = markdown
        .find(&format!("| 1 | {} | 2 | 56 | 28 |", another_content.len()))
        .unwrap();
    let markdown_second_group = markdown
        .find(&format!("| 2 | {} | 3 | 66 | 22 |", content.len()))
        .unwrap();
    assert!(
        markdown_first_group < markdown_second_group,
        "Markdown 应遵循默认可释放空间顺序：{markdown}"
    );

    let filtered_markdown = get(
        &address,
        &format!(
            "/duplicates.md?path={}&min_size=24&sort=occupied&order=asc",
            encode_query_component("another-copy")
        ),
    );
    assert!(
        filtered_markdown.starts_with("HTTP/1.1 200 OK"),
        "{filtered_markdown}"
    );
    assert!(
        filtered_markdown.contains(another_first.to_str().unwrap()),
        "{filtered_markdown}"
    );
    assert!(
        filtered_markdown.contains(another_second.to_str().unwrap()),
        "{filtered_markdown}"
    );
    assert!(
        !filtered_markdown.contains(first.to_str().unwrap()),
        "{filtered_markdown}"
    );
    assert!(
        !filtered_markdown.contains(second.to_str().unwrap()),
        "{filtered_markdown}"
    );

    assert_eq!(fs::read(&first).unwrap(), content);
    assert_eq!(fs::read(&second).unwrap(), content);
    assert_eq!(fs::read(&hard_link).unwrap(), content);
    assert_eq!(fs::read(&another_first).unwrap(), another_content);
    assert_eq!(fs::read(&another_second).unwrap(), another_content);
    assert_eq!(fs::read(&same_name_a).unwrap(), b"different contents A");
    assert_eq!(fs::read(&same_name_b).unwrap(), b"different contents B");
    assert_eq!(fs::read(&ordinary).unwrap(), b"ordinary file");

    fs::remove_file(&first).unwrap();
    assert_eq!(fs::read(&hard_link).unwrap(), content);
    let remaining_link_detail = get(
        &address,
        &format!(
            "/hardlinks?path={}",
            encode_query_component(&hard_link.to_string_lossy())
        ),
    );
    assert!(remaining_link_detail.starts_with("HTTP/1.1 200 OK"));
    assert!(remaining_link_detail.contains(hard_link.to_str().unwrap()));
    assert!(!remaining_link_detail.contains(first.to_str().unwrap()));
    assert!(remaining_link_detail.contains("系统链接数（可能包含扫描目录外的路径）：1"));
}

#[test]
fn file_type_page_and_csv_exports_share_filters_and_full_file_details() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    let video_dir = root.join("nested").join("video");
    fs::create_dir_all(&video_dir).unwrap();
    fs::create_dir_all(root.join("nested")).unwrap();

    let large_video = video_dir.join("clip.MP4");
    let small_video = video_dir.join("clip-two.mp4");
    let extensionless = video_dir.join("no-extension");
    let image = root.join("nested").join("image.png");
    let archive = root.join("nested").join("archive.bin");
    let text = root.join("notes.txt");
    fs::write(&large_video, vec![b'a'; 30]).unwrap();
    fs::write(&small_video, vec![b'b'; 20]).unwrap();
    fs::write(&extensionless, vec![b'c'; 5]).unwrap();
    fs::write(&image, vec![b'd'; 15]).unwrap();
    fs::write(&archive, vec![b'e'; 26]).unwrap();
    fs::write(&text, vec![b'f'; 10]).unwrap();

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

    let mut ready = false;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if TcpStream::connect(&address).is_ok() {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "内嵌网页服务未能启动");

    let page = get(&address, "/");
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    assert!(
        page.contains("硬链接的多个路径按路径分别计入"),
        "文件类型占用未说明硬链接路径计数口径：{page}"
    );
    let type_usage = page
        .split_once("<section id=\"file-type-usage\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(type_usage.contains("data-type-filtered-files=\"6\">6 个文件"));
    assert!(type_usage.contains("data-type-filtered-bytes=\"106\">"));
    assert!(type_usage.contains("data-type-extension=\".mp4\" data-files=\"2\" data-bytes=\"50\""));
    assert!(
        type_usage.contains("data-type-extension=\"[无扩展名]\" data-files=\"1\" data-bytes=\"5\"")
    );
    assert!(type_usage.contains("name=\"file_type\""));
    assert!(type_usage.contains("name=\"extension\""));
    assert!(type_usage.contains("name=\"directory\""));
    assert!(type_usage.contains("name=\"min_size\""));
    assert!(!type_usage.contains(large_video.to_str().unwrap()));
    assert!(page.contains(large_video.to_str().unwrap()));
    assert!(page.contains(small_video.to_str().unwrap()));
    assert!(page.contains(extensionless.to_str().unwrap()));

    let summary_csv = get(&address, "/types.csv");
    assert!(summary_csv.starts_with("HTTP/1.1 200 OK"), "{summary_csv}");
    assert!(
        summary_csv.contains("filename=spacehound-types.csv"),
        "{summary_csv}"
    );
    assert!(
        summary_csv.contains(&format!("{},.mp4,2,50,", root.display())),
        "{summary_csv}"
    );

    let files_csv = get(&address, "/type-files.csv");
    assert!(files_csv.starts_with("HTTP/1.1 200 OK"), "{files_csv}");
    assert!(
        files_csv.contains("filename=spacehound-filtered-files.csv"),
        "{files_csv}"
    );
    let files_csv_body = response_body(&files_csv);
    assert!(
        files_csv_body.starts_with("\u{feff}路径,大小_字节,最后修改时间,文件类型\r\n"),
        "{files_csv}"
    );
    assert!(
        files_csv_body.contains(&format!(
            "\"{}\",\"30\",",
            fs::canonicalize(&large_video).unwrap().display()
        )),
        "{files_csv}"
    );
    assert!(
        files_csv_body.contains(&format!(
            "\"{}\",\"5\",",
            fs::canonicalize(&extensionless).unwrap().display()
        )),
        "{files_csv}"
    );
    assert!(
        !files_csv_body.contains("统计行,扫描范围,扩展名"),
        "{files_csv}"
    );

    let extension_files_csv = get(&address, "/types-files.csv");
    assert!(
        extension_files_csv.starts_with("HTTP/1.1 200 OK"),
        "{extension_files_csv}"
    );
    assert!(
        extension_files_csv.contains("filename=spacehound-type-files.csv"),
        "{extension_files_csv}"
    );
    let extension_files_body = response_body(&extension_files_csv);
    assert!(
        extension_files_body
            .starts_with("\u{feff}统计行,扫描范围,扩展名,文件数,占用字节,占比,文件路径\r\n"),
        "{extension_files_csv}"
    );
    assert!(
        extension_files_body.contains(&format!("文件,{},.mp4,1,30,", root.display())),
        "{extension_files_csv}"
    );

    let filtered_query = format!(
        "directory={}&min_size=25",
        encode_query_component("nested/video")
    );
    let filtered_page = get(&address, &format!("/?{filtered_query}"));
    assert!(
        filtered_page.starts_with("HTTP/1.1 200 OK"),
        "{filtered_page}"
    );
    let filtered_usage = filtered_page
        .split_once("<section id=\"file-type-usage\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(filtered_usage.contains("data-type-filtered-files=\"1\">1 个文件"));
    assert!(filtered_usage.contains("data-type-filtered-bytes=\"30\">"));
    assert!(filtered_usage.contains("占全部扫描空间 28.30%"));
    assert!(filtered_page.contains("占筛选结果空间 100.0%"));
    assert!(filtered_usage.contains("placeholder=\"例如 .mp4 或 [无扩展名]\""));
    assert!(!filtered_usage.contains(large_video.to_str().unwrap()));
    assert!(filtered_page.contains(large_video.to_str().unwrap()));
    assert!(!filtered_usage.contains(small_video.to_str().unwrap()));
    let filtered_summary = get(&address, &format!("/types.csv?{filtered_query}"));
    assert!(
        filtered_summary.starts_with("HTTP/1.1 200 OK"),
        "{filtered_summary}"
    );
    assert!(
        filtered_summary.contains(&format!("{},.mp4,1,30,", root.display())),
        "{filtered_summary}"
    );
    assert!(
        !filtered_summary.contains("clip-two.mp4"),
        "{filtered_summary}"
    );
    let filtered_files = get(&address, &format!("/type-files.csv?{filtered_query}"));
    assert!(
        filtered_files.starts_with("HTTP/1.1 200 OK"),
        "{filtered_files}"
    );
    assert!(
        response_body(&filtered_files).contains(&format!(
            "\"{}\",\"30\",",
            fs::canonicalize(&large_video).unwrap().display()
        )),
        "{filtered_files}"
    );
    let filtered_files_body = response_body(&filtered_files);
    assert!(filtered_files_body.contains(large_video.to_str().unwrap()));
    assert!(
        !filtered_files_body.contains("clip-two.mp4"),
        "{filtered_files}"
    );

    let extension_query = "extension=.MP4";
    let extension_page = get(&address, &format!("/?{extension_query}"));
    assert!(
        extension_page.starts_with("HTTP/1.1 200 OK"),
        "{extension_page}"
    );
    let extension_usage = extension_page
        .split_once("<section id=\"file-type-usage\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(extension_usage.contains("data-type-filtered-files=\"2\">2 个文件"));
    assert!(extension_usage.contains("data-type-filtered-bytes=\"50\">"));
    assert!(extension_usage.contains(
        "data-type-extension=\".mp4\" data-files=\"2\" data-bytes=\"50\" data-percent=\"100.00\""
    ));
    assert!(extension_usage.contains("value=\".mp4\""));
    assert!(extension_usage
        .contains("/types.csv?file_type=&amp;extension=.mp4&amp;directory=&amp;min_size=0"));
    assert!(extension_usage
        .contains("/types-files.csv?file_type=&amp;extension=.mp4&amp;directory=&amp;min_size=0"));

    let extension_summary = get(&address, &format!("/types.csv?{extension_query}"));
    assert!(
        extension_summary.starts_with("HTTP/1.1 200 OK"),
        "{extension_summary}"
    );
    assert!(
        extension_summary.contains(&format!("{},.mp4,2,50,100.00%", root.display())),
        "{extension_summary}"
    );
    assert!(!extension_summary.contains(".png"), "{extension_summary}");
    let extension_manifest = get(&address, &format!("/types-files.csv?{extension_query}"));
    assert!(
        extension_manifest.starts_with("HTTP/1.1 200 OK"),
        "{extension_manifest}"
    );
    let extension_manifest_body = response_body(&extension_manifest);
    assert!(extension_manifest_body.contains("汇总,"));
    assert!(extension_manifest_body.contains(large_video.to_str().unwrap()));
    assert!(extension_manifest_body.contains(small_video.to_str().unwrap()));
    assert!(!extension_manifest_body.contains("image.png"));
    let extension_files = get(&address, &format!("/type-files.csv?{extension_query}"));
    assert!(
        extension_files.starts_with("HTTP/1.1 200 OK"),
        "{extension_files}"
    );
    assert!(
        extension_files.contains(large_video.to_str().unwrap()),
        "{extension_files}"
    );
    assert!(
        extension_files.contains(small_video.to_str().unwrap()),
        "{extension_files}"
    );
    assert!(!extension_files.contains("image.png"), "{extension_files}");

    let no_match_page = get(&address, "/?extension=.missing");
    let no_match_usage = no_match_page
        .split_once("<section id=\"file-type-usage\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(no_match_usage.contains("data-type-filtered-files=\"0\">0 个文件"));
    assert!(no_match_usage.contains("没有符合筛选条件的文件。"));
    let no_match_files = get(&address, "/type-files.csv?extension=.missing");
    assert!(
        no_match_files.starts_with("HTTP/1.1 200 OK"),
        "{no_match_files}"
    );
    assert!(response_body(&no_match_files)
        .starts_with("\u{feff}路径,大小_字节,最后修改时间,文件类型\r\n"));
    assert_eq!(response_body(&no_match_files).lines().count(), 1);

    for route in [
        "/?min_size=invalid",
        "/types.csv?min_size=invalid",
        "/type-files.csv?min_size=invalid",
    ] {
        let response = get(&address, route);
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request"),
            "{response}"
        );
    }
}

#[test]
fn combined_file_filters_match_page_and_csv_without_mutating_files() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    let media_dir = root.join("media").join("video");
    fs::create_dir_all(&media_dir).unwrap();

    let matching = media_dir.join("match.MP4");
    let wrong_extension = media_dir.join("other.mkv");
    let wrong_category = media_dir.join("picture.png");
    let too_small = media_dir.join("small.mp4");
    let wrong_directory = root.join("elsewhere").join("clip.mp4");
    let fixtures = [
        (&matching, b"matching file".as_slice()),
        (&wrong_extension, b"wrong extension".as_slice()),
        (&wrong_category, b"wrong category".as_slice()),
        (&too_small, b"tiny".as_slice()),
        (&wrong_directory, b"wrong directory".as_slice()),
    ];
    let mut originals = Vec::new();
    for (path, contents) in fixtures {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
        originals.push((
            path.to_path_buf(),
            contents.to_vec(),
            fs::metadata(path).unwrap().modified().unwrap(),
        ));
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

    let mut ready = false;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if TcpStream::connect(&address).is_ok() {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "内嵌网页服务未能启动");

    let query = format!(
        "file_type=video&extension=.MP4&directory={}&min_size=12",
        encode_query_component("media/video")
    );
    let page = get(&address, &format!("/?{query}"));
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    let type_usage = page
        .split_once("<section id=\"file-type-usage\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(type_usage.contains("data-type-filtered-files=\"1\">1 个文件"));
    assert!(type_usage.contains("data-type-filtered-bytes=\"13\">"));
    assert!(type_usage.contains("option value=\"video\" selected"));
    assert!(type_usage.contains("value=\".mp4\""));
    assert!(type_usage.contains("value=\"media/video\""));
    assert!(
        type_usage.contains("name=\"min_size\" type=\"number\" min=\"0\" step=\"1\" value=\"12\"")
    );
    assert!(type_usage.contains(
        "/types-files.csv?file_type=video&amp;extension=.mp4&amp;directory=media%2Fvideo&amp;min_size=12"
    ));

    let category_details = page
        .split_once("data-category=\"视频\"")
        .unwrap()
        .1
        .split_once("</details>")
        .unwrap()
        .0;
    assert!(category_details.contains(matching.file_name().unwrap().to_str().unwrap()));
    assert!(!category_details.contains("other.mkv"));
    assert!(!category_details.contains("picture.png"));
    assert!(!category_details.contains("small.mp4"));

    let files_csv = get(&address, &format!("/type-files.csv?{query}"));
    assert!(files_csv.starts_with("HTTP/1.1 200 OK"), "{files_csv}");
    let files_csv_body = response_body(&files_csv);
    let csv_rows = files_csv_body.split_terminator("\r\n").collect::<Vec<_>>();
    assert_eq!(csv_rows.len(), 2, "{files_csv}");
    assert!(csv_rows[0].starts_with("\u{feff}路径,大小_字节,最后修改时间,文件类型"));
    assert!(csv_rows[1].contains(&format!(
        "\"{}\",\"13\",",
        fs::canonicalize(&matching).unwrap().display()
    )));
    assert!(csv_rows[1].ends_with(",\"视频\""));
    for excluded in [
        &wrong_extension,
        &wrong_category,
        &too_small,
        &wrong_directory,
    ] {
        assert!(!csv_rows[1].contains(excluded.file_name().unwrap().to_str().unwrap()));
    }

    let no_match_query = query.replace("min_size=12", "min_size=14");
    let no_match_page = get(&address, &format!("/?{no_match_query}"));
    assert!(
        no_match_page.starts_with("HTTP/1.1 200 OK"),
        "{no_match_page}"
    );
    let no_match_usage = no_match_page
        .split_once("<section id=\"file-type-usage\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(no_match_usage.contains("data-type-filtered-files=\"0\">0 个文件"));
    assert!(no_match_usage.contains("没有符合筛选条件的文件。"));
    let no_match_csv = get(&address, &format!("/type-files.csv?{no_match_query}"));
    assert!(
        no_match_csv.starts_with("HTTP/1.1 200 OK"),
        "{no_match_csv}"
    );
    let no_match_csv_body = response_body(&no_match_csv);
    assert!(no_match_csv_body.starts_with("\u{feff}路径,大小_字节,最后修改时间,文件类型\r\n"));
    assert_eq!(no_match_csv_body.split_terminator("\r\n").count(), 1);

    for (path, contents, modified) in originals {
        assert_eq!(fs::read(&path).unwrap(), contents);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    }
}

#[cfg(unix)]
#[test]
fn hardlink_detail_warns_when_a_root_subdirectory_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;

    let temp = TempDir::new_in("/tmp");
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o755)).unwrap();
    let root = temp.0.join("scan");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    let target = root.join("visible.txt");
    fs::write(&target, b"visible target").unwrap();
    let restricted = root.join("restricted");
    fs::create_dir(&restricted).unwrap();
    fs::hard_link(&target, restricted.join("hidden-hard-link.txt")).unwrap();
    fs::set_permissions(&restricted, fs::Permissions::from_mode(0o000)).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let current_uid = Command::new("id").arg("-u").output().unwrap();
    let current_uid = String::from_utf8(current_uid.stdout).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_spacehound"));
    command
        .args(["web", root.to_str().unwrap(), "--bind", &address])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if current_uid.trim() == "0" {
        command.uid(65534);
    }
    let mut server = Server(command.spawn().unwrap());

    let mut detail = None;
    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("权限受限的网页服务意外退出");
        }
        match TcpStream::connect(&address) {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                write!(
                    stream,
                    "GET /hardlinks?path={} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n",
                    encode_query_component(&target.to_string_lossy())
                )
                .unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).unwrap();
                detail = Some(response);
                break;
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
    let detail = detail.expect("权限受限的网页服务未能启动");
    assert!(detail.starts_with("HTTP/1.1 200 OK"), "{detail}");
    assert!(detail.contains("搜索结果可能不完整"), "{detail}");
    assert!(detail.contains("系统链接数（可能包含扫描目录外的路径）：2"));
    assert!(detail.contains("尚未定位的系统链接数：1"), "{detail}");
    assert!(
        detail.contains("也可能是扫描目录内未能找到的路径"),
        "{detail}"
    );
    assert!(
        detail.contains("无法完整读取的目录或目录项：1 处"),
        "{detail}"
    );
}

#[test]
fn named_snapshot_added_file_in_removed_directory_has_no_treemap_link() {
    let temp = TempDir::new();
    let root = temp.0.join("scan");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("baseline.txt"), b"baseline").unwrap();

    let snapshot = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["snapshot", root.to_str().unwrap(), "--name", "old"])
        .output()
        .unwrap();
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );

    let removed_directory = root.join("removed");
    fs::create_dir(&removed_directory).unwrap();
    let added_file = removed_directory.join("added.txt");
    fs::write(&added_file, b"historically added").unwrap();
    let snapshot = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(["snapshot", root.to_str().unwrap(), "--name", "new"])
        .output()
        .unwrap();
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );
    fs::remove_dir_all(&removed_directory).unwrap();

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
                    .write_all(b"GET /?old=old&new=new HTTP/1.1\r\nConnection: close\r\n\r\n")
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
    let missing_directory_message = "<span class=\"muted\">（当前目录已不存在，无法展开）</span>";
    assert!(page.contains(added_file.to_str().unwrap()), "{page}");
    assert!(page.contains(missing_directory_message), "{page}");
    assert!(
        !page.contains(&format!(
            "<td class=\"path\">{}</td><td><a class=\"location-link\"",
            added_file.display()
        )),
        "removed directory should not link to the treemap root: {page}"
    );
}
