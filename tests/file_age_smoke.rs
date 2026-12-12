use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("file-age-smoke-{}-{id}", std::process::id()));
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

struct Fixture {
    root: PathBuf,
    recent_large: PathBuf,
    recent_small: PathBuf,
    archive_recent: PathBuf,
    archive_old: PathBuf,
    ancient: PathBuf,
    archive_recent_time: String,
    archive_old_time: String,
}

impl Fixture {
    fn new(temp: &TempDir) -> Self {
        let root = temp.0.join("scan");
        let recent_dir = root.join("Recent");
        let archive_dir = root.join("Archive");
        let elsewhere_dir = root.join("Elsewhere");
        fs::create_dir_all(&recent_dir).unwrap();
        fs::create_dir_all(&archive_dir).unwrap();
        fs::create_dir_all(&elsewhere_dir).unwrap();

        let recent_large = recent_dir.join("large.bin");
        let recent_small = recent_dir.join("small.bin");
        let archive_recent = archive_dir.join("recent.dat");
        let archive_old = archive_dir.join("older.dat");
        let ancient = elsewhere_dir.join("ancient.dat");

        fs::write(&recent_large, vec![b'l'; 121]).unwrap();
        fs::write(&recent_small, vec![b's'; 7]).unwrap();
        fs::write(&archive_recent, vec![b'm'; 30]).unwrap();
        fs::write(&archive_old, vec![b'o'; 90]).unwrap();
        fs::write(&ancient, vec![b'a'; 80]).unwrap();

        let _recent_large_time = set_age_days(&recent_large, 10);
        let _recent_small_time = set_age_days(&recent_small, 8);
        let archive_recent_time = set_age_days(&archive_recent, 75);
        let archive_old_time = set_age_days(&archive_old, 250);
        let _ancient_time = set_age_days(&ancient, 500);

        Self {
            root,
            recent_large,
            recent_small,
            archive_recent,
            archive_old,
            ancient,
            archive_recent_time,
            archive_old_time,
        }
    }

    fn after_date(&self) -> String {
        date_days_ago(300)
    }

    fn before_date(&self) -> String {
        date_days_ago(50)
    }
}

fn date_days_ago(days: u64) -> String {
    let output = Command::new("date")
        .args(["-u", "-d", &format!("{days} days ago"), "+%F"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "date failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn set_age_days(path: &std::path::Path, days: u64) -> String {
    let output = Command::new("date")
        .args([
            "-u",
            "-d",
            &format!("{days} days ago"),
            "+%Y-%m-%dT%H:%M:%SZ",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "date failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let timestamp = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    let touched = Command::new("touch")
        .args(["-d", &timestamp])
        .arg(path)
        .status()
        .unwrap();
    assert!(touched.success(), "touch failed for {}", path.display());
    timestamp
}

fn file_age_args(fixture: &Fixture, sort: &str) -> Vec<String> {
    vec![
        "file-age".to_owned(),
        fixture.root.to_str().unwrap().to_owned(),
        "--min-size".to_owned(),
        "25".to_owned(),
        "--directory".to_owned(),
        "Archive".to_owned(),
        "--modified-after".to_owned(),
        fixture.after_date(),
        "--modified-before".to_owned(),
        fixture.before_date(),
        "--sort".to_owned(),
        sort.to_owned(),
    ]
}

fn cli(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args(args)
        .output()
        .unwrap()
}

fn age_group_line(label: &str, files: u64, bytes: u64) -> String {
    format!("{label:<16} {files:>10} {:>14}", format!("{bytes} B"))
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

fn start_web(root: &std::path::Path) -> (Server, String) {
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

    for _ in 0..60 {
        if server.0.try_wait().unwrap().is_some() {
            panic!("内嵌网页服务意外退出");
        }
        if TcpStream::connect(&address).is_ok() {
            return (server, address);
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("内嵌网页服务未能启动");
}

#[test]
fn cli_reports_all_age_buckets_filters_sorts_and_exports_csv() {
    let temp = TempDir::new();
    let fixture = Fixture::new(&temp);
    let all = cli(&[
        "file-age".to_owned(),
        fixture.root.to_str().unwrap().to_owned(),
    ]);
    assert!(
        all.status.success(),
        "{}",
        String::from_utf8_lossy(&all.stderr)
    );
    let all_output = String::from_utf8(all.stdout).unwrap();
    for expected in [
        age_group_line("一个月内", 2, 128),
        age_group_line("1 至 6 个月", 1, 30),
        age_group_line("6 至 12 个月", 1, 90),
        age_group_line("一年以上", 1, 80),
    ] {
        assert!(
            all_output.lines().any(|line| line == expected),
            "{all_output}"
        );
    }

    let csv_path = temp.0.join("file-age.csv");
    let mut size_args = file_age_args(&fixture, "size");
    size_args.extend(["--output".to_owned(), csv_path.to_str().unwrap().to_owned()]);

    let by_size = cli(&size_args);
    assert!(
        by_size.status.success(),
        "{}",
        String::from_utf8_lossy(&by_size.stderr)
    );
    let output = String::from_utf8(by_size.stdout).unwrap();
    for expected in [
        age_group_line("一个月内", 0, 0),
        age_group_line("1 至 6 个月", 1, 30),
        age_group_line("6 至 12 个月", 1, 90),
        age_group_line("一年以上", 0, 0),
    ] {
        assert!(output.lines().any(|line| line == expected), "{output}");
    }
    assert!(
        output.contains("筛选后的文件清单：2 个（按大小从大到小排序）"),
        "{output}"
    );
    assert!(
        output.find(fixture.archive_old.to_str().unwrap()).unwrap()
            < output
                .find(fixture.archive_recent.to_str().unwrap())
                .unwrap(),
        "按大小排序结果不正确：{output}"
    );

    let csv = fs::read_to_string(&csv_path).unwrap();
    assert!(
        csv.starts_with("\u{feff}路径,大小_字节,最后修改时间\r\n"),
        "{csv:?}"
    );
    assert!(
        csv.contains(&format!(
            "{},90,{}\r\n",
            fixture.archive_old.display(),
            fixture.archive_old_time
        )),
        "{csv:?}"
    );
    assert!(
        csv.contains(&format!(
            "{},30,{}\r\n",
            fixture.archive_recent.display(),
            fixture.archive_recent_time
        )),
        "{csv:?}"
    );
    assert!(
        csv.find(fixture.archive_old.to_str().unwrap()).unwrap()
            < csv.find(fixture.archive_recent.to_str().unwrap()).unwrap(),
        "CSV 应按文件大小排序：{csv:?}"
    );

    let by_modified = cli(&file_age_args(&fixture, "modified"));
    assert!(
        by_modified.status.success(),
        "{}",
        String::from_utf8_lossy(&by_modified.stderr)
    );
    let output = String::from_utf8(by_modified.stdout).unwrap();
    assert!(
        output.contains("筛选后的文件清单：2 个（按修改时间从新到旧排序）"),
        "{output}"
    );
    assert!(
        output
            .find(fixture.archive_recent.to_str().unwrap())
            .unwrap()
            < output.find(fixture.archive_old.to_str().unwrap()).unwrap(),
        "按修改时间排序结果不正确：{output}"
    );
    assert!(!output.contains(fixture.recent_large.to_str().unwrap()));
    assert!(!output.contains(fixture.recent_small.to_str().unwrap()));
    assert!(!output.contains(fixture.ancient.to_str().unwrap()));
}

#[test]
fn web_file_age_filters_groups_and_csv_share_the_same_result() {
    let temp = TempDir::new();
    let fixture = Fixture::new(&temp);
    let (_server, address) = start_web(&fixture.root);
    let query = format!(
        "age_min_size=25&age_directory=Archive&age_after={}&age_before={}&age_sort=size",
        fixture.after_date(),
        fixture.before_date()
    );

    let home = get(&address, &format!("/?{query}"));
    assert!(home.starts_with("HTTP/1.1 200 OK"), "{home}");
    let section = home
        .split_once("<section id=\"file-age\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(
        section.contains("1 至 6 个月</td><td>1</td><td>30 B（30 字节）"),
        "{section}"
    );
    assert!(
        section.contains("6 至 12 个月</td><td>1</td><td>90 B（90 字节）"),
        "{section}"
    );
    assert!(
        section.contains("age_bucket=month_to_half_year"),
        "{section}"
    );
    assert!(
        section.contains("age_bucket=half_year_to_year"),
        "{section}"
    );
    assert!(
        !section.contains(fixture.recent_large.to_str().unwrap()),
        "{section}"
    );
    assert!(
        !section.contains(fixture.ancient.to_str().unwrap()),
        "{section}"
    );

    let bucket_page = get(&address, &format!("/?{query}&age_bucket=half_year_to_year"));
    assert!(bucket_page.starts_with("HTTP/1.1 200 OK"), "{bucket_page}");
    let bucket_section = bucket_page
        .split_once("<section id=\"file-age\">")
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(
        bucket_section.contains("6 至 12 个月：1 个文件"),
        "{bucket_section}"
    );
    assert!(
        bucket_section.contains(fixture.archive_old.to_str().unwrap()),
        "{bucket_section}"
    );
    assert!(
        !bucket_section.contains(fixture.archive_recent.to_str().unwrap()),
        "{bucket_section}"
    );

    let csv = get(&address, &format!("/file-age.csv?{query}"));
    assert!(csv.starts_with("HTTP/1.1 200 OK"), "{csv}");
    assert!(
        csv.to_ascii_lowercase()
            .contains("content-disposition: attachment; filename=spacehound-file-age.csv"),
        "{csv}"
    );
    assert!(csv.contains("\u{feff}路径,大小_字节,最后修改时间"), "{csv}");
    assert!(csv.contains(&format!(
        "{},{},{}",
        fixture.archive_old.display(),
        90,
        fixture.archive_old_time
    )));
    assert!(csv.contains(&format!(
        "{},{},{}",
        fixture.archive_recent.display(),
        30,
        fixture.archive_recent_time
    )));
    assert!(
        csv.find(fixture.archive_old.to_str().unwrap()).unwrap()
            < csv.find(fixture.archive_recent.to_str().unwrap()).unwrap(),
        "CSV 应按文件大小排序：{csv}"
    );
    assert!(
        !csv.contains(fixture.recent_large.to_str().unwrap()),
        "{csv}"
    );
    assert!(!csv.contains(fixture.ancient.to_str().unwrap()), "{csv}");
}
