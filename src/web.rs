use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{
    file_age::{self, AgeBucket, FileAgeFilters, FileAgeSort},
    filetype_map,
    filetype_usage::{self, CategoryUsage, DirectoryUsage},
    folder_treemap::{self, EntryKind, TreemapEntry},
    growth_compare::{self, GrowthReport},
    hardlink_inspect::{self, HardlinkInspection},
    large_file_review::{cleaning_manifest, file_type, filter_files, markdown_manifest, Filters},
    scan,
    scan_report::{self, FileFilters},
    snapshots::{NamedSnapshot, Snapshot},
    DuplicateGroup, ScanReport,
};

const CURRENT_SCAN: &str = "@current";

type FileTypeFilters = FileFilters;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DuplicateSort {
    Reclaimable,
    Occupied,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DuplicateFilters {
    path: String,
    min_size: u64,
    sort: DuplicateSort,
    descending: bool,
}

impl Default for DuplicateFilters {
    fn default() -> Self {
        Self {
            path: String::new(),
            min_size: 0,
            sort: DuplicateSort::Reclaimable,
            descending: true,
        }
    }
}

/// 在本机启动用于检查磁盘空间的轻量 Web 工作台。
pub fn serve(root: impl AsRef<Path>, bind: &str) -> io::Result<()> {
    serve_with_compare(root, bind, None)
}

/// 启动工作台，并可选地与一次已保存的快照比较。
pub fn serve_with_compare(
    root: impl AsRef<Path>,
    bind: &str,
    snapshot_path: Option<&Path>,
) -> io::Result<()> {
    let root = root.as_ref().canonicalize()?;
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "扫描路径必须是目录",
        ));
    }
    let snapshot = snapshot_path.map(crate::snapshots::load).transpose()?;
    let listener = TcpListener::bind(bind)?;
    eprintln!("Spacehound 工作台已启动：http://{}", bind);
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                if let Err(error) = handle_connection(stream, &root, snapshot.as_ref()) {
                    eprintln!("处理网页请求失败：{error}");
                }
            }
            Err(error) => eprintln!("接收网页请求失败：{error}"),
        }
    }
    Ok(())
}

fn handle_connection(
    mut stream: TcpStream,
    root: &Path,
    snapshot: Option<&Snapshot>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let mut content_length = 0_usize;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(query);
    let now = SystemTime::now();
    match (method, path) {
        ("GET", "/") => {
            let archive_filters = match archive_candidate_filters(&query, now) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let type_filters = match file_type_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let filters = match file_age_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let growth_filters = match growth_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            respond(
                &mut stream,
                "200 OK",
                page(
                    root,
                    snapshot,
                    &query,
                    PageFilters {
                        type_filters: &type_filters,
                        age_filters: &filters,
                        growth_filters: &growth_filters,
                        archive_filters: &archive_filters,
                        age_now: now,
                    },
                ),
                "text/html; charset=utf-8",
                "",
            )
        }
        ("GET", "/report.json" | "/report.csv") => {
            let group_by = match report_group_by(&query) {
                Ok(group_by) => group_by,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let (body, content_type, filename) = if path.ends_with(".json") {
                (
                    crate::scan_report::to_json(&report, group_by),
                    "application/json; charset=utf-8",
                    "spacehound-report.json",
                )
            } else {
                (
                    crate::scan_report::to_csv(&report, group_by),
                    "text/csv; charset=utf-8",
                    "spacehound-report.csv",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                body,
                content_type,
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("GET", "/directory-usage") => {
            let (depth, sort, limit) = match directory_usage_options(&query) {
                Ok(options) => options,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let rows = directory_usage_rows(&report, depth, sort, limit);
            respond(
                &mut stream,
                "200 OK",
                render_directory_usage_page(root, &report, &rows, depth, sort, limit),
                "text/html; charset=utf-8",
                "",
            )
        }
        ("GET", "/directory-usage.csv" | "/directory-usage.md") => {
            let (depth, sort, limit) = match directory_usage_options(&query) {
                Ok(options) => options,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let rows = directory_usage_rows(&report, depth, sort, limit);
            let (body, content_type, filename) = if path.ends_with(".csv") {
                (
                    crate::directory_usage::to_csv(&report.root, &rows),
                    "text/csv; charset=utf-8",
                    "spacehound-directory-usage.csv",
                )
            } else {
                (
                    crate::directory_usage::to_markdown(&report.root, &rows),
                    "text/markdown; charset=utf-8",
                    "spacehound-directory-usage.md",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                body,
                content_type,
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("GET", "/types.csv" | "/types-files.csv") => {
            let filters = match file_type_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let files = filter_type_files(&report, &filters);
            let (body, filename) = if path == "/types-files.csv" {
                let extensions = filetype_usage::summarize_extension_files(&files);
                (
                    filetype_usage::extension_files_to_csv(&report.root, &extensions),
                    "spacehound-type-files.csv",
                )
            } else {
                let extensions = filetype_usage::summarize_extensions(&files);
                (
                    filetype_usage::extensions_to_csv(&report.root, &extensions),
                    "spacehound-types.csv",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                body,
                "text/csv; charset=utf-8",
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("GET", "/type-files.csv") => {
            let filters = match file_type_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let files = scan_report::filter_files(&report, &filters);
            respond(
                &mut stream,
                "200 OK",
                scan_report::filtered_files_csv(&files),
                "text/csv; charset=utf-8",
                "Content-Disposition: attachment; filename=spacehound-filtered-files.csv\r\n",
            )
        }
        ("GET", "/hardlinks") => hardlink_detail(&mut stream, &query, root),
        ("GET", "/file-age.csv") => {
            let filters = match file_age_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let files = file_age::filter_files(&report, &filters, now);
            respond(
                &mut stream,
                "200 OK",
                file_age::csv_manifest(&files),
                "text/csv; charset=utf-8",
                "Content-Disposition: attachment; filename=spacehound-file-age.csv\r\n",
            )
        }
        ("GET", "/archive-candidates.csv" | "/archive-candidates.md") => {
            let filters = match archive_candidate_filters(&query, now) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let files = crate::archive_candidates::filter_files(&report, &filters);
            let (body, content_type, filename) = if path.ends_with(".csv") {
                (
                    crate::archive_candidates::csv_manifest(&files),
                    "text/csv; charset=utf-8",
                    "spacehound-archive-candidates.csv",
                )
            } else {
                (
                    crate::archive_candidates::markdown_manifest(&files),
                    "text/markdown; charset=utf-8",
                    "spacehound-archive-candidates.md",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                body,
                content_type,
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("GET", "/duplicates.csv" | "/duplicates.md") => {
            let filters = match duplicate_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let report = scan(root)?;
            let groups = duplicate_groups_for_filters(&report, &filters);
            let (body, content_type, filename) = if path == "/duplicates.md" {
                (
                    duplicate_markdown_manifest(&groups),
                    "text/markdown; charset=utf-8",
                    "spacehound-duplicates.md",
                )
            } else {
                (
                    crate::duplicate_files::csv_manifest_groups(&groups),
                    "text/csv; charset=utf-8",
                    "spacehound-duplicates.csv",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                body,
                content_type,
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("GET", "/changes.csv" | "/changes.json") => {
            let filters = match growth_filters(&query) {
                Ok(filters) => filters,
                Err(error) => {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        error,
                        "text/plain; charset=utf-8",
                        "",
                    )
                }
            };
            let comparison = if query.contains_key("old") || query.contains_key("new") {
                let (Some(old_name), Some(new_name)) = (query.get("old"), query.get("new")) else {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        "具名快照导出需要同时指定 old 和 new。".to_owned(),
                        "text/plain; charset=utf-8",
                        "",
                    );
                };
                let pair = if new_name == CURRENT_SCAN {
                    let report = scan(root)?;
                    match load_named_snapshot(root, old_name) {
                        Ok(Some(previous)) => Some((previous, snapshot_from_report(&report))),
                        Ok(None) => {
                            return respond(
                                &mut stream,
                                "400 Bad Request",
                                "之前必须选择此扫描目录中已保存的具名快照。".to_owned(),
                                "text/plain; charset=utf-8",
                                "",
                            )
                        }
                        Err(error) => {
                            return respond(
                                &mut stream,
                                "500 Internal Server Error",
                                format!("无法读取具名快照：{}", escape(&error.to_string())),
                                "text/plain; charset=utf-8",
                                "",
                            )
                        }
                    }
                } else {
                    match load_named_pair(root, old_name, new_name) {
                        Ok(pair) => pair,
                        Err(error) => {
                            return respond(
                                &mut stream,
                                "500 Internal Server Error",
                                format!("无法读取具名快照：{}", escape(&error.to_string())),
                                "text/plain; charset=utf-8",
                                "",
                            )
                        }
                    }
                };
                let Some(pair) = pair else {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        "只能比较此扫描目录中已保存的具名快照，或将当前选择为本次实时扫描。"
                            .to_owned(),
                        "text/plain; charset=utf-8",
                        "",
                    );
                };
                match growth_compare::compare(&pair.0, &pair.1) {
                    Ok(comparison) => comparison,
                    Err(error) => {
                        return respond(
                            &mut stream,
                            "400 Bad Request",
                            format!("无法比较具名快照：{}", escape(&error.to_string())),
                            "text/plain; charset=utf-8",
                            "",
                        )
                    }
                }
            } else {
                let Some(previous) = snapshot else {
                    return respond(
                        &mut stream,
                        "409 Conflict",
                        "请先通过 --compare 加载一个已保存快照。".to_owned(),
                        "text/plain; charset=utf-8",
                        "",
                    );
                };
                let report = scan(root)?;
                let current = snapshot_from_report(&report);
                match growth_compare::compare(previous, &current) {
                    Ok(comparison) => comparison,
                    Err(error) => {
                        return respond(
                            &mut stream,
                            "400 Bad Request",
                            format!("无法比较快照：{}", escape(&error.to_string())),
                            "text/plain; charset=utf-8",
                            "",
                        )
                    }
                }
            };
            let comparison = filter_growth(&comparison, &filters);
            let (body, content_type, filename) = if path == "/changes.json" {
                (
                    changes_json(&comparison),
                    "application/json; charset=utf-8",
                    "spacehound-changes.json",
                )
            } else {
                (
                    growth_compare::changes_csv(&comparison),
                    "text/csv; charset=utf-8",
                    "spacehound-changes.csv",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                body,
                content_type,
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("POST", "/large-files.csv" | "/large-files.md") => {
            if content_length > 2 * 1024 * 1024 {
                return respond(
                    &mut stream,
                    "413 Payload Too Large",
                    "所选路径过多，请分批导出。".to_owned(),
                    "text/plain; charset=utf-8",
                    "",
                );
            }
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body)?;
            let selected_paths = selected_paths_from_form(&body)
                .into_iter()
                .filter(|path| path.starts_with(root))
                .collect::<Vec<_>>();
            let report = scan(root)?;
            let selected_order = selected_paths
                .iter()
                .enumerate()
                .map(|(index, path)| (path.clone(), index))
                .collect::<BTreeMap<_, _>>();
            let selected_paths = selected_paths.into_iter().collect::<HashSet<_>>();
            let files = filter_files(
                &report,
                &Filters {
                    min_size: 0,
                    directory: None,
                    file_type: None,
                },
            )
            .into_iter()
            .filter(|file| selected_paths.contains(&file.path))
            .collect::<Vec<_>>();
            let mut files = files;
            files.sort_by_key(|file| {
                selected_order
                    .get(&file.path)
                    .copied()
                    .unwrap_or(usize::MAX)
            });
            let (manifest, content_type, filename) = if path.ends_with(".md") {
                (
                    markdown_manifest(&files),
                    "text/markdown; charset=utf-8",
                    "spacehound-large-files.md",
                )
            } else {
                (
                    cleaning_manifest(&files),
                    "text/csv; charset=utf-8",
                    "spacehound-large-files.csv",
                )
            };
            respond(
                &mut stream,
                "200 OK",
                manifest,
                content_type,
                &format!("Content-Disposition: attachment; filename={filename}\r\n"),
            )
        }
        ("GET", "/open") => open_location(&mut stream, target, root),
        _ => respond(
            &mut stream,
            "404 Not Found",
            "找不到此页面".to_owned(),
            "text/html; charset=utf-8",
            "",
        ),
    }
}

fn hardlink_detail(
    stream: &mut TcpStream,
    query: &std::collections::HashMap<String, String>,
    root: &Path,
) -> io::Result<()> {
    let Some(target) = query.get("path").map(Path::new) else {
        return respond(
            stream,
            "400 Bad Request",
            "缺少有效的文件路径。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    };
    let Ok(metadata) = std::fs::symlink_metadata(target) else {
        return respond(
            stream,
            "404 Not Found",
            "找不到扫描目录中的文件。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    };
    if !metadata.file_type().is_file() {
        return respond(
            stream,
            "404 Not Found",
            "找不到扫描目录中的文件。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    }
    let Ok(canonical_target) = target.canonicalize() else {
        return respond(
            stream,
            "404 Not Found",
            "找不到扫描目录中的文件。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    };
    if !canonical_target.starts_with(root) {
        return respond(
            stream,
            "404 Not Found",
            "找不到扫描目录中的文件。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    }

    match hardlink_inspect::inspect(&canonical_target, root) {
        Ok(inspection) => respond(
            stream,
            "200 OK",
            render_hardlink_inspection(&inspection),
            "text/html; charset=utf-8",
            "",
        ),
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => respond(
            stream,
            "404 Not Found",
            "找不到扫描目录中的普通文件。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        ),
        Err(error) => respond(
            stream,
            "500 Internal Server Error",
            format!("无法检查硬链接：{}", escape(&error.to_string())),
            "text/plain; charset=utf-8",
            "",
        ),
    }
}

fn render_hardlink_inspection(inspection: &HardlinkInspection) -> String {
    let target = inspection.target.display().to_string();
    let mut html = String::from(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>硬链接路径 · Spacehound</title><style>body{margin:0;background:#f3f5f7;color:#202a33;font:15px/1.55 system-ui,-apple-system,\"Segoe UI\",sans-serif}main{max-width:900px;margin:28px auto;padding:0 20px}section{background:#fff;border:1px solid #dce2e7;border-radius:9px;padding:18px;margin:16px 0}h1{font-size:24px}.muted{color:#687782}.path{font:13px/1.6 ui-monospace,monospace;overflow-wrap:anywhere}.warning{border-left:4px solid #bd7432;background:#fff9f2;padding:12px}.path-list{padding-left:22px}.path-list li{margin:8px 0}.back{color:#176b87}</style></head><body><main>",
    );
    html.push_str("<p><a class=\"back\" href=\"/\">返回工作台</a></p><h1>硬链接路径与共享占用</h1><p class=\"muted\">硬链接组中的多个路径指向同一文件对象，并共享同一份数据。以下列出在扫描目录内确认指向所选文件的路径。扫描不会跟随符号链接；内容相同但属于独立文件的副本不属于硬链接，也不会列在此处。</p><section><h2>所选文件对象</h2><p class=\"path\">");
    html.push_str(&escape(&target));
    html.push_str("</p><p>逻辑大小：");
    html.push_str(&format!(
        "{}（{} 字节）",
        human_bytes(inspection.logical_size),
        inspection.logical_size
    ));
    html.push_str("</p><p>共享数据实际占用（同一文件对象只计一次）：");
    match inspection.allocated_size {
        Some(size) => html.push_str(&format!("{}（{} 字节）", human_bytes(size), size)),
        None => html.push_str("不可用"),
    }
    html.push_str("</p><p class=\"muted\">文件大小是逻辑长度；实际占用是文件系统报告的分配空间，可能受稀疏文件、压缩和分配单位影响。这里显示的是共享文件对象本身的占用，不是删除后可释放空间的预测。</p><p>系统链接数（可能包含扫描目录外的路径）：");
    match inspection.system_link_count {
        Some(count) => html.push_str(&count.to_string()),
        None => html.push_str("此平台未提供"),
    }
    html.push_str("</p><p class=\"muted\">删除所选路径只会删除这个路径名，通常不会释放共享数据块；其他硬链接仍可访问同一文件数据。数据块通常要等最后一个硬链接删除且文件不再打开后才释放。</p></section><section><h2>扫描目录内共享路径</h2><p class=\"muted\">确认路径数：");
    html.push_str(&inspection.matching_paths.len().to_string());
    html.push_str("</p>");
    if inspection.matching_paths.is_empty() {
        html.push_str("<p class=\"muted\">没有找到可确认匹配的路径。</p>");
    } else {
        html.push_str("<ul class=\"path-list\">");
        for path in &inspection.matching_paths {
            html.push_str("<li class=\"path\">");
            html.push_str(&escape(&path.display().to_string()));
            if path == &inspection.target {
                html.push_str(" <strong>（所选文件）</strong>");
            }
            html.push_str("</li>");
        }
        html.push_str("</ul>");
    }
    if let Some(count) = inspection.links_not_found_under_root {
        if inspection.search_may_be_incomplete {
            html.push_str(&format!(
                "<p>尚未定位的系统链接数：{count}。它们可能位于扫描目录外；由于搜索结果不完整，也可能是扫描目录内未能找到的路径。</p>"
            ));
        } else {
            html.push_str(&format!(
                "<p>系统链接数中未在扫描目录内定位的数量：{count}，可能位于扫描目录外。</p>"
            ));
        }
    }
    if inspection.search_may_be_incomplete {
        html.push_str("<div class=\"warning\" role=\"status\"><strong>搜索结果可能不完整。</strong><p>部分目录无法完整读取，或部分文件无法取得身份信息，因此扫描目录内仍可能存在未列出的硬链接路径。</p>");
        if !inspection.incomplete_directories.is_empty() {
            html.push_str(&format!(
                "<p>无法完整读取的目录或目录项：{} 处。</p>",
                inspection.incomplete_directories.len()
            ));
        }
        if !inspection.identity_unavailable_paths.is_empty() {
            html.push_str(&format!(
                "<p>无法取得文件身份的路径：{} 个。</p>",
                inspection.identity_unavailable_paths.len()
            ));
        }
        html.push_str("</div>");
    }
    html.push_str("</section></main></body></html>");
    html
}

fn respond(
    stream: &mut TcpStream,
    status: &str,
    body: String,
    content_type: &str,
    extra_headers: &str,
) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n{extra_headers}\r\n{}",
        body.len(),
        body
    )
}

struct PageFilters<'a> {
    type_filters: &'a FileTypeFilters,
    age_filters: &'a FileAgeFilters,
    growth_filters: &'a GrowthFilters,
    archive_filters: &'a crate::archive_candidates::ModifiedTimeFilter,
    age_now: SystemTime,
}

fn page(
    root: &Path,
    snapshot: Option<&Snapshot>,
    query: &std::collections::HashMap<String, String>,
    filters: PageFilters<'_>,
) -> String {
    let PageFilters {
        type_filters,
        age_filters,
        growth_filters,
        archive_filters,
        age_now,
    } = filters;
    let report = match scan(root) {
        Ok(report) => report,
        Err(error) => return format!("<h1>扫描失败</h1><p>{}</p>", escape(&error.to_string())),
    };
    let named_snapshots = match crate::snapshots::list_named(root) {
        Ok(snapshots) => snapshots,
        Err(error) => {
            return render_page(
                root,
                &report,
                None,
                PageOptions {
                    notice: Some(&format!("无法读取具名快照列表：{error}")),
                    named_snapshots: &[],
                    selected_old: query.get("old").map(String::as_str),
                    selected_new: query.get("new").map(String::as_str),
                    selected_change_dir: None,
                    growth_description: None,
                    directory_snapshots: None,
                    growth_filters,
                    archive_filters,
                    type_filters,
                    age_filters,
                    age_now,
                },
            )
        }
    };
    let old_name = query.get("old").map(String::as_str);
    let new_name = query.get("new").map(String::as_str);
    if old_name.is_some() || new_name.is_some() {
        let (Some(old_name), Some(new_name)) = (old_name, new_name) else {
            return render_page(
                root,
                &report,
                None,
                PageOptions {
                    notice: Some("具名快照比较需要同时选择之前和当前快照。"),
                    named_snapshots: &named_snapshots,
                    selected_old: old_name,
                    selected_new: new_name,
                    selected_change_dir: None,
                    growth_description: None,
                    directory_snapshots: None,
                    growth_filters,
                    archive_filters,
                    type_filters,
                    age_filters,
                    age_now,
                },
            );
        };
        let pair = if new_name == CURRENT_SCAN {
            match load_named_snapshot(root, old_name) {
                Ok(Some(previous)) => Ok(Some((previous, snapshot_from_report(&report)))),
                Ok(None) => Ok(None),
                Err(error) => Err(error),
            }
        } else {
            load_named_pair(root, old_name, new_name)
        };
        return match pair {
            Ok(Some((previous, current))) => render_comparison_page(
                root,
                &report,
                ComparisonPageOptions {
                    previous: &previous,
                    current: &current,
                    named_snapshots: &named_snapshots,
                    selected_old: Some(old_name),
                    selected_new: Some(new_name),
                    description: &format!("与具名快照“{old_name}”和“{new_name}”比较。"),
                    error_label: "无法比较具名快照",
                    query,
                    type_filters,
                    age_filters,
                    growth_filters,
                    archive_filters,
                    age_now,
                },
            ),
            Ok(None) => render_page(
                root,
                &report,
                None,
                PageOptions {
                    notice: Some("之前必须选择此扫描目录中已保存的具名快照，当前可选择具名快照或本次实时扫描。"),
                    named_snapshots: &named_snapshots,
                    selected_old: Some(old_name),
                    selected_new: Some(new_name),
                    selected_change_dir: None,
                    growth_description: None,
                    directory_snapshots: None,
                    growth_filters,
                    archive_filters,
                    type_filters,
                    age_filters,
                    age_now,
                },
            ),
            Err(error) => render_page(
                root,
                &report,
                None,
                PageOptions {
                    notice: Some(&format!("无法读取具名快照：{error}")),
                    named_snapshots: &named_snapshots,
                    selected_old: Some(old_name),
                    selected_new: Some(new_name),
                    selected_change_dir: None,
                    growth_description: None,
                    directory_snapshots: None,
                    growth_filters,
                    archive_filters,
                    type_filters,
                    age_filters,
                    age_now,
                },
            ),
        };
    }
    if let Some(previous) = snapshot {
        let current = snapshot_from_report(&report);
        return render_comparison_page(
            root,
            &report,
            ComparisonPageOptions {
                previous,
                current: &current,
                named_snapshots: &named_snapshots,
                selected_old: None,
                selected_new: None,
                description: "与已加载快照比较。",
                error_label: "无法比较快照",
                query,
                type_filters,
                age_filters,
                growth_filters,
                archive_filters,
                age_now,
            },
        );
    }
    render_page(
        root,
        &report,
        None,
        PageOptions {
            notice: None,
            named_snapshots: &named_snapshots,
            selected_old: None,
            selected_new: None,
            selected_change_dir: None,
            growth_description: None,
            directory_snapshots: None,
            growth_filters,
            archive_filters,
            type_filters,
            age_filters,
            age_now,
        },
    )
}

struct ComparisonPageOptions<'a> {
    previous: &'a Snapshot,
    current: &'a Snapshot,
    named_snapshots: &'a [NamedSnapshot],
    selected_old: Option<&'a str>,
    selected_new: Option<&'a str>,
    description: &'a str,
    error_label: &'a str,
    query: &'a std::collections::HashMap<String, String>,
    type_filters: &'a FileTypeFilters,
    age_filters: &'a FileAgeFilters,
    growth_filters: &'a GrowthFilters,
    archive_filters: &'a crate::archive_candidates::ModifiedTimeFilter,
    age_now: SystemTime,
}

fn render_comparison_page(
    root: &Path,
    report: &ScanReport,
    options: ComparisonPageOptions<'_>,
) -> String {
    let growth = match growth_compare::compare(options.previous, options.current) {
        Ok(growth) => growth,
        Err(error) => {
            let notice = if options.previous.root != options.current.root {
                format!(
                    "{}：{error}。之前的扫描根目录：{}；当前扫描根目录：{}。请确保两个快照对应同一扫描目录范围。",
                    options.error_label,
                    options.previous.root.display(),
                    options.current.root.display()
                )
            } else {
                format!("{}：{error}", options.error_label)
            };
            return render_page(
                root,
                report,
                None,
                PageOptions {
                    notice: Some(&notice),
                    named_snapshots: options.named_snapshots,
                    selected_old: options.selected_old,
                    selected_new: options.selected_new,
                    selected_change_dir: None,
                    growth_description: None,
                    directory_snapshots: None,
                    growth_filters: options.growth_filters,
                    archive_filters: options.archive_filters,
                    type_filters: options.type_filters,
                    age_filters: options.age_filters,
                    age_now: options.age_now,
                },
            );
        }
    };
    let (selected_change_dir, notice) = match options.query.get("change_dir") {
        Some(value) => {
            let path = Path::new(value);
            let exists_in_snapshots = path == root
                || options
                    .previous
                    .directories
                    .iter()
                    .chain(&options.current.directories)
                    .any(|directory| directory == path);
            if path.starts_with(root) && exists_in_snapshots {
                (Some(path), None)
            } else {
                (None, Some("目录详情路径不属于所比较快照的目录。"))
            }
        }
        None => (None, None),
    };
    render_page(
        root,
        report,
        Some(&growth),
        PageOptions {
            notice,
            named_snapshots: options.named_snapshots,
            selected_old: options.selected_old,
            selected_new: options.selected_new,
            selected_change_dir,
            growth_description: Some(options.description),
            directory_snapshots: Some((options.previous, options.current)),
            growth_filters: options.growth_filters,
            archive_filters: options.archive_filters,
            type_filters: options.type_filters,
            age_filters: options.age_filters,
            age_now: options.age_now,
        },
    )
}

fn load_named_pair(
    root: &Path,
    old_name: &str,
    new_name: &str,
) -> io::Result<Option<(Snapshot, Snapshot)>> {
    if new_name == CURRENT_SCAN {
        return Ok(None);
    }
    let Some(old) = load_named_snapshot(root, old_name)? else {
        return Ok(None);
    };
    let Some(new) = load_named_snapshot(root, new_name)? else {
        return Ok(None);
    };
    Ok(Some((old, new)))
}

fn load_named_snapshot(root: &Path, name: &str) -> io::Result<Option<Snapshot>> {
    if name == CURRENT_SCAN {
        return Ok(None);
    }
    let named_snapshots = crate::snapshots::list_named(root)?;
    let Some(path) = named_snapshots
        .iter()
        .find(|snapshot| snapshot.name == name)
        .map(|snapshot| &snapshot.path)
    else {
        return Ok(None);
    };
    let canonical_root = root.canonicalize()?;
    let snapshot = crate::snapshots::load(path)?;
    if snapshot.root != canonical_root {
        return Ok(None);
    }
    Ok(Some(snapshot))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GrowthDirection {
    All,
    Growth,
    Shrink,
}

impl GrowthDirection {
    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Growth => "growth",
            Self::Shrink => "shrink",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct GrowthFilters {
    path: String,
    direction: GrowthDirection,
}

fn growth_filters(
    query: &std::collections::HashMap<String, String>,
) -> Result<GrowthFilters, String> {
    let path = query
        .get("change_path")
        .map(|value| value.trim().to_owned())
        .unwrap_or_default();
    let direction = match query.get("change_direction").map(String::as_str) {
        None | Some("") | Some("all") => GrowthDirection::All,
        Some("growth") => GrowthDirection::Growth,
        Some("shrink") => GrowthDirection::Shrink,
        Some(_) => return Err("变化方向必须是 all、growth 或 shrink。".to_owned()),
    };
    Ok(GrowthFilters { path, direction })
}

fn archive_candidate_filters(
    query: &std::collections::HashMap<String, String>,
    now: SystemTime,
) -> Result<crate::archive_candidates::ModifiedTimeFilter, String> {
    let after = query.get("after").filter(|value| !value.is_empty());
    let before = query.get("before").filter(|value| !value.is_empty());
    crate::archive_candidates::parse_filter(
        after.map(String::as_str),
        before.map(String::as_str),
        now,
    )
}

fn filter_growth(growth: &GrowthReport, filters: &GrowthFilters) -> GrowthReport {
    let matches = |change: &growth_compare::FileChange| {
        let path_matches = filters.path.is_empty()
            || change
                .path
                .display()
                .to_string()
                .to_lowercase()
                .contains(&filters.path.to_lowercase());
        let direction_matches = match filters.direction {
            GrowthDirection::All => true,
            GrowthDirection::Growth => match (change.previous_size, change.current_size) {
                (None, Some(_)) => true,
                (Some(_), None) => false,
                (Some(_), Some(_)) => change.delta > 0,
                (None, None) => false,
            },
            GrowthDirection::Shrink => match (change.previous_size, change.current_size) {
                (None, Some(_)) => false,
                (Some(_), None) => true,
                (Some(_), Some(_)) => change.delta < 0,
                (None, None) => false,
            },
        };
        path_matches && direction_matches
    };
    let mut filtered = growth.clone();
    filtered.file_changes.retain(matches);
    filtered.new_files.retain(|file| {
        filters.path.is_empty()
            || file
                .path
                .display()
                .to_string()
                .to_lowercase()
                .contains(&filters.path.to_lowercase())
    });
    if filters.direction == GrowthDirection::Shrink {
        filtered.new_files.clear();
    }
    filtered.added_files.retain(|file| {
        filters.direction != GrowthDirection::Shrink
            && (filters.path.is_empty()
                || file
                    .path
                    .display()
                    .to_string()
                    .to_lowercase()
                    .contains(&filters.path.to_lowercase()))
    });
    filtered.removed_files.retain(|file| {
        filters.direction != GrowthDirection::Growth
            && (filters.path.is_empty()
                || file
                    .path
                    .display()
                    .to_string()
                    .to_lowercase()
                    .contains(&filters.path.to_lowercase()))
    });
    filtered.resized_files.retain(|change| {
        let path_matches = filters.path.is_empty()
            || change
                .path
                .display()
                .to_string()
                .to_lowercase()
                .contains(&filters.path.to_lowercase());
        let direction_matches = match filters.direction {
            GrowthDirection::All => true,
            GrowthDirection::Growth => change.delta > 0,
            GrowthDirection::Shrink => change.delta < 0,
        };
        path_matches && direction_matches
    });
    filtered
}

fn changes_export_url(
    format: &str,
    old_name: Option<&str>,
    new_name: Option<&str>,
    filters: &GrowthFilters,
) -> String {
    let mut parameters = Vec::new();
    if let (Some(old_name), Some(new_name)) = (old_name, new_name) {
        parameters.push(format!("old={}", percent_encode_component(old_name)));
        parameters.push(format!("new={}", percent_encode_component(new_name)));
    }
    if !filters.path.is_empty() {
        parameters.push(format!(
            "change_path={}",
            percent_encode_component(&filters.path)
        ));
    }
    if filters.direction != GrowthDirection::All {
        parameters.push(format!("change_direction={}", filters.direction.key()));
    }
    if parameters.is_empty() {
        format!("/changes.{format}")
    } else {
        format!("/changes.{format}?{}", parameters.join("&"))
    }
}

fn growth_navigation_url(
    old_name: Option<&str>,
    new_name: Option<&str>,
    filters: &GrowthFilters,
    change_dir: Option<&Path>,
) -> String {
    let mut parameters = Vec::new();
    if let (Some(old_name), Some(new_name)) = (old_name, new_name) {
        parameters.push(format!("old={}", percent_encode_component(old_name)));
        parameters.push(format!("new={}", percent_encode_component(new_name)));
    }
    parameters.push(format!(
        "change_path={}",
        percent_encode_component(&filters.path)
    ));
    parameters.push(format!("change_direction={}", filters.direction.key()));
    if let Some(change_dir) = change_dir {
        parameters.push(format!(
            "change_dir={}",
            percent_encode_component(&change_dir.display().to_string())
        ));
    }
    format!("/?{}#growth-results", parameters.join("&"))
}

fn snapshot_from_report(report: &ScanReport) -> Snapshot {
    Snapshot::from_report(report)
}

fn open_location(stream: &mut TcpStream, target: &str, root: &Path) -> io::Result<()> {
    if !stream.peer_addr()?.ip().is_loopback() {
        return respond(
            stream,
            "403 Forbidden",
            "仅允许本机打开扫描位置。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    }

    let path = target
        .split_once('?')
        .and_then(|(_, query)| query.split('&').find_map(|part| part.strip_prefix("path=")))
        .and_then(percent_decode_path);
    let Some(path) = path else {
        return respond(
            stream,
            "400 Bad Request",
            "缺少有效的路径。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    };
    let Ok(path) = path.canonicalize() else {
        return respond(
            stream,
            "404 Not Found",
            "找不到该位置。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    };
    if !path.starts_with(root) {
        return respond(
            stream,
            "404 Not Found",
            "找不到该位置。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    }

    let directory = if path.is_dir() {
        path
    } else if path.is_file() {
        path.parent().unwrap_or(root).to_path_buf()
    } else {
        return respond(
            stream,
            "404 Not Found",
            "找不到该位置。".to_owned(),
            "text/plain; charset=utf-8",
            "",
        );
    };
    let result = open_directory(&directory);
    match result {
        Ok(()) => respond(
            stream,
            "200 OK",
            "已在文件管理器中打开位置。<p><a href=\"/\">返回工作台</a></p>".to_owned(),
            "text/html; charset=utf-8",
            "",
        ),
        Err(error) => respond(
            stream,
            "500 Internal Server Error",
            format!("无法打开位置：{}", escape(&error.to_string())),
            "text/plain; charset=utf-8",
            "",
        ),
    }
}

fn percent_decode_component(value: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut chars = value.bytes();
    while let Some(byte) = chars.next() {
        if byte == b'%' {
            let high = (chars.next()? as char).to_digit(16)? as u8;
            let low = (chars.next()? as char).to_digit(16)? as u8;
            bytes.push((high << 4) | low);
        } else if byte == b'+' {
            bytes.push(b' ');
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn percent_decode_path(value: &str) -> Option<std::path::PathBuf> {
    percent_decode_component(value).map(std::path::PathBuf::from)
}

fn parse_query(query: &str) -> std::collections::HashMap<String, String> {
    query
        .split('&')
        .filter_map(|field| {
            let (key, value) = field.split_once('=')?;
            Some((
                percent_decode_component(key)?,
                percent_decode_component(value)?,
            ))
        })
        .collect()
}

fn query_param<'a>(
    query: &'a std::collections::HashMap<String, String>,
    name: &str,
    alias: &str,
) -> Option<&'a str> {
    query
        .get(name)
        .or_else(|| query.get(alias))
        .map(String::as_str)
}

fn duplicate_filters(
    query: &std::collections::HashMap<String, String>,
) -> Result<DuplicateFilters, String> {
    let path = query_param(query, "path", "duplicate_path")
        .unwrap_or_default()
        .to_owned();
    let min_size = query_param(query, "min_size", "duplicate_min_size")
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| "最小文件大小必须是非负整数（字节）。".to_owned())
        })
        .transpose()?
        .unwrap_or(0);
    let sort = match query_param(query, "sort", "duplicate_sort") {
        None | Some("") | Some("reclaimable") => DuplicateSort::Reclaimable,
        Some("occupied") => DuplicateSort::Occupied,
        Some(_) => return Err("重复文件排序依据必须是 reclaimable 或 occupied。".to_owned()),
    };
    let descending = match query_param(query, "order", "duplicate_order") {
        None | Some("") | Some("desc") => true,
        Some("asc") => false,
        Some(_) => return Err("重复文件排序方向必须是 desc 或 asc。".to_owned()),
    };
    Ok(DuplicateFilters {
        path,
        min_size,
        sort,
        descending,
    })
}

fn report_group_by(
    query: &std::collections::HashMap<String, String>,
) -> Result<crate::scan_report::GroupBy, String> {
    match query_param(query, "group_by", "group") {
        None | Some("") | Some("directory") => Ok(crate::scan_report::GroupBy::Directory),
        Some("extension") => Ok(crate::scan_report::GroupBy::Extension),
        Some("size") => Ok(crate::scan_report::GroupBy::Size),
        Some(_) => Err("完整报告分组必须是 directory、extension 或 size。".to_owned()),
    }
}

fn duplicate_groups_for_filters<'a>(
    report: &'a ScanReport,
    filters: &DuplicateFilters,
) -> Vec<&'a DuplicateGroup> {
    if *filters == DuplicateFilters::default() {
        return crate::duplicate_files::ordered_groups(report);
    }

    let path_filter = filters.path.to_lowercase();
    let mut groups = report
        .duplicate_groups
        .iter()
        .filter(|group| {
            group.size >= filters.min_size
                && (path_filter.is_empty()
                    || group.files.iter().any(|file| {
                        file.path
                            .display()
                            .to_string()
                            .to_lowercase()
                            .contains(&path_filter)
                    }))
        })
        .collect::<Vec<_>>();
    groups.sort_by(|left, right| {
        let left_value = match filters.sort {
            DuplicateSort::Reclaimable => left.reclaimable_bytes,
            DuplicateSort::Occupied => left.duplicate_bytes,
        };
        let right_value = match filters.sort {
            DuplicateSort::Reclaimable => right.reclaimable_bytes,
            DuplicateSort::Occupied => right.duplicate_bytes,
        };
        let value_order = if filters.descending {
            right_value.cmp(&left_value)
        } else {
            left_value.cmp(&right_value)
        };
        value_order.then_with(|| {
            left.files
                .first()
                .map(|file| &file.path)
                .cmp(&right.files.first().map(|file| &file.path))
        })
    });
    groups
}

fn file_type_filters(
    query: &std::collections::HashMap<String, String>,
) -> Result<FileTypeFilters, String> {
    let min_size = query_param(query, "min_size", "type_min_size")
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| "最小文件大小必须是非负整数（字节）。".to_owned())
        })
        .transpose()?
        .unwrap_or(0);
    let file_type = match query_param(query, "file_type", "type_category") {
        None | Some("") => None,
        Some("video" | "视频") => Some(filetype_map::FileCategory::Video),
        Some("image" | "图片") => Some(filetype_map::FileCategory::Image),
        Some("audio" | "音频") => Some(filetype_map::FileCategory::Audio),
        Some("archive" | "压缩包") => Some(filetype_map::FileCategory::Archive),
        Some("other" | "其他") => Some(filetype_map::FileCategory::Other),
        Some(_) => return Err("文件类别必须是 video、image、audio、archive 或 other。".to_owned()),
    };
    let directory = query
        .get("directory")
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let path_contains = query
        .get("path")
        .or_else(|| query.get("type_path"))
        .filter(|value| !value.trim().is_empty())
        .cloned();
    let extension = query_param(query, "extension", "type_extension")
        .filter(|value| !value.trim().is_empty())
        .map(filetype_map::normalize_extension_filter);
    Ok(FileFilters {
        file_type,
        min_size,
        directory,
        path_contains,
        extension,
    })
}

fn filter_type_files(report: &ScanReport, filters: &FileTypeFilters) -> Vec<crate::FileEntry> {
    scan_report::filter_files(report, filters)
        .into_iter()
        .cloned()
        .collect()
}

fn file_type_csv_url(route: &str, filters: &FileTypeFilters) -> String {
    format!(
        "{route}?file_type={}&extension={}&directory={}&min_size={}&type_path={}",
        filters.file_type.map(file_category_key).unwrap_or_default(),
        percent_encode_component(filters.extension.as_deref().unwrap_or_default()),
        percent_encode_component(
            &filters
                .directory
                .as_deref()
                .map(|directory| directory.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        filters.min_size,
        percent_encode_component(filters.path_contains.as_deref().unwrap_or_default()),
    )
}

fn file_category_key(category: filetype_map::FileCategory) -> &'static str {
    match category {
        filetype_map::FileCategory::Video => "video",
        filetype_map::FileCategory::Image => "image",
        filetype_map::FileCategory::Audio => "audio",
        filetype_map::FileCategory::Archive => "archive",
        filetype_map::FileCategory::Other => "other",
    }
}

fn file_age_filters(
    query: &std::collections::HashMap<String, String>,
) -> Result<FileAgeFilters, String> {
    let min_size = query
        .get("age_min_size")
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| "最小文件大小必须是非负整数（字节）。".to_owned())
        })
        .transpose()?
        .unwrap_or(0);
    let directory = query
        .get("age_directory")
        .filter(|value| !value.trim().is_empty())
        .map(std::path::PathBuf::from);
    let modified_after = parse_age_date(query, "age_after", "起始日期")?;
    let modified_before = parse_age_date(query, "age_before", "结束日期")?;
    if let (Some(after), Some(before)) = (modified_after, modified_before) {
        if after > before {
            return Err("起始日期不能晚于结束日期。".to_owned());
        }
    }
    let sort = match query.get("age_sort").map(String::as_str) {
        None | Some("") | Some("size") => FileAgeSort::Size,
        Some("modified") => FileAgeSort::Modified,
        Some(_) => return Err("排序方式必须是 size 或 modified。".to_owned()),
    };
    let bucket = match query.get("age_bucket").map(String::as_str) {
        None | Some("") => None,
        Some(key) => Some(
            AgeBucket::ALL
                .into_iter()
                .find(|bucket| bucket.key() == key)
                .ok_or_else(|| "文件年龄分组无效。".to_owned())?,
        ),
    };

    Ok(FileAgeFilters {
        min_size,
        directory,
        modified_after,
        modified_before,
        bucket,
        sort,
    })
}

fn parse_age_date(
    query: &std::collections::HashMap<String, String>,
    key: &str,
    label: &str,
) -> Result<Option<SystemTime>, String> {
    query
        .get(key)
        .filter(|value| !value.is_empty())
        .map(|value| {
            file_age::parse_date(value)
                .ok_or_else(|| format!("{label}无效，请使用 YYYY-MM-DD 格式。"))
        })
        .transpose()
}

fn file_age_url(filters: &FileAgeFilters, bucket: Option<AgeBucket>) -> String {
    let mut params = vec![format!("age_min_size={}", filters.min_size)];
    if let Some(directory) = &filters.directory {
        params.push(format!(
            "age_directory={}",
            percent_encode_component(&directory.to_string_lossy())
        ));
    }
    if let Some(date) = filters.modified_after {
        params.push(format!(
            "age_after={}",
            &file_age::format_modified(date)[..10]
        ));
    }
    if let Some(date) = filters.modified_before {
        params.push(format!(
            "age_before={}",
            &file_age::format_modified(date)[..10]
        ));
    }
    params.push(format!(
        "age_sort={}",
        match filters.sort {
            FileAgeSort::Size => "size",
            FileAgeSort::Modified => "modified",
        }
    ));
    if let Some(bucket) = bucket {
        params.push(format!("age_bucket={}", bucket.key()));
    }
    format!("/?{}", params.join("&"))
}

fn file_age_csv_url(filters: &FileAgeFilters) -> String {
    file_age_url(filters, filters.bucket).replacen("/?", "/file-age.csv?", 1)
}

fn archive_candidates_url(
    format: &str,
    filters: &crate::archive_candidates::ModifiedTimeFilter,
) -> String {
    let mut parameters = Vec::new();
    if let Some(after) = filters
        .after_value
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        parameters.push(format!("after={}", percent_encode_component(after)));
    }
    if let Some(before) = filters
        .before_value
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        parameters.push(format!("before={}", percent_encode_component(before)));
    }
    if parameters.is_empty() {
        format!("/archive-candidates.{format}")
    } else {
        format!("/archive-candidates.{format}?{}", parameters.join("&"))
    }
}

fn render_archive_candidates(
    html: &mut String,
    report: &ScanReport,
    filters: &crate::archive_candidates::ModifiedTimeFilter,
) {
    let files = crate::archive_candidates::filter_files(report, filters);
    html.push_str("<section id=\"archive-candidates\"><h2>归档候选文件</h2><p class=\"muted\">按文件最后修改时间筛选并导出候选清单。此功能只读扫描，不会移动或删除文件；日期格式为 YYYY-MM-DD，也可输入相对天数 Nd。</p>");
    html.push_str("<form method=\"get\" action=\"/\" class=\"controls\"><label for=\"archive-after\">修改时间从</label><input id=\"archive-after\" name=\"after\" type=\"text\" value=\"");
    if let Some(after) = &filters.after_value {
        html.push_str(&escape(after));
    }
    html.push_str("\" placeholder=\"YYYY-MM-DD 或 Nd\"><label for=\"archive-before\">到</label><input id=\"archive-before\" name=\"before\" type=\"text\" value=\"");
    if let Some(before) = &filters.before_value {
        html.push_str(&escape(before));
    }
    html.push_str("\" placeholder=\"YYYY-MM-DD 或 Nd\"><button type=\"submit\">应用筛选</button></form><p class=\"controls\"><a class=\"button\" href=\"");
    html.push_str(&escape(&archive_candidates_url("csv", filters)));
    html.push_str("\">下载当前结果 CSV</a><a class=\"button\" href=\"");
    html.push_str(&escape(&archive_candidates_url("md", filters)));
    html.push_str("\">下载当前结果 Markdown</a></p>");
    if files.is_empty() {
        html.push_str("<p class=\"muted\">当前条件下没有候选文件。</p>");
    }
    html.push_str(
        "<table><thead><tr><th>路径</th><th>大小</th><th>最后修改时间</th></tr></thead><tbody>",
    );
    for file in files {
        html.push_str(&format!(
            "<tr><td class=\"path\">{}</td><td>{}（{} 字节）</td><td>{}</td></tr>",
            escape(&file.path.display().to_string()),
            human_bytes(file.size),
            file.size,
            escape(&file_age::format_modified(file.modified))
        ));
    }
    html.push_str("</tbody></table></section>");
}

fn selected_paths_from_form(body: &[u8]) -> Vec<std::path::PathBuf> {
    let Ok(body) = std::str::from_utf8(body) else {
        return Vec::new();
    };
    body.split('&')
        .filter_map(|field| {
            let (name, value) = field.split_once('=')?;
            (name == "path")
                .then(|| percent_decode_path(value))
                .flatten()
        })
        .collect()
}

fn percent_encode_path(path: &Path) -> String {
    let mut encoded = String::new();
    for byte in path.display().to_string().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn percent_encode_component(value: &str) -> String {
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

#[cfg(target_os = "windows")]
fn open_directory(path: &Path) -> io::Result<()> {
    Command::new("explorer.exe").arg(path).spawn().map(|_| ())
}

#[cfg(target_os = "macos")]
fn open_directory(path: &Path) -> io::Result<()> {
    Command::new("open").arg(path).spawn().map(|_| ())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_directory(path: &Path) -> io::Result<()> {
    Command::new("xdg-open").arg(path).spawn().map(|_| ())
}

struct PageOptions<'a> {
    notice: Option<&'a str>,
    named_snapshots: &'a [NamedSnapshot],
    selected_old: Option<&'a str>,
    selected_new: Option<&'a str>,
    selected_change_dir: Option<&'a Path>,
    growth_description: Option<&'a str>,
    directory_snapshots: Option<(&'a Snapshot, &'a Snapshot)>,
    growth_filters: &'a GrowthFilters,
    archive_filters: &'a crate::archive_candidates::ModifiedTimeFilter,
    type_filters: &'a FileTypeFilters,
    age_filters: &'a FileAgeFilters,
    age_now: SystemTime,
}

struct GrowthRenderOptions<'a> {
    description: &'a str,
    csv_url: &'a str,
    json_url: &'a str,
    filters: &'a GrowthFilters,
    selected_old: Option<&'a str>,
    selected_new: Option<&'a str>,
    selected_change_dir: Option<&'a Path>,
    directory_snapshots: Option<(&'a Snapshot, &'a Snapshot)>,
}

fn directory_usage_options(
    query: &std::collections::HashMap<String, String>,
) -> Result<(usize, crate::directory_usage::SortBy, Option<usize>), String> {
    let depth = query
        .get("depth")
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "目录层级必须是非负整数。".to_owned())
        })
        .transpose()?
        .unwrap_or(3);
    let sort = match query.get("sort").map(String::as_str).unwrap_or("size") {
        "size" => crate::directory_usage::SortBy::Size,
        "path" => crate::directory_usage::SortBy::Path,
        _ => return Err("目录排序方式只能是 size 或 path。".to_owned()),
    };
    let limit = query_param(query, "limit", "top")
        .or_else(|| query.get("n").map(String::as_str))
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "目录排行上限必须是非负整数。".to_owned())
        })
        .transpose()?;
    Ok((depth, sort, limit))
}

fn directory_usage_rows(
    report: &ScanReport,
    depth: usize,
    sort: crate::directory_usage::SortBy,
    limit: Option<usize>,
) -> Vec<crate::directory_usage::DirectoryUsage> {
    match limit {
        Some(limit) => crate::directory_usage::rank(report, limit),
        None => crate::directory_usage::summarize(report, depth, sort),
    }
}

fn render_directory_usage_page(
    root: &Path,
    report: &ScanReport,
    rows: &[crate::directory_usage::DirectoryUsage],
    depth: usize,
    sort: crate::directory_usage::SortBy,
    limit: Option<usize>,
) -> String {
    let (size_selected, path_selected) = match sort {
        crate::directory_usage::SortBy::Size => (" selected", ""),
        crate::directory_usage::SortBy::Path => ("", " selected"),
    };
    let sort_label = match limit {
        Some(_) => {
            "全局排行按累计占用从大到小排序，同大小目录按路径排序；清空上限后将应用所选层级排序"
        }
        None => match sort {
            crate::directory_usage::SortBy::Size => "同级目录按大小从大到小排序",
            crate::directory_usage::SortBy::Path => "同级目录按路径排序",
        },
    };
    let limit_query = limit
        .map(|value| format!("&limit={value}"))
        .unwrap_or_default();
    let csv_url = format!(
        "/directory-usage.csv?depth={depth}&sort={}{}",
        directory_usage_sort_key(sort),
        limit_query
    );
    let markdown_url = format!(
        "/directory-usage.md?depth={depth}&sort={}{}",
        directory_usage_sort_key(sort),
        limit_query
    );
    let limit_value = limit.map(|value| value.to_string()).unwrap_or_default();
    let mut html = String::from(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>目录占用层级报告 - Spacehound</title><style>
*{box-sizing:border-box}body{margin:0;background:#f3f5f7;color:#202a33;font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif}header{background:#172b3a;color:#fff;padding:24px max(24px,calc((100% - 1100px)/2))}header h1{margin:0 0 5px;font-size:25px}header p{margin:0;color:#c8d6df;overflow-wrap:anywhere}main{max-width:1100px;margin:22px auto;padding:0 20px}section{background:#fff;border:1px solid #dce2e7;border-radius:9px;padding:16px;margin-bottom:16px}h2{font-size:19px;margin:0 0 12px}.muted{color:#687782}.file,.path{font-family:ui-monospace,monospace;font-size:13px;overflow-wrap:anywhere}.controls{display:flex;flex-wrap:wrap;gap:9px;align-items:center;margin:10px 0}input[type=number],select{padding:9px;border:1px solid #bac5ce;border-radius:6px;max-width:100%;background:#fff}button,.button{border:0;border-radius:6px;padding:8px 11px;background:#176b87;color:#fff;font:inherit;font-size:13px;font-weight:650;cursor:pointer}.button{display:inline-block;text-decoration:none;font-size:15px;padding:10px 15px}.usage-rankings{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px;margin:14px 0}.usage-ranking{min-width:0;margin:0;padding:12px}.usage-ranking h2{font-size:17px}.usage-ranking table{width:100%;border-collapse:collapse}.usage-ranking th,.usage-ranking td{padding:6px 4px;border-bottom:1px solid #e6eaed;text-align:left;vertical-align:top}.usage-ranking td:last-child,.usage-ranking th:last-child{text-align:right;white-space:nowrap}.usage-ranking .path{overflow-wrap:anywhere}.usage-tree{margin-top:12px}.usage-node{border-top:1px solid #e6eaed;padding:6px 0 6px 12px}.usage-node>summary,.usage-node-row{display:grid;grid-template-columns:minmax(160px,1fr) minmax(0,2fr) auto auto;gap:12px;align-items:baseline;padding:6px;cursor:pointer}.usage-node-row{cursor:default}.usage-node>summary:hover{background:#f5f8fa}.usage-name{font-weight:650;overflow-wrap:anywhere}.usage-stats{white-space:nowrap;color:#596a76;font-size:13px}.usage-children{margin-left:8px;border-left:2px solid #ccdade}.back{color:#176b87}@media(max-width:700px){main{padding:0 12px}.usage-rankings{grid-template-columns:minmax(0,1fr)}.usage-node>summary,.usage-node-row{grid-template-columns:minmax(0,1fr);gap:2px}.usage-stats{white-space:normal}}
</style></head><body><header><h1>目录占用层级报告</h1><p>来自本次实时扫描；父目录统计包含子目录占用，请勿将父子目录行相加。</p></header><main>"#,
    );
    html.push_str(&format!(
        "<p><a class=\"back\" href=\"/\">返回工作台</a></p><section><h2>扫描范围</h2><p class=\"path\">{}</p><p class=\"muted\">本次扫描 {} 个文件，总占用 {}（{} 字节）；{}</p>",
        escape(&report.root.display().to_string()),
        report.files.len(),
        human_bytes(report.total_bytes),
        report.total_bytes,
        sort_label
    ));
    html.push_str(
        "<form method=\"get\" action=\"/directory-usage\" class=\"controls\"><label for=\"directory-usage-depth\">显示层级</label><select id=\"directory-usage-depth\" name=\"depth\">",
    );
    for option_depth in [1, 2, 3, 4, 5, 8, 12] {
        let selected = if depth == option_depth {
            " selected"
        } else {
            ""
        };
        html.push_str(&format!(
            "<option value=\"{option_depth}\"{selected}>{option_depth} 层</option>"
        ));
    }
    if depth > 12 {
        html.push_str(&format!(
            "<option value=\"{depth}\" selected>{depth} 层</option>"
        ));
    }
    html.push_str(&format!(
        "</select><label for=\"directory-usage-sort\">同级目录排序</label><select id=\"directory-usage-sort\" name=\"sort\"><option value=\"size\"{size_selected}>占用大小</option><option value=\"path\"{path_selected}>路径</option></select><label for=\"directory-usage-limit\">最多排行</label><input id=\"directory-usage-limit\" name=\"limit\" type=\"number\" min=\"0\" step=\"1\" value=\"{}\" style=\"width:100px\"><button type=\"submit\">应用</button><a class=\"button\" href=\"{}\">下载 CSV</a><a class=\"button\" href=\"{}\">下载 Markdown</a></form>",
        escape(&limit_value),
        escape(&csv_url),
        escape(&markdown_url)
    ));
    render_usage_rankings(&mut html, report);
    html.push_str("<div id=\"directory-usage-tree\" class=\"usage-tree\">");

    if report.files.is_empty() {
        if report.directories.len() <= 1 {
            html.push_str("<p class=\"muted\">扫描目录为空：没有扫描到文件或子目录。</p>");
        } else {
            html.push_str("<p class=\"muted\">扫描目录中没有扫描到文件，排行可能包含空目录。</p>");
        }
    }

    if let Some(limit) = limit {
        if limit == 0 {
            html.push_str(
                "<p class=\"muted\">显示上限为 0（limit=0），没有符合条件的目录占用结果。</p>",
            );
        } else if rows.is_empty() {
            html.push_str("<p class=\"muted\">没有符合条件的目录占用结果。</p>");
        } else {
            html.push_str("<table><thead><tr><th>排行</th><th>目录路径</th><th>文件数</th><th>累计占用</th></tr></thead><tbody>");
            for (index, row) in rows.iter().enumerate() {
                html.push_str(&format!(
                    "<tr><td>{}</td><td class=\"path\">{}</td><td>{}</td><td>{}（{} 字节）</td></tr>",
                    index + 1,
                    escape(&row.path.display().to_string()),
                    row.files,
                    human_bytes(row.bytes),
                    row.bytes
                ));
            }
            html.push_str("</tbody></table>");
        }
    } else {
        if let Some(root_row) = rows.iter().find(|row| row.path == root) {
            render_directory_usage_node(&mut html, root_row, rows, true);
        } else {
            html.push_str("<p class=\"muted\">没有符合条件的目录占用结果。</p>");
        }
    }
    html.push_str("</div></section></main></body></html>");
    html
}

fn render_usage_rankings(html: &mut String, report: &ScanReport) {
    let directories = crate::directory_usage::rank(report, 10);
    let files = crate::directory_usage::rank_files(report, 10);
    html.push_str("<div class=\"usage-rankings\"><section class=\"usage-ranking\"><h2>目录占用排行（前 10）</h2><p class=\"muted\">按累计逻辑占用排序；父子目录不可相加。</p><p class=\"controls\"><a class=\"button\" href=\"/directory-usage.csv?limit=10\">下载 CSV</a><a class=\"button\" href=\"/directory-usage.md?limit=10\">下载 Markdown</a></p>");
    if directories.is_empty() {
        html.push_str("<p class=\"muted\">没有可显示的目录。</p>");
    } else {
        html.push_str(
            "<table><thead><tr><th>排行</th><th>目录路径</th><th>累计占用</th></tr></thead><tbody>",
        );
        for (index, directory) in directories.iter().enumerate() {
            html.push_str(&format!(
                "<tr><td>{}</td><td class=\"path\">{}</td><td>{}（{} 字节）</td></tr>",
                index + 1,
                escape(&directory.path.display().to_string()),
                human_bytes(directory.bytes),
                directory.bytes
            ));
        }
        html.push_str("</tbody></table>");
    }
    html.push_str("</section><section class=\"usage-ranking\"><h2>最大文件排行（前 10）</h2><p class=\"muted\">按逻辑文件大小排序；清单仅供人工审核，不会删除文件。</p>");
    if files.is_empty() {
        html.push_str("<p class=\"muted\">没有可显示的文件。</p>");
    } else {
        html.push_str("<form method=\"post\" action=\"/large-files.csv\" class=\"controls\">");
        for file in &files {
            html.push_str(&format!(
                "<input type=\"hidden\" name=\"path\" value=\"{}\">",
                escape(&percent_encode_path(&file.path))
            ));
        }
        html.push_str("<button type=\"submit\">下载 CSV 清理清单</button></form><form method=\"post\" action=\"/large-files.md\" class=\"controls\">");
        for file in &files {
            html.push_str(&format!(
                "<input type=\"hidden\" name=\"path\" value=\"{}\">",
                escape(&percent_encode_path(&file.path))
            ));
        }
        html.push_str("<button type=\"submit\">下载 Markdown 清理清单</button></form><table><thead><tr><th>排行</th><th>文件路径</th><th>大小</th></tr></thead><tbody>");
        for (index, file) in files.iter().enumerate() {
            html.push_str(&format!(
                "<tr><td>{}</td><td class=\"path\">{}</td><td>{}（{} 字节）</td></tr>",
                index + 1,
                escape(&file.path.display().to_string()),
                human_bytes(file.size),
                file.size
            ));
        }
        html.push_str("</tbody></table>");
    }
    html.push_str("</section></div>");
}

fn directory_usage_sort_key(sort: crate::directory_usage::SortBy) -> &'static str {
    match sort {
        crate::directory_usage::SortBy::Size => "size",
        crate::directory_usage::SortBy::Path => "path",
    }
}

fn render_directory_usage_node(
    html: &mut String,
    row: &crate::directory_usage::DirectoryUsage,
    rows: &[crate::directory_usage::DirectoryUsage],
    is_root: bool,
) {
    let path = row.path.display().to_string();
    let label = row
        .path
        .file_name()
        .unwrap_or(row.path.as_os_str())
        .to_string_lossy();
    let has_children = rows.iter().any(|candidate| {
        candidate.depth == row.depth.saturating_add(1)
            && candidate.path.parent() == Some(row.path.as_path())
    });
    let class = if is_root {
        "usage-node usage-root"
    } else {
        "usage-node"
    };
    if has_children {
        let open = if is_root { " open" } else { "" };
        html.push_str(&format!(
            "<details class=\"{class}\"{open}><summary><span class=\"usage-name\">{}</span><span class=\"path\">{}</span><span class=\"usage-stats\">{} 个文件</span><span class=\"usage-stats\">{}（{} 字节）</span></summary><div class=\"usage-children\">",
            escape(&label),
            escape(&path),
            row.files,
            human_bytes(row.bytes),
            row.bytes
        ));
        for child in rows.iter().filter(|candidate| {
            candidate.depth == row.depth.saturating_add(1)
                && candidate.path.parent() == Some(row.path.as_path())
        }) {
            render_directory_usage_node(html, child, rows, false);
        }
        html.push_str("</div></details>");
    } else {
        html.push_str(&format!(
            "<div class=\"{class} usage-node-row\"><span class=\"usage-name\">{}</span><span class=\"path\">{}</span><span class=\"usage-stats\">{} 个文件</span><span class=\"usage-stats\">{}（{} 字节）</span></div>",
            escape(&label),
            escape(&path),
            row.files,
            human_bytes(row.bytes),
            row.bytes
        ));
    }
}

fn render_page(
    root: &Path,
    report: &ScanReport,
    growth: Option<&GrowthReport>,
    options: PageOptions<'_>,
) -> String {
    let filtered_growth = growth.map(|growth| filter_growth(growth, options.growth_filters));
    let mut html = String::from(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Spacehound 磁盘空间工作台</title><style>
*{box-sizing:border-box}body{margin:0;background:#f3f5f7;color:#202a33;font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif}header{background:#172b3a;color:#fff;padding:24px max(24px,calc((100% - 1100px)/2))}header h1{margin:0 0 5px;font-size:25px}header p{margin:0;color:#c8d6df;overflow-wrap:anywhere}main{max-width:1100px;margin:22px auto;padding:0 20px}.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:12px}.card,section{background:#fff;border:1px solid #dce2e7;border-radius:9px;padding:16px;margin-bottom:16px}.card strong{display:block;font-size:21px}.card span,.muted{color:#687782}.card span{font-size:13px}h2{font-size:19px;margin:0 0 12px}h3{font-size:16px;margin:0}input[type=search],input[type=number],select{padding:9px;border:1px solid #bac5ce;border-radius:6px;max-width:100%;background:#fff}button,.button{border:0;border-radius:6px;padding:8px 11px;background:#176b87;color:#fff;font:inherit;font-size:13px;font-weight:650;cursor:pointer}.button{display:inline-block;text-decoration:none;font-size:15px;padding:10px 15px}table{width:100%;border-collapse:collapse;margin-top:12px}th,td{text-align:left;padding:9px;border-bottom:1px solid #e6eaed;vertical-align:top}th{font-size:13px;color:#596a76}td.path{overflow-wrap:anywhere;font-family:ui-monospace,monospace;font-size:13px}details{padding:7px 0 7px 14px}summary{cursor:pointer;overflow-wrap:anywhere}.tree ul{list-style:none;padding-left:15px;margin:4px 0}.tree li{padding:3px 0;overflow-wrap:anywhere}.file{font-family:ui-monospace,monospace;font-size:13px}.controls{display:flex;flex-wrap:wrap;gap:9px;align-items:center;margin:10px 0}.group{border-top:1px solid #e6eaed;padding:12px 0}.group[hidden],tr[hidden]{display:none}.group summary{display:flex;gap:12px;align-items:baseline;flex-wrap:wrap}.group-file{display:flex;gap:8px;align-items:flex-start;padding:7px 0;overflow-wrap:anywhere}.group-file .path{min-width:0;flex:1;overflow-wrap:anywhere}.type-category{border-top:1px solid #e6eaed;padding:12px 0}.type-category>summary{display:flex;gap:12px;align-items:baseline;flex-wrap:wrap}.type-extension{margin-left:8px;border-left:2px solid #e6eaed}.type-file-table td.path{min-width:220px}.large-table-wrap{overflow-x:auto}.large-table{min-width:720px}.large-select{width:18px;height:18px}.copy-notice{min-height:1.5em;color:#28613b}.warning{color:#7c4922;font-size:13px}@media(max-width:650px){main{padding:0 12px}}
</style></head><body><header><h1>Spacehound 磁盘空间工作台</h1><p>检查目录占用、浏览内容相同的文件并下载人工清理清单。本工具只读扫描，不会移动或删除文件。</p></header><main>"#,
    );
    let style = r#"<style>
#folder-treemap .treemap-level{margin-top:8px}
#folder-treemap .treemap-controls{display:flex;gap:9px;align-items:center;margin:8px 0}
#folder-treemap .treemap-list{display:flex;gap:6px;overflow-x:auto;list-style:none;padding:6px 0;margin:0}
#folder-treemap .treemap-entry{flex:var(--weight) 1 0%;min-width:9rem;overflow:hidden;border:1px solid #cbd8de;border-radius:7px;background:#edf5f7;padding:8px}
#folder-treemap .treemap-root{display:flex;gap:12px;align-items:baseline;flex-wrap:wrap;background:#f5f8fa}
#folder-treemap .treemap-directory{padding:0}
#folder-treemap .treemap-directory>summary{display:flex;justify-content:space-between;gap:8px;align-items:baseline;flex-wrap:wrap;padding:5px;overflow-wrap:anywhere}
#folder-treemap .treemap-directory .treemap-directory{margin:6px 0 0 4px;border-left:2px solid #ccdade;padding-left:7px}
#folder-treemap .treemap-name{font-weight:650;overflow-wrap:anywhere}
#folder-treemap .treemap-size{display:block;color:#687782;font-size:13px;white-space:nowrap}
#folder-treemap .treemap-file-card{display:flex;flex-direction:column;gap:5px;min-height:74px}
#folder-treemap .treemap-actions{margin-top:auto;padding-top:5px}
#folder-treemap .treemap-sort{background:transparent;color:#176b87;padding:3px 7px}
#folder-treemap .open-location{font-size:13px;white-space:nowrap}
.snapshot-meta-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(260px,1fr));gap:10px;margin:12px 0}
.snapshot-meta-card{border:1px solid #dce2e7;border-radius:7px;padding:12px;min-width:0}
.snapshot-meta-card h3{margin-bottom:8px;overflow-wrap:anywhere}
.snapshot-meta-card dl{display:grid;grid-template-columns:max-content minmax(0,1fr);gap:4px 10px;margin:0;font-size:13px}
.snapshot-meta-card dt{color:#687782}
.snapshot-meta-card dd{margin:0;overflow-wrap:anywhere}
</style>"#;
    let head_end = html.find("</head>").expect("网页模板包含 head 元素");
    html.insert_str(head_end, style);
    if let Some(notice) = options.notice {
        html.push_str(&format!("<p class=\"warning\">{}</p>", escape(notice)));
    }
    html.push_str(
        "<nav class=\"controls\" aria-label=\"空间分析工具\"><a class=\"button\" href=\"/directory-usage\">查看目录占用层级报告</a><label for=\"full-report-group\">完整报告文件顺序</label><select id=\"full-report-group\"><option value=\"directory\">按目录</option><option value=\"extension\">按扩展名</option><option value=\"size\">按文件大小</option></select><label for=\"full-report-format\">格式</label><select id=\"full-report-format\"><option value=\"json\">JSON</option><option value=\"csv\">CSV</option></select><a id=\"full-report-export\" class=\"button\" href=\"/report.json?group_by=directory\">下载完整报告 JSON</a></nav>",
    );
    render_snapshot_selector(
        &mut html,
        &report.root,
        options.named_snapshots,
        options.selected_old,
        options.selected_new,
        options.growth_filters,
    );
    html.push_str("<div class=\"cards\">");
    let (duplicate_bytes, reclaimable_bytes) = duplicate_totals(report);
    html.push_str(&format!(
        "<div class=\"card\"><strong>{}</strong><span>扫描文件</span></div><div class=\"card\"><strong>{}</strong><span>目录总占用</span></div><div class=\"card\"><strong>{}</strong><span>目录数量</span></div><div class=\"card\"><strong>{}</strong><span>重复组</span></div><div class=\"card\"><strong>{}</strong><span>重复文件占用</span></div><div class=\"card\"><strong>{}</strong><span>可释放空间</span></div>",
        report.files.len(),
        human_bytes(report.total_bytes),
        report.directories.len(),
        report.duplicate_groups.len(),
        human_bytes(duplicate_bytes),
        human_bytes(reclaimable_bytes)
    ));
    html.push_str("</div>");

    if !report.incomplete_directories.is_empty() {
        html.push_str("<section class=\"warning\"><h2>本次扫描未完整读取的位置</h2><p>这些目录无法完整读取，比较结果不会仅因文件未出现就标记其消失。</p><ul>");
        for directory in &report.incomplete_directories {
            html.push_str(&format!(
                "<li class=\"file\">{}</li>",
                escape(&directory.display().to_string())
            ));
        }
        html.push_str("</ul></section>");
    }

    render_folder_treemap(&mut html, root, report);
    render_file_age(&mut html, report, options.age_filters, options.age_now);
    render_archive_candidates(&mut html, report, options.archive_filters);

    if let Some(growth) = filtered_growth.as_ref() {
        let description = options
            .growth_description
            .unwrap_or("与已保存快照比较；目录路径可点击并展开本次扫描中的对应位置。");
        let csv_url = changes_export_url(
            "csv",
            options.selected_old,
            options.selected_new,
            options.growth_filters,
        );
        let json_url = changes_export_url(
            "json",
            options.selected_old,
            options.selected_new,
            options.growth_filters,
        );
        render_growth(
            &mut html,
            growth,
            report,
            GrowthRenderOptions {
                description,
                csv_url: &csv_url,
                json_url: &json_url,
                filters: options.growth_filters,
                selected_old: options.selected_old,
                selected_new: options.selected_new,
                selected_change_dir: options.selected_change_dir,
                directory_snapshots: options.directory_snapshots,
            },
        );
    }

    let large_files = filter_files(
        report,
        &Filters {
            min_size: 0,
            directory: None,
            file_type: None,
        },
    );
    let file_types = large_files
        .iter()
        .map(|file| file_type(&file.path))
        .collect::<std::collections::BTreeSet<_>>();
    html.push_str("<section id=\"large-files\"><h2>大文件筛选</h2><p class=\"muted\">扫描范围：<span class=\"path\">");
    html.push_str(&escape(&report.root.display().to_string()));
    html.push_str("</span>。默认按文件大小从大到小排序并展示前 10 项匹配结果，也可按目录排序或调整显示上限。文件大小是逻辑长度；实际占用是文件系统报告的分配空间，可能因稀疏文件、压缩及分配单位而不同，也不等同于删除后可释放的空间。平台未提供实际占用数据时显示“不可用”，排序时置于末尾；实际占用模式下，最小值为 0 时仍会显示，设置大于 0 的最小值后无法判定的文件会被排除。筛选后勾选候选项，可导出 CSV 或 Markdown 清理清单供你核对；两种清单均保留完整路径和逻辑文件大小（字节），与筛选依据无关。导出不会删除文件。</p><div class=\"controls\"><label for=\"large-size-mode\">大小依据</label><select id=\"large-size-mode\"><option value=\"logical\">文件大小（逻辑）</option><option value=\"allocated\">实际占用</option></select><label id=\"large-min-size-label\" for=\"large-min-size\">最小文件大小</label><input id=\"large-min-size\" type=\"number\" min=\"0\" step=\"1\" value=\"0\" style=\"width:130px\"><span class=\"muted\">字节</span><label for=\"large-sort\">排序方式</label><select id=\"large-sort\"><option value=\"size\">大小（从大到小）</option><option value=\"directory\">目录（按目录和路径）</option></select><label for=\"large-limit\">最多显示</label><input id=\"large-limit\" type=\"number\" min=\"0\" step=\"1\" value=\"10\" style=\"width:90px\"><span class=\"muted\">项（0 项表示不显示）</span><label for=\"large-directory\">目录筛选</label><input id=\"large-directory\" type=\"search\" placeholder=\"输入目录名或路径\"><label for=\"large-type\">文件类型</label><select id=\"large-type\"><option value=\"\">全部类型</option>");
    for kind in file_types {
        html.push_str(&format!(
            "<option value=\"{}\">{}</option>",
            escape(&kind),
            escape(&kind)
        ));
    }
    html.push_str("</select><label for=\"large-filter\">路径筛选</label><input id=\"large-filter\" type=\"search\" placeholder=\"输入文件名或完整路径\"></div><div class=\"controls\"><button id=\"large-select-visible\" type=\"button\">勾选筛选结果</button><button id=\"large-clear-selected\" type=\"button\">清除勾选</button><button id=\"large-export-visible\" type=\"button\">导出当前显示 CSV</button><button id=\"large-export\" type=\"button\">导出所选 CSV 清单</button><button id=\"large-export-markdown\" type=\"button\">导出所选 Markdown 清单</button><span id=\"large-result-count\" class=\"muted\" aria-live=\"polite\"></span></div><p id=\"large-selection-notice\" class=\"copy-notice\" aria-live=\"polite\"></p><div class=\"large-table-wrap\"><table class=\"large-table\"><thead><tr><th>选择</th><th>文件</th><th id=\"large-size-header\">文件大小（逻辑）</th><th>类型</th><th>完整路径</th></tr></thead><tbody>");
    for (order, file) in large_files.iter().enumerate() {
        let path = file.path.display().to_string();
        let directory = file
            .path
            .parent()
            .unwrap_or(&report.root)
            .display()
            .to_string();
        let kind = file_type(&file.path);
        let allocated_size = file
            .allocated_size
            .map(|size| size.to_string())
            .unwrap_or_default();
        let allocated_display = file
            .allocated_size
            .map(|size| format!("{}（{} 字节）", human_bytes(size), size))
            .unwrap_or_else(|| "不可用".to_owned());
        html.push_str(&format!(
            "<tr class=\"large-row\" data-order=\"{}\" data-search=\"{}\" data-directory=\"{}\" data-logical-size=\"{}\" data-allocated-size=\"{}\" data-type=\"{}\"><td><input class=\"large-select\" type=\"checkbox\" aria-label=\"选择此文件\" value=\"{}\"></td><td class=\"file\">{}</td><td class=\"large-size-value\" data-logical-display=\"{}（{} 字节）\" data-allocated-display=\"{}\">{}（{} 字节）</td><td>{}</td><td class=\"path\">{}<br><a href=\"/hardlinks?path={}\">查看硬链接</a></td></tr>",
            order,
            escape(&path.to_lowercase()),
            escape(&directory.to_lowercase()),
            file.size,
            allocated_size,
            escape(&kind),
            escape(&path),
            escape(file.path.file_name().unwrap_or_default().to_string_lossy().as_ref()),
            human_bytes(file.size),
            file.size,
            allocated_display,
            human_bytes(file.size),
            file.size,
            escape(&kind),
            escape(&path),
            percent_encode_component(&path)
        ));
    }
    if large_files.is_empty() {
        html.push_str("<tr><td colspan=\"5\" class=\"muted\">没有可显示的文件。</td></tr>");
    }
    html.push_str("</tbody></table></div></section>");

    html.push_str(&format!(
        "<section id=\"duplicate-groups\"><h2>重复文件</h2><p class=\"muted\">扫描范围：<span class=\"file\">{}</span>，递归扫描普通文件，不跟随目录内的符号链接（根路径若为符号链接则先解析目标）。按文件大小预筛选，再以内容哈希确认。文件大小为逻辑长度；可释放空间按逻辑大小、保留一份副本并排除已识别的硬链接重复路径估算，不等同实际物理磁盘块回收量。</p>",
        escape(&report.root.display().to_string())
    ));
    html.push_str("<div class=\"controls\"><a id=\"duplicate-export\" class=\"button\" href=\"/duplicates.csv\">下载重复文件 CSV</a><a id=\"duplicate-markdown-export\" class=\"button\" href=\"/duplicates.md\">下载重复文件 Markdown</a><label for=\"dupe-sort\">排序依据</label><select id=\"dupe-sort\"><option value=\"reclaimable\">可释放空间</option><option value=\"occupied\">重复文件占用</option></select><button id=\"dupe-sort-direction\" type=\"button\" data-order=\"desc\">从多到少 ↓</button><label for=\"dupe-filter\">路径筛选</label><input id=\"dupe-filter\" type=\"search\" placeholder=\"输入文件名或路径\"><label for=\"min-size\">最小文件大小</label><input id=\"min-size\" type=\"number\" min=\"0\" value=\"0\" style=\"width:130px\"><span class=\"muted\">字节</span></div><p class=\"copy-notice\" aria-live=\"polite\"></p>");
    let duplicate_groups = crate::duplicate_files::ordered_groups(report);
    if duplicate_groups.is_empty() {
        html.push_str("<p class=\"muted\">没有发现内容相同的重复文件。</p>");
    } else {
        for (index, group) in duplicate_groups.into_iter().enumerate() {
            render_duplicate_group(&mut html, index, group);
        }
    }
    html.push_str("</section>");
    let type_files = filter_type_files(report, options.type_filters);
    render_extension_usage(&mut html, report, options.type_filters, &type_files);
    render_file_types(&mut html, report, &type_files);
    html.push_str("<p class=\"muted\">扫描根目录：<span class=\"file\">");
    html.push_str(&escape(&root.display().to_string()));
    html.push_str("</span></p></main><script>");
    html.push_str(
        r#"const fullReportFormat=document.getElementById('full-report-format');
const fullReportGroup=document.getElementById('full-report-group');
const fullReportExport=document.getElementById('full-report-export');
const updateFullReportExport=()=>{
const format=fullReportFormat.value;
fullReportExport.href=`/report.${format}?group_by=${encodeURIComponent(fullReportGroup.value)}`;
fullReportExport.textContent=`下载完整报告 ${format.toUpperCase()}`;
};
fullReportFormat.addEventListener('change',updateFullReportExport);
fullReportGroup.addEventListener('change',updateFullReportExport);
function bindFilter(queryId,sizeId,selector){
const query=document.getElementById(queryId);
const minimum=document.getElementById(sizeId);
const directory=selector==='.large-row'?document.getElementById('large-directory'):null;
const type=selector==='.large-row'?document.getElementById('large-type'):null;
const sizeMode=selector==='.large-row'?document.getElementById('large-size-mode'):null;
const sort=selector==='.large-row'?document.getElementById('large-sort'):null;
const limit=selector==='.large-row'?document.getElementById('large-limit'):null;
const rows=()=>[...document.querySelectorAll(selector)];
let matchingCount=0;
const updateCount=()=>{
if(selector!=='.large-row')return;
const all=rows();
const visible=all.filter(item=>!item.hidden).length;
const selected=all.filter(item=>item.querySelector('.large-select').checked).length;
document.getElementById('large-result-count').textContent=`显示 ${visible} 项，共 ${matchingCount} 项匹配；已勾选 ${selected} 项`;
};
const apply=()=>{
const term=query.value.toLowerCase();
const minText=minimum.value.trim();
const minSize=/^\d+$/.test(minText)?BigInt(minText):0n;
const directoryTerm=directory?.value.trim().toLowerCase()||'';
const wantedType=type?.value||'';
const all=rows();
const matches=all.filter(item=>{
const directoryMatches=!directoryTerm||item.dataset.directory.includes(directoryTerm);
const sizeTooSmall=sizeMode
?(()=>{const size=item.dataset[sizeMode.value==='allocated'?'allocatedSize':'logicalSize'];return size===''?minSize>0n:BigInt(size)<minSize;})()
:Number(item.dataset.size)<Number(minimum.value||0);
return item.dataset.search.includes(term)&&!sizeTooSmall&&directoryMatches&&(!wantedType||item.dataset.type===wantedType);
});
if(selector==='.large-row'){
const key=sizeMode.value==='allocated'?'allocatedSize':'logicalSize';
const compare=(left,right)=>{
if(sort.value==='directory'){
const directoryOrder=left.dataset.directory.localeCompare(right.dataset.directory);
if(directoryOrder)return directoryOrder;
const pathOrder=left.dataset.search.localeCompare(right.dataset.search);
if(pathOrder)return pathOrder;
}else{
const leftSize=left.dataset[key];
const rightSize=right.dataset[key];
if(!leftSize&&!rightSize)return Number(left.dataset.order)-Number(right.dataset.order);
if(!leftSize)return 1;
if(!rightSize)return -1;
const leftValue=BigInt(leftSize);
const rightValue=BigInt(rightSize);
if(leftValue!==rightValue)return leftValue>rightValue?-1:1;
}
return Number(left.dataset.order)-Number(right.dataset.order);
};
matches.sort(compare);
matchingCount=matches.length;
const limitText=limit.value.trim();
const displayLimit=/^\d+$/.test(limitText)
?Number(BigInt(limitText)>BigInt(matches.length)?BigInt(matches.length):BigInt(limitText))
:Math.min(10,matches.length);
const displayed=new Set(matches.slice(0,displayLimit));
const ordered=[...all].sort(compare);
ordered.forEach(item=>item.hidden=!displayed.has(item));
if(ordered.length)ordered[0].parentElement.append(...ordered);
}else{
const matched=new Set(matches);
all.forEach(item=>item.hidden=!matched.has(item));
}
updateCount();
};
query.addEventListener('input',apply);
minimum.addEventListener('input',apply);
directory?.addEventListener('input',apply);
type?.addEventListener('change',apply);
sizeMode?.addEventListener('change',apply);
sort?.addEventListener('change',apply);
limit?.addEventListener('input',apply);
apply();
}
bindFilter('large-filter','large-min-size','.large-row');
bindFilter('dupe-filter','min-size','.group');
const largeSizeMode=document.getElementById('large-size-mode');
const updateLargeSizeMode=()=>{
const allocated=largeSizeMode.value==='allocated';
document.getElementById('large-size-header').textContent=allocated?'实际占用':'文件大小（逻辑）';
document.getElementById('large-min-size-label').textContent=allocated?'最小实际占用':'最小文件大小';
document.querySelectorAll('.large-size-value').forEach(cell=>{
cell.textContent=allocated?cell.dataset.allocatedDisplay:cell.dataset.logicalDisplay;
});
document.getElementById('large-filter').dispatchEvent(new Event('input'));
};
largeSizeMode.addEventListener('change',updateLargeSizeMode);
const duplicateSort=document.getElementById('dupe-sort');
const duplicateSortDirection=document.getElementById('dupe-sort-direction');
const sortDuplicateGroups=()=>{
const key=duplicateSort.value==='occupied'?'occupied':'reclaimable';
const direction=duplicateSortDirection.dataset.order;
const groups=[...document.querySelectorAll('.group')];
groups.sort((left,right)=>{
const leftValue=BigInt(left.dataset[key]);
const rightValue=BigInt(right.dataset[key]);
if(leftValue!==rightValue)return direction==='desc'?(leftValue>rightValue?-1:1):(leftValue<rightValue?-1:1);
return left.dataset.path.localeCompare(right.dataset.path);
});
const parent=groups[0]?.parentElement;
if(!parent)return;
groups.forEach((group,index)=>{
group.querySelector('.group-number').textContent=`重复组 ${index+1}`;
parent.append(group);
});
};
duplicateSort.addEventListener('change',sortDuplicateGroups);
duplicateSortDirection.addEventListener('click',()=>{
const direction=duplicateSortDirection.dataset.order==='desc'?'asc':'desc';
duplicateSortDirection.dataset.order=direction;
duplicateSortDirection.textContent=direction==='desc'?'从多到少 ↓':'从少到多 ↑';
sortDuplicateGroups();
});
const duplicateExport=document.getElementById('duplicate-export');
const duplicateMarkdownExport=document.getElementById('duplicate-markdown-export');
const updateDuplicateExport=()=>{
const parameters=new URLSearchParams();
const path= document.getElementById('dupe-filter').value;
const minimum=document.getElementById('min-size').value.trim();
if(path)parameters.set('path',path);
if(/^\d+$/.test(minimum)){
try{
const value=BigInt(minimum);
if(value>0n&&value<=18446744073709551615n)parameters.set('min_size',value.toString());
}catch{}
}
if(duplicateSort.value==='occupied')parameters.set('sort','occupied');
if(duplicateSortDirection.dataset.order==='asc')parameters.set('order','asc');
const query=parameters.toString();
duplicateExport.href=query?`/duplicates.csv?${query}`:'/duplicates.csv';
duplicateMarkdownExport.href=query?`/duplicates.md?${query}`:'/duplicates.md';
};
document.getElementById('dupe-filter').addEventListener('input',updateDuplicateExport);
document.getElementById('min-size').addEventListener('input',updateDuplicateExport);
duplicateSort.addEventListener('change',updateDuplicateExport);
duplicateSortDirection.addEventListener('click',updateDuplicateExport);
updateDuplicateExport();
document.getElementById('large-select-visible').addEventListener('click',()=>{
document.querySelectorAll('.large-row:not([hidden]) .large-select').forEach(checkbox=>checkbox.checked=true);
document.getElementById('large-selection-notice').textContent='已勾选当前筛选结果。';
document.getElementById('large-filter').dispatchEvent(new Event('input'));
});
document.getElementById('large-clear-selected').addEventListener('click',()=>{
document.querySelectorAll('.large-select:checked').forEach(checkbox=>checkbox.checked=false);
document.getElementById('large-selection-notice').textContent='已清除所有勾选。';
document.getElementById('large-filter').dispatchEvent(new Event('input'));
});
document.querySelectorAll('.large-select').forEach(checkbox=>checkbox.addEventListener('change',()=>{
document.getElementById('large-filter').dispatchEvent(new Event('input'));
}));
const exportLargePaths=async(format,paths,emptyMessage)=>{
const notice=document.getElementById('large-selection-notice');
if(!paths.length){notice.textContent=emptyMessage;return;}
const form=new URLSearchParams();
paths.forEach(path=>form.append('path',path));
try{
const response=await fetch(`/large-files.${format}`,{method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded;charset=UTF-8'},body:form});
if(!response.ok)throw new Error('导出失败');
const url=URL.createObjectURL(await response.blob());
const link=document.createElement('a');
link.href=url;
link.download=`spacehound-large-files.${format}`;
link.click();
setTimeout(()=>URL.revokeObjectURL(url),1000);
notice.textContent=`已导出 ${paths.length} 项 ${format==='md'?'Markdown':'CSV'} 清理清单；文件未被删除。`;
}catch{
notice.textContent='清单导出失败，请重试。';
}
};
const exportLargeFiles=async(format)=>{
const selected=[...document.querySelectorAll('.large-select:checked')].map(checkbox=>checkbox.value);
await exportLargePaths(format,selected,'请先勾选要列入清单的文件。');
};
document.getElementById('large-export-visible').addEventListener('click',()=>{
const visible=[...document.querySelectorAll('.large-row:not([hidden]) .large-select')].map(checkbox=>checkbox.value);
exportLargePaths('csv',visible,'当前没有显示的文件可导出。');
});
document.getElementById('large-export').addEventListener('click',()=>exportLargeFiles('csv'));
document.getElementById('large-export-markdown').addEventListener('click',()=>exportLargeFiles('md'));
document.addEventListener('click',async event=>{
const location=event.target.closest('.location-link');
if(location){
const target=document.getElementById(location.dataset.target);
if(target){
event.preventDefault();
for(let detail=target.closest('details');detail;detail=detail.parentElement?.closest('details'))detail.open=true;
history.replaceState(null,'','#'+target.id);
target.scrollIntoView({behavior:'smooth',block:'center'});
}
return;
}
const treeSort=event.target.closest('.treemap-sort');
if(treeSort){
const list=treeSort.closest('.treemap-level')?.querySelector(':scope > .treemap-list');
if(!list)return;
const direction=list.dataset.order==='desc'?'asc':'desc';
list.dataset.order=direction;
const entries=[...list.children];
entries.sort((left,right)=>{
const leftSize=BigInt(left.dataset.size);
const rightSize=BigInt(right.dataset.size);
if(leftSize!==rightSize)return direction==='desc'?(leftSize>rightSize?-1:1):(leftSize<rightSize?-1:1);
return left.dataset.path.localeCompare(right.dataset.path);
});
list.append(...entries);
treeSort.textContent=direction==='desc'?'按大小排序 ↓':'按大小排序 ↑';
return;
}
const tableSort=event.target.closest('.sort-by-size');
if(tableSort){
const table=tableSort.closest('table');
const body=table?.tBodies[0];
if(!body)return;
const direction=table.dataset.order==='desc'?'asc':'desc';
table.dataset.order=direction;
const rows=[...body.rows];
rows.sort((left,right)=>direction==='desc'?Number(right.dataset.size)-Number(left.dataset.size):Number(left.dataset.size)-Number(right.dataset.size));
body.append(...rows);
tableSort.textContent=direction==='desc'?'按大小排序 ↓':'按大小排序 ↑';
return;
}
const deltaSort=event.target.closest('.sort-by-delta');
if(deltaSort){
const table=deltaSort.closest('table');
const body=table?.tBodies[0];
if(!body)return;
const direction=table.dataset.order==='desc'?'asc':'desc';
table.dataset.order=direction;
const rows=[...body.rows];
const byMagnitude=table.classList.contains('file-change-table');
rows.sort((left,right)=>{
const leftDelta=BigInt(left.dataset.delta);
const rightDelta=BigInt(right.dataset.delta);
const leftValue=byMagnitude&&leftDelta<0n?-leftDelta:leftDelta;
const rightValue=byMagnitude&&rightDelta<0n?-rightDelta:rightDelta;
if(leftValue!==rightValue)return direction==='desc'?(leftValue>rightValue?-1:1):(leftValue<rightValue?-1:1);
return left.cells[left.cells.length-1].textContent.localeCompare(right.cells[right.cells.length-1].textContent);
});
body.append(...rows);
deltaSort.textContent=direction==='desc'?'变化字节 ↓':'变化字节 ↑';
return;
}
const button=event.target.closest('[data-copy-path]');
if(!button)return;
const notice=document.querySelector('.copy-notice');
try{
await navigator.clipboard.writeText(button.dataset.copyPath);
notice.textContent='路径已复制。';
}catch{
notice.textContent='复制失败，请手动选择并复制路径。';
}
});"#,
    );
    html.push_str("</script></body></html>");
    html
}

fn duplicate_totals(report: &ScanReport) -> (u64, u64) {
    report
        .duplicate_groups
        .iter()
        .fold((0, 0), |(duplicate_bytes, reclaimable_bytes), group| {
            (
                duplicate_bytes.saturating_add(group.duplicate_bytes),
                reclaimable_bytes.saturating_add(group.reclaimable_bytes),
            )
        })
}

fn render_file_age(
    html: &mut String,
    report: &ScanReport,
    filters: &FileAgeFilters,
    now: SystemTime,
) {
    let mut distribution_filters = filters.clone();
    distribution_filters.bucket = None;
    let distribution_files = file_age::filter_files(report, &distribution_filters, now);
    let groups = file_age::distribution(&distribution_files, now);
    let files = file_age::filter_files(report, filters, now);
    html.push_str("<section id=\"file-age\"><h2>文件年龄分布</h2><p class=\"muted\">按文件最后修改时间统计（不是创建时间）。日期范围包含起止日期；目录、大小和日期筛选会应用于分布及文件列表。</p>");
    html.push_str("<form method=\"get\" action=\"/\" class=\"controls\"><label for=\"age-min-size\">最小大小</label><input id=\"age-min-size\" name=\"age_min_size\" type=\"number\" min=\"0\" value=\"");
    html.push_str(&filters.min_size.to_string());
    html.push_str("\"><span class=\"muted\">字节</span><label for=\"age-directory\">目录</label><input id=\"age-directory\" name=\"age_directory\" type=\"search\" value=\"");
    if let Some(directory) = &filters.directory {
        html.push_str(&escape(&directory.to_string_lossy()));
    }
    html.push_str("\" placeholder=\"目录路径\"><label for=\"age-after\">修改日期从</label><input id=\"age-after\" name=\"age_after\" type=\"date\" value=\"");
    if let Some(date) = filters.modified_after {
        html.push_str(&file_age::format_modified(date)[..10]);
    }
    html.push_str("\"><label for=\"age-before\">到</label><input id=\"age-before\" name=\"age_before\" type=\"date\" value=\"");
    if let Some(date) = filters.modified_before {
        html.push_str(&file_age::format_modified(date)[..10]);
    }
    html.push_str(
        "\"><label for=\"age-sort\">排序</label><select id=\"age-sort\" name=\"age_sort\">",
    );
    for (key, label, selected) in [
        ("size", "大小从大到小", filters.sort == FileAgeSort::Size),
        (
            "modified",
            "最后修改时间从新到旧",
            filters.sort == FileAgeSort::Modified,
        ),
    ] {
        html.push_str(&format!(
            "<option value=\"{key}\"{}>{label}</option>",
            if selected { " selected" } else { "" }
        ));
    }
    html.push_str("</select>");
    if let Some(bucket) = filters.bucket {
        html.push_str(&format!(
            "<input type=\"hidden\" name=\"age_bucket\" value=\"{}\">",
            bucket.key()
        ));
    }
    html.push_str("<button type=\"submit\">应用筛选</button></form>");
    html.push_str("<p class=\"controls\"><a class=\"button\" href=\"");
    html.push_str(&escape(&file_age_csv_url(filters)));
    html.push_str("\">下载当前结果 CSV</a>");
    if filters.bucket.is_some() {
        html.push_str("<a href=\"");
        html.push_str(&escape(&file_age_url(filters, None)));
        html.push_str("\">返回全部分组</a>");
    }
    html.push_str("</p><table><thead><tr><th>最后修改时间</th><th>文件数</th><th>合计大小</th><th>查看</th></tr></thead><tbody>");
    for group in groups {
        let url = file_age_url(filters, Some(group.bucket));
        html.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}（{} 字节）</td><td><a href=\"{}\">查看此分组</a></td></tr>",
            group.bucket.label(),
            group.files,
            human_bytes(group.bytes),
            group.bytes,
            escape(&url)
        ));
    }
    html.push_str("</tbody></table>");
    if let Some(bucket) = filters.bucket {
        html.push_str(&format!(
            "<h3>{}：{} 个文件</h3>",
            bucket.label(),
            files.len()
        ));
        if files.is_empty() {
            html.push_str("<p class=\"muted\">此分组没有符合条件的文件。</p>");
        } else {
            html.push_str("<div class=\"large-table-wrap\"><table class=\"large-table\"><thead><tr><th>路径</th><th>大小</th><th>最后修改时间</th></tr></thead><tbody>");
            for file in files {
                html.push_str(&format!(
                    "<tr><td class=\"path\">{}</td><td>{}（{} 字节）</td><td>{}</td></tr>",
                    escape(&file.path.display().to_string()),
                    human_bytes(file.size),
                    file.size,
                    file_age::format_modified(file.modified)
                ));
            }
            html.push_str("</tbody></table></div>");
        }
    }
    html.push_str("</section>");
}

fn render_folder_treemap(html: &mut String, root: &Path, report: &ScanReport) {
    let tree = folder_treemap::build(report);
    let root_id = directory_anchor(&tree.root.path, report);
    let root_path = tree.root.path.display().to_string();
    html.push_str("<section id=\"folder-treemap\"><h2>目录空间树状图</h2><p class=\"muted\">按大小查看本次扫描结果。展开目录可继续查看其中的文件和子目录，点击“打开位置”可在文件管理器中查看。</p>");
    html.push_str(&format!(
        "<div class=\"treemap-root treemap-entry\" id=\"{}\" data-size=\"{}\" data-path=\"{}\"><strong>{}</strong><span class=\"treemap-size\">{}（{} 字节）</span><a class=\"open-location\" href=\"/open?path={}\">打开扫描根目录</a></div>",
        root_id,
        tree.root.size,
        escape(&root_path),
        escape(&root_path),
        human_bytes(tree.root.size),
        tree.root.size,
        percent_encode_path(root)
    ));
    if tree.root.children.is_empty() {
        html.push_str("<p class=\"muted\">该目录下没有扫描到文件或子目录。</p>");
    } else {
        render_treemap_level(html, &tree.root.children, report);
    }
    html.push_str("</section>");
}

fn render_treemap_level(html: &mut String, entries: &[TreemapEntry], report: &ScanReport) {
    html.push_str("<div class=\"treemap-level\"><div class=\"treemap-controls\"><span class=\"muted\">同级项目</span><button class=\"treemap-sort\" type=\"button\">按大小排序 ↓</button></div><ul class=\"treemap-list\" data-order=\"desc\">");
    for entry in entries {
        render_treemap_entry(html, entry, report);
    }
    html.push_str("</ul></div>");
}

fn render_treemap_entry(html: &mut String, entry: &TreemapEntry, report: &ScanReport) {
    let path = entry.path.display().to_string();
    let label = entry
        .path
        .file_name()
        .unwrap_or(entry.path.as_os_str())
        .to_string_lossy();
    let weight = entry.size.max(1);
    html.push_str(&format!(
        "<li class=\"treemap-entry\" data-size=\"{}\" data-path=\"{}\" style=\"--weight:{}\">",
        entry.size,
        escape(&path),
        weight
    ));
    match entry.kind {
        EntryKind::Directory => {
            let id = directory_anchor(&entry.path, report);
            html.push_str(&format!(
                "<details class=\"treemap-directory\" id=\"{}\"><summary><span class=\"treemap-name\">{}</span><span class=\"treemap-size\">{}（{} 字节）</span></summary><div class=\"treemap-actions\"><a class=\"open-location\" href=\"/open?path={}\">打开目录位置</a></div>",
                id,
                escape(&label),
                human_bytes(entry.size),
                entry.size,
                percent_encode_path(&entry.path)
            ));
            if entry.children.is_empty() {
                html.push_str("<p class=\"muted\">该目录下没有扫描到文件或子目录。</p>");
            } else {
                render_treemap_level(html, &entry.children, report);
            }
            html.push_str("</details>");
        }
        EntryKind::File => html.push_str(&format!(
            "<div class=\"treemap-file-card\"><span class=\"treemap-name file\">{}</span><span class=\"treemap-size\">{}（{} 字节）</span><div class=\"treemap-actions\"><a class=\"open-location\" href=\"/open?path={}\">打开所在目录</a></div></div>",
            escape(&label),
            human_bytes(entry.size),
            entry.size,
            percent_encode_path(&entry.path)
        )),
    }
    html.push_str("</li>");
}

fn render_extension_usage(
    html: &mut String,
    report: &ScanReport,
    filters: &FileTypeFilters,
    files: &[crate::FileEntry],
) {
    let extensions = filetype_usage::summarize_extension_files(files);
    let total_bytes = files
        .iter()
        .fold(0_u64, |total, file| total.saturating_add(file.size));
    let csv_url = file_type_csv_url("/types.csv", filters);
    let files_csv_url = file_type_csv_url("/types-files.csv", filters);
    let selected_file_type = filters.file_type.map(file_category_key).unwrap_or_default();
    let directory = filters
        .directory
        .as_deref()
        .map(|directory| directory.to_string_lossy().into_owned())
        .unwrap_or_default();
    let path_contains = filters.path_contains.as_deref().unwrap_or_default();
    html.push_str(&format!(
        "<section id=\"file-type-usage\"><h2>按扩展名占用</h2><p class=\"muted\">当前筛选结果：<span data-type-filtered-files=\"{}\">{} 个文件</span>，占用 <span data-type-filtered-bytes=\"{}\">{}（{} 字节）</span>，占全部扫描空间 {:.2}%。扩展名占比按当前筛选结果计算，按占用从大到小排序。</p><form method=\"get\" action=\"/#file-type-usage\" class=\"controls\"><label for=\"type-category\">文件类别</label><select id=\"type-category\" name=\"file_type\"><option value=\"\"{}>全部类别</option><option value=\"video\"{}>视频</option><option value=\"image\"{}>图片</option><option value=\"audio\"{}>音频</option><option value=\"archive\"{}>压缩包</option><option value=\"other\"{}>其他</option></select><label for=\"type-path\">路径片段筛选</label><input id=\"type-path\" name=\"type_path\" type=\"search\" value=\"{}\" placeholder=\"输入文件名或路径片段\"><label for=\"type-extension\">扩展名筛选</label><input id=\"type-extension\" name=\"extension\" type=\"search\" value=\"{}\" placeholder=\"例如 .mp4 或 [无扩展名]\"><label for=\"type-directory\">目录筛选</label><input id=\"type-directory\" name=\"directory\" type=\"search\" value=\"{}\" placeholder=\"输入目录路径（包含其子目录）\"><label for=\"type-min-size\">最小文件大小</label><input id=\"type-min-size\" name=\"min_size\" type=\"number\" min=\"0\" step=\"1\" value=\"{}\" style=\"width:130px\"><span class=\"muted\">字节</span><button type=\"submit\">筛选</button><a class=\"button\" href=\"{}\">下载当前结果 CSV</a><a class=\"button\" href=\"{}\">下载文件清单 CSV</a></form><table class=\"extension-usage-table\"><thead><tr><th>扩展名</th><th>文件数</th><th>占用</th><th>占筛选结果空间</th></tr></thead><tbody>",
        files.len(),
        files.len(),
        total_bytes,
        human_bytes(total_bytes),
        total_bytes,
        share(total_bytes, report.total_bytes),
        if selected_file_type.is_empty() { " selected" } else { "" },
        if selected_file_type == "video" { " selected" } else { "" },
        if selected_file_type == "image" { " selected" } else { "" },
        if selected_file_type == "audio" { " selected" } else { "" },
        if selected_file_type == "archive" { " selected" } else { "" },
        if selected_file_type == "other" { " selected" } else { "" },
        escape(path_contains),
        escape(filters.extension.as_deref().unwrap_or_default()),
        escape(&directory),
        filters.min_size,
        escape(&csv_url),
        escape(&files_csv_url)
    ));
    for extension in extensions {
        let usage = &extension.summary;
        html.push_str(&format!(
            "<tr data-type-extension=\"{}\" data-files=\"{}\" data-bytes=\"{}\" data-percent=\"{:.2}\"><td class=\"file\">{}</td><td>{}</td><td>{}（{} 字节）</td><td>{:.2}%</td></tr>",
            escape(&usage.extension),
            usage.files,
            usage.bytes,
            usage.percent,
            escape(&usage.extension),
            usage.files,
            human_bytes(usage.bytes),
            usage.bytes,
            usage.percent
        ));
    }
    if files.is_empty() {
        html.push_str("<tr><td colspan=\"4\" class=\"muted\">没有符合筛选条件的文件。</td></tr>");
    }
    html.push_str("</tbody></table></section>");
}

fn render_file_types(html: &mut String, report: &ScanReport, files: &[crate::FileEntry]) {
    html.push_str("<section><h2>文件类型占用</h2><p class=\"muted\">统计扫描到的普通文件逻辑大小；目录内符号链接不跟随，硬链接的多个路径按路径分别计入，因此结果不等同实际物理块占用。与上方扩展名清单使用相同的路径与最小大小筛选结果。点击类型可展开目录分布、占用较大的文件和扩展名明细，再次点击可收起详情并返回类型排行；目录分布按直属文件与各直属子目录互斥归类。</p>");
    let categories = filetype_usage::summarize_files(report, files);
    if categories.is_empty() {
        html.push_str("<p class=\"muted\">没有符合筛选条件的文件类型。</p>");
    }
    for category in &categories {
        render_file_type_category(html, category, report, files);
    }
    html.push_str("</section>");
}

fn render_file_type_category(
    html: &mut String,
    category: &CategoryUsage,
    report: &ScanReport,
    selected_files: &[crate::FileEntry],
) {
    let extensions = category
        .extensions
        .iter()
        .map(|stat| stat.extension.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut files = selected_files
        .iter()
        .filter(|file| extensions.contains(filetype_map::extension_for_path(&file.path).as_str()))
        .collect::<Vec<_>>();
    files.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });

    html.push_str(&format!(
        "<details class=\"type-category\" data-category=\"{}\"><summary><strong>{}</strong><span>{} 个文件</span><span>{}（{} 字节）</span><span>占筛选结果空间 {:.1}%</span></summary>",
        escape(category.category.label()),
        category.category.label(),
        category.files,
        human_bytes(category.bytes),
        category.bytes,
        category.percent
    ));
    render_type_directories(html, &category.directories, category, report);
    html.push_str("<p class=\"muted\">该类型占用最大的文件（最多显示 10 个）。</p>");
    render_type_file_table(html, &files[..files.len().min(10)], report);

    for extension in &category.extensions {
        let mut extension_files = files
            .iter()
            .copied()
            .filter(|file| filetype_map::extension_for_path(&file.path) == extension.extension)
            .collect::<Vec<_>>();
        extension_files.sort_by(|left, right| {
            right
                .size
                .cmp(&left.size)
                .then_with(|| left.path.cmp(&right.path))
        });
        html.push_str(&format!(
            "<details class=\"type-extension\"><summary><strong>{}</strong><span>{} 个文件</span><span>{}（{} 字节）</span><span>占筛选结果空间 {:.1}%</span></summary>",
            escape(&extension.extension),
            extension.files,
            human_bytes(extension.bytes),
            extension.bytes,
            extension.percent
        ));
        render_type_file_table(html, &extension_files, report);
        html.push_str("</details>");
    }
    html.push_str("</details>");
}

fn render_type_directories(
    html: &mut String,
    directories: &[DirectoryUsage],
    category: &CategoryUsage,
    report: &ScanReport,
) {
    html.push_str(&format!(
        "<div class=\"type-directory-distribution\"><h3>目录分布</h3><p class=\"muted\">直属文件与直属子目录各占一项，合计 {} 个文件、{}（{} 字节）。点击目录可在目录空间树状图中定位。</p><table class=\"type-directory-table\"><thead><tr><th>目录</th><th>文件数</th><th>占用</th><th>占该类型空间</th></tr></thead><tbody>",
        category.files,
        human_bytes(category.bytes),
        category.bytes
    ));
    for directory in directories {
        let target = directory_anchor(&directory.path, report);
        html.push_str(&format!(
            "<tr data-size=\"{}\"><td class=\"path\"><a class=\"location-link\" href=\"#{}\" data-target=\"{}\">{}</a></td><td>{}</td><td>{}（{} 字节）</td><td>{:.1}%</td></tr>",
            directory.bytes,
            target,
            target,
            escape(&directory.name),
            directory.files,
            human_bytes(directory.bytes),
            directory.bytes,
            share(directory.bytes, category.bytes)
        ));
    }
    if directories.is_empty() {
        html.push_str("<tr><td colspan=\"4\" class=\"muted\">没有可显示的目录分布。</td></tr>");
    }
    html.push_str("</tbody></table></div>");
}

fn share(bytes: u64, total_bytes: u64) -> f64 {
    if total_bytes == 0 {
        0.0
    } else {
        bytes as f64 * 100.0 / total_bytes as f64
    }
}

fn render_type_file_table(html: &mut String, files: &[&crate::FileEntry], report: &ScanReport) {
    html.push_str("<table class=\"type-file-table\" data-order=\"desc\"><thead><tr><th>文件</th><th><button class=\"sort-by-size\" type=\"button\">按大小排序 ↓</button></th><th>完整路径</th><th>操作</th></tr></thead><tbody>");
    for file in files {
        let path = file.path.display().to_string();
        let parent = file.path.parent().unwrap_or(&report.root);
        let target = directory_anchor(parent, report);
        html.push_str(&format!(
            "<tr class=\"type-file-row\" data-extension=\"{}\" data-size=\"{}\"><td class=\"file\">{}</td><td>{}（{} 字节）</td><td class=\"path\"><a class=\"location-link\" href=\"#{}\" data-target=\"{}\">{}</a></td><td><button type=\"button\" data-copy-path=\"{}\">复制路径</button></td></tr>",
            escape(&filetype_map::extension_for_path(&file.path)),
            file.size,
            escape(&file.path.file_name().unwrap_or_default().to_string_lossy()),
            human_bytes(file.size),
            file.size,
            target,
            target,
            escape(&path),
            escape(&path)
        ));
    }
    if files.is_empty() {
        html.push_str("<tr><td colspan=\"4\" class=\"muted\">没有可显示的文件。</td></tr>");
    }
    html.push_str("</tbody></table>");
}

fn render_snapshot_selector(
    html: &mut String,
    root: &Path,
    snapshots: &[NamedSnapshot],
    selected_old: Option<&str>,
    selected_new: Option<&str>,
    growth_filters: &GrowthFilters,
) {
    html.push_str(&format!(
        "<section id=\"snapshot-comparison\"><h2>快照比较</h2><p class=\"muted\">选择此扫描目录中已保存的快照，或将当前设为本次扫描，比较两个时间点的文件变化。比较仅适用于下方显示的同一扫描根目录和本工具记录的扫描范围；大小按文件逻辑长度统计，不代表实际物理磁盘块占用。快照可通过命令行的 <code>snapshot --name</code> 创建。</p><p>扫描范围：<code class=\"path\">{}</code></p>",
        escape(&root.display().to_string())
    ));
    if snapshots.is_empty() {
        html.push_str("<p class=\"muted\">尚无已保存的快照。保存一个快照后即可开始比较。</p>");
    }
    html.push_str("<form method=\"get\" action=\"/\" class=\"controls\"><label for=\"snapshot-old\">之前</label><select id=\"snapshot-old\" name=\"old\" required><option value=\"\">请选择快照</option>");
    render_snapshot_options(html, snapshots, selected_old, false);
    html.push_str("</select><label for=\"snapshot-new\">当前</label><select id=\"snapshot-new\" name=\"new\" required><option value=\"\">请选择快照</option>");
    render_snapshot_options(html, snapshots, selected_new, true);
    html.push_str(&format!(
        "</select><input type=\"hidden\" name=\"change_path\" value=\"{}\"><input type=\"hidden\" name=\"change_direction\" value=\"{}\"><button type=\"submit\">比较快照</button></form></section>",
        escape(&growth_filters.path),
        growth_filters.direction.key()
    ));
}

fn render_snapshot_options(
    html: &mut String,
    snapshots: &[NamedSnapshot],
    selected: Option<&str>,
    include_current: bool,
) {
    for snapshot in snapshots {
        html.push_str(&format!(
            "<option value=\"{}\"{}>{} · {}（UTC） · {} 个文件 · {}</option>",
            escape(&snapshot.name),
            if selected == Some(snapshot.name.as_str()) {
                " selected"
            } else {
                ""
            },
            escape(&snapshot.name),
            escape(&snapshot_capture_time(snapshot.captured_at)),
            snapshot.files,
            human_bytes(snapshot.total_bytes)
        ));
    }
    if include_current {
        html.push_str(&format!(
            "<option value=\"{}\"{}>本次扫描</option>",
            CURRENT_SCAN,
            if selected == Some(CURRENT_SCAN) {
                " selected"
            } else {
                ""
            }
        ));
    }
}

fn snapshot_capture_time(captured_at: u64) -> String {
    if captured_at == 0 {
        return "未知".to_owned();
    }

    UNIX_EPOCH
        .checked_add(Duration::from_secs(captured_at))
        .map(file_age::format_modified)
        .unwrap_or_else(|| "未知".to_owned())
}

fn snapshot_display_label(selected: Option<&str>, fallback: &str) -> String {
    match selected {
        Some(CURRENT_SCAN) => "本次扫描".to_owned(),
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => fallback.to_owned(),
    }
}

fn render_snapshot_metadata(html: &mut String, snapshot: &Snapshot, label: String) {
    let total_bytes = snapshot
        .files
        .iter()
        .map(|file| file.size)
        .fold(0_u64, u64::saturating_add);
    html.push_str(&format!(
        "<article class=\"snapshot-meta-card\"><h3>{}</h3><dl><dt>捕获时间（UTC）</dt><dd>{}</dd><dt>扫描根目录</dt><dd><code class=\"path\">{}</code></dd><dt>文件数</dt><dd>{}</dd><dt>文件总大小</dt><dd>{}（{} 字节）</dd><dt>目录数</dt><dd>{}</dd><dt>未完整扫描目录数</dt><dd>{}</dd></dl></article>",
        escape(&label),
        escape(&snapshot_capture_time(snapshot.captured_at)),
        escape(&snapshot.root.display().to_string()),
        snapshot.files.len(),
        human_bytes(total_bytes),
        total_bytes,
        snapshot.directories.len(),
        snapshot.incomplete_directories.len()
    ));
}

fn render_growth(
    html: &mut String,
    growth: &GrowthReport,
    report: &ScanReport,
    options: GrowthRenderOptions<'_>,
) {
    let directory_changes = options
        .directory_snapshots
        .map(|(previous, current)| compare_snapshot_directories(previous, current))
        .unwrap_or_default();
    let total = growth
        .directories
        .iter()
        .find(|change| change.path == growth.root);
    html.push_str(&format!(
        "<section id=\"growth-results\"><h2>增长与缩减</h2><p class=\"muted\">{}</p><p><a class=\"button\" href=\"{}\">下载变化清单 CSV</a> <a class=\"button\" href=\"{}\">下载变化清单 JSON</a></p><p class=\"muted\">目录汇总仅列出扫描根目录的直接子目录；进入“变化详情”可逐层查看直接子项。根目录总量按文件逐个计入一次，父子目录汇总不要相加。未完整读取的位置不判定为消失；“消失”仅表示当前扫描未发现该路径，不代表物理空间已释放。</p>",
        escape(options.description),
        escape(options.csv_url),
        escape(options.json_url)
    ));
    if let Some((previous, current)) = options.directory_snapshots {
        html.push_str("<h3>比较快照范围</h3><div class=\"snapshot-meta-grid\">");
        render_snapshot_metadata(
            html,
            previous,
            snapshot_display_label(options.selected_old, "之前快照"),
        );
        render_snapshot_metadata(
            html,
            current,
            snapshot_display_label(options.selected_new, "当前快照"),
        );
        html.push_str("</div>");
    }
    html.push_str("<form method=\"get\" action=\"/\" class=\"controls\">");
    if let Some(old_name) = options.selected_old {
        html.push_str(&format!(
            "<input type=\"hidden\" name=\"old\" value=\"{}\">",
            escape(old_name)
        ));
    }
    if let Some(new_name) = options.selected_new {
        html.push_str(&format!(
            "<input type=\"hidden\" name=\"new\" value=\"{}\">",
            escape(new_name)
        ));
    }
    if let Some(change_dir) = options.selected_change_dir {
        html.push_str(&format!(
            "<input type=\"hidden\" name=\"change_dir\" value=\"{}\">",
            escape(&change_dir.display().to_string())
        ));
    }
    html.push_str(&format!(
        "<label for=\"change-path\">文件路径筛选</label><input id=\"change-path\" name=\"change_path\" type=\"search\" value=\"{}\" placeholder=\"输入文件名或路径\"><label for=\"change-direction\">变化方向</label><select id=\"change-direction\" name=\"change_direction\"><option value=\"all\"{}>全部变化</option><option value=\"growth\"{}>增长</option><option value=\"shrink\"{}>缩减</option></select><button type=\"submit\">筛选变化</button></form>",
        escape(&options.filters.path),
        if options.filters.direction == GrowthDirection::All { " selected" } else { "" },
        if options.filters.direction == GrowthDirection::Growth { " selected" } else { "" },
        if options.filters.direction == GrowthDirection::Shrink { " selected" } else { "" }
    ));
    if let Some(total) = total {
        html.push_str(&format!(
            "<p><span class=\"{}\">{}</span>，当前占用 {}（{} 字节） <a href=\"{}\">与上次扫描对比</a></p>",
            if total.delta >= 0 {
                "delta-up"
            } else {
                "delta-down"
            },
            format_delta(total.delta),
            human_bytes(total.current_size),
            total.current_size,
            escape(&growth_navigation_url(
                options.selected_old,
                options.selected_new,
                options.filters,
                Some(&growth.root),
            ))
        ));
    }
    if let Some(change_dir) = options.selected_change_dir {
        render_directory_contribution_detail(
            html,
            growth,
            report,
            options.selected_old,
            options.selected_new,
            options.filters,
            change_dir,
        );
    }
    if !growth.incomplete_directories.is_empty() {
        html.push_str("<div class=\"warning\"><h3>快照比较涉及未完整扫描的位置</h3><p>这些位置至少在一份快照中未完整读取，相关缺失不作消失推断。</p><ul>");
        for directory in &growth.incomplete_directories {
            html.push_str(&format!(
                "<li class=\"file\">{}</li>",
                escape(&directory.display().to_string())
            ));
        }
        html.push_str("</ul></div>");
    }

    let mut growing: Vec<_> = directory_changes
        .iter()
        .filter(|change| {
            change.path.parent() == Some(growth.root.as_path())
                && (change.delta > 0 || change.status == "新增")
        })
        .collect();
    growing.sort_by(|left, right| {
        right
            .delta
            .cmp(&left.delta)
            .then_with(|| left.path.cmp(&right.path))
    });
    let mut shrinking: Vec<_> = directory_changes
        .iter()
        .filter(|change| {
            change.path.parent() == Some(growth.root.as_path())
                && (change.delta < 0 || change.status == "消失")
        })
        .collect();
    shrinking.sort_by(|left, right| {
        left.delta
            .cmp(&right.delta)
            .then_with(|| left.path.cmp(&right.path))
    });
    let mut unchanged: Vec<_> = directory_changes
        .iter()
        .filter(|change| {
            change.path.parent() == Some(growth.root.as_path())
                && change.delta == 0
                && change.status == "仍存在"
        })
        .collect();
    unchanged.sort_by(|left, right| left.path.cmp(&right.path));

    html.push_str("<div class=\"change-grid\"><section><h3>增长与新增目录</h3>");
    render_directory_changes(
        html,
        &growing,
        report,
        "增长或新增",
        options.selected_old,
        options.selected_new,
        options.filters,
    );
    html.push_str("</section><section><h3>缩减与消失目录</h3>");
    render_directory_changes(
        html,
        &shrinking,
        report,
        "缩减或消失",
        options.selected_old,
        options.selected_new,
        options.filters,
    );
    html.push_str("</section><section><h3>占用未变目录</h3>");
    render_directory_changes(
        html,
        &unchanged,
        report,
        "占用未变",
        options.selected_old,
        options.selected_new,
        options.filters,
    );
    html.push_str("</section></div><h3 style=\"margin-top:16px\">新增大文件</h3>");
    if growth.new_files.is_empty() {
        html.push_str("<p class=\"muted\">没有新增文件。</p>");
    } else {
        html.push_str("<table class=\"file-change-table\" data-order=\"desc\"><thead><tr><th><button class=\"sort-by-delta\" type=\"button\">变化字节 ↓</button></th><th>完整路径</th><th>当前位置</th></tr></thead><tbody>");
        for file in &growth.new_files {
            let parent = file.path.parent().unwrap_or(&growth.root);
            html.push_str(&format!(
                "<tr data-delta=\"{}\"><td>{}（{} 字节）</td><td class=\"path\">{}</td><td>",
                file.size,
                human_bytes(file.size),
                file.size,
                escape(&file.path.display().to_string())
            ));
            if report.directories.iter().any(|path| path == parent) {
                let target = directory_anchor(parent, report);
                html.push_str(&format!(
                    "<a class=\"location-link\" href=\"#{}\" data-target=\"{}\">展开目录</a>",
                    target, target
                ));
            } else {
                html.push_str("<span class=\"muted\">（当前扫描未发现该目录）</span>");
            }
            html.push_str("</td></tr>");
        }
        html.push_str("</tbody></table>");
    }

    let disappeared_files = growth
        .file_changes
        .iter()
        .filter(|change| change.previous_size.is_some() && change.current_size.is_none())
        .collect::<Vec<_>>();
    html.push_str("<h3 style=\"margin-top:16px\">相对基线消失的文件</h3>");
    render_file_changes(html, &disappeared_files, "相对基线消失的");

    let resized_files = growth
        .file_changes
        .iter()
        .filter(|change| change.previous_size.is_some() && change.current_size.is_some())
        .collect::<Vec<_>>();
    html.push_str("<h3 style=\"margin-top:16px\">大小发生变化的文件</h3>");
    render_file_changes(html, &resized_files, "大小变化");
    html.push_str("</section>");
}

fn render_file_changes(
    html: &mut String,
    changes: &[&growth_compare::FileChange],
    empty_label: &str,
) {
    if changes.is_empty() {
        html.push_str(&format!("<p class=\"muted\">没有{empty_label}文件。</p>"));
        return;
    }
    html.push_str("<table class=\"file-change-table\" data-order=\"desc\"><thead><tr><th>之前大小</th><th>当前大小</th><th><button class=\"sort-by-delta\" type=\"button\">变化字节 ↓</button></th><th>完整路径</th></tr></thead><tbody>");
    for change in changes {
        html.push_str(&format!(
            "<tr data-delta=\"{}\"><td>{}</td><td>{}</td><td class=\"{}\">{}</td><td class=\"path\">{}</td></tr>",
            change.delta,
            change
                .previous_size
                .map(|size| format!("{}（{size} 字节）", human_bytes(size)))
                .unwrap_or_else(|| "—".to_owned()),
            change
                .current_size
                .map(|size| format!("{}（{size} 字节）", human_bytes(size)))
                .unwrap_or_else(|| "—".to_owned()),
            if change.delta >= 0 {
                "delta-up"
            } else {
                "delta-down"
            },
            format_delta(change.delta),
            escape(&change.path.display().to_string())
        ));
    }
    html.push_str("</tbody></table>");
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DirectoryComparison {
    path: PathBuf,
    status: &'static str,
    previous_size: Option<u64>,
    current_size: Option<u64>,
    delta: i128,
}

fn compare_snapshot_directories(
    previous: &Snapshot,
    current: &Snapshot,
) -> Vec<DirectoryComparison> {
    let previous_sizes = snapshot_directory_sizes(previous);
    let current_sizes = snapshot_directory_sizes(current);
    let incomplete = previous
        .incomplete_directories
        .iter()
        .chain(&current.incomplete_directories)
        .cloned()
        .collect::<BTreeSet<_>>();
    previous_sizes
        .keys()
        .chain(current_sizes.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| !directory_is_affected(path, &incomplete))
        .map(|path| {
            let previous_size = previous_sizes.get(&path).copied();
            let current_size = current_sizes.get(&path).copied();
            let status = match (previous_size, current_size) {
                (None, Some(_)) => "新增",
                (Some(_), None) => "消失",
                (Some(_), Some(_)) => "仍存在",
                (None, None) => unreachable!(),
            };
            let delta =
                i128::from(current_size.unwrap_or(0)) - i128::from(previous_size.unwrap_or(0));
            DirectoryComparison {
                path,
                status,
                previous_size,
                current_size,
                delta,
            }
        })
        .collect()
}

fn snapshot_directory_sizes(snapshot: &Snapshot) -> BTreeMap<PathBuf, u64> {
    let mut sizes = snapshot
        .directories
        .iter()
        .cloned()
        .map(|path| (path, 0))
        .collect::<BTreeMap<_, _>>();
    sizes.entry(snapshot.root.clone()).or_insert(0);
    for file in &snapshot.files {
        let Some(mut directory) = file.path.parent() else {
            continue;
        };
        loop {
            if !directory.starts_with(&snapshot.root) {
                break;
            }
            let total = sizes.entry(directory.to_path_buf()).or_insert(0_u64);
            *total = total.saturating_add(file.size);
            if directory == snapshot.root {
                break;
            }
            let Some(parent) = directory.parent() else {
                break;
            };
            directory = parent;
        }
    }
    sizes
}

fn directory_is_affected(path: &Path, incomplete_directories: &BTreeSet<PathBuf>) -> bool {
    incomplete_directories
        .iter()
        .any(|incomplete| path.starts_with(incomplete) || incomplete.starts_with(path))
}

fn render_directory_changes(
    html: &mut String,
    changes: &[&DirectoryComparison],
    report: &ScanReport,
    kind: &str,
    selected_old: Option<&str>,
    selected_new: Option<&str>,
    filters: &GrowthFilters,
) {
    if changes.is_empty() {
        html.push_str(&format!("<p class=\"muted\">没有目录{kind}。</p>"));
        return;
    }
    let order = if kind == "缩减或消失" {
        "asc"
    } else {
        "desc"
    };
    let arrow = if order == "asc" { "↑" } else { "↓" };
    html.push_str(&format!(
        "<table class=\"growth-directory-table\" data-order=\"{order}\"><thead><tr><th>状态</th><th><button class=\"sort-by-delta\" type=\"button\">变化字节 {arrow}</button></th><th>之前占用</th><th>当前占用</th><th>完整路径</th></tr></thead><tbody>"
    ));
    for change in changes {
        let class = if change.delta >= 0 {
            "delta-up"
        } else {
            "delta-down"
        };
        html.push_str(&format!(
            "<tr data-delta=\"{}\"><td>{}</td><td class=\"{}\">{}</td><td>{}</td><td>{}</td><td class=\"path\">",
            change.delta,
            change.status,
            class,
            format_delta(change.delta),
            display_optional_size(change.previous_size),
            display_optional_size(change.current_size)
        ));
        let details_url =
            growth_navigation_url(selected_old, selected_new, filters, Some(&change.path));
        if report.directories.iter().any(|path| path == &change.path) {
            let target = directory_anchor(&change.path, report);
            html.push_str(&format!(
                "<a class=\"location-link\" href=\"#{}\" data-target=\"{}\">{}</a>",
                target,
                target,
                escape(&change.path.display().to_string())
            ));
        } else {
            html.push_str(&format!(
                "{} <span class=\"muted\">（当前扫描未发现）</span>",
                escape(&change.path.display().to_string())
            ));
        }
        html.push_str(&format!(
            " <a href=\"{}\">{}</a>",
            escape(&details_url),
            if change.status == "消失" {
                "历史详情"
            } else {
                "变化详情"
            }
        ));
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table>");
}

fn render_directory_contribution_detail(
    html: &mut String,
    growth: &GrowthReport,
    report: &ScanReport,
    selected_old: Option<&str>,
    selected_new: Option<&str>,
    filters: &GrowthFilters,
    directory: &Path,
) {
    let mut items = Vec::new();
    for change in &growth.directories {
        if change.path.parent() != Some(directory) {
            continue;
        }
        let (previous_size, current_size) = match change.status {
            "新增" => (None, Some(change.current_size)),
            "消失" => (Some(change.previous_size), None),
            _ => (Some(change.previous_size), Some(change.current_size)),
        };
        items.push((
            change.path.as_path(),
            "目录",
            change.status,
            previous_size,
            current_size,
            change.delta,
        ));
    }
    for change in &growth.file_changes {
        if change.path.parent() != Some(directory) {
            continue;
        }
        let status = match (change.previous_size, change.current_size) {
            (None, Some(_)) => "新增",
            (Some(_), None) => "消失",
            (Some(_), Some(_)) => "修改",
            (None, None) => continue,
        };
        items.push((
            change.path.as_path(),
            "文件",
            status,
            change.previous_size,
            change.current_size,
            change.delta,
        ));
    }
    items.sort_by(|left, right| {
        right
            .5
            .unsigned_abs()
            .cmp(&left.5.unsigned_abs())
            .then_with(|| left.0.cmp(right.0))
    });

    let back_url = growth_navigation_url(selected_old, selected_new, filters, None);
    html.push_str(&format!(
        "<details class=\"contribution-detail\" open><summary><strong>目录变化详情</strong> <span class=\"file\">{}</span></summary><p><a href=\"{}\">返回增长结果</a></p>",
        escape(&directory.display().to_string()),
        escape(&back_url)
    ));
    if items.is_empty() {
        html.push_str("<p class=\"muted\">此目录没有直接子项变化。</p></details>");
        return;
    }
    html.push_str("<table><thead><tr><th>类型</th><th>状态</th><th>之前大小</th><th>当前大小</th><th>变化</th><th>直接子项</th></tr></thead><tbody>");
    for (path, kind, status, previous_size, current_size, delta) in items {
        html.push_str(&format!(
            "<tr><td>{kind}</td><td>{status}</td><td>{}</td><td>{}</td><td class=\"{}\">{}</td><td class=\"path\">",
            display_optional_size(previous_size),
            display_optional_size(current_size),
            if delta >= 0 { "delta-up" } else { "delta-down" },
            format_delta(delta)
        ));
        if kind == "目录" {
            if report.directories.iter().any(|current| current == path) {
                let anchor = directory_anchor(path, report);
                html.push_str(&format!(
                    "<a class=\"location-link\" href=\"#{}\" data-target=\"{}\">{}</a>",
                    anchor,
                    anchor,
                    escape(&path.display().to_string())
                ));
            } else {
                html.push_str(&escape(&path.display().to_string()));
            }
            html.push_str(&format!(
                " <a href=\"{}\">展开变化</a>",
                escape(&growth_navigation_url(
                    selected_old,
                    selected_new,
                    filters,
                    Some(path),
                ))
            ));
        } else {
            html.push_str(&escape(&path.display().to_string()));
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></details>");
}

fn display_optional_size(size: Option<u64>) -> String {
    size.map(|bytes| format!("{}（{} 字节）", human_bytes(bytes), bytes))
        .unwrap_or_else(|| "—".to_owned())
}

fn directory_anchor(directory: &Path, report: &ScanReport) -> String {
    let index = report
        .directories
        .iter()
        .position(|path| path == directory)
        .unwrap_or(0);
    format!("treemap-directory-{index}")
}

fn format_delta(delta: i128) -> String {
    let magnitude = delta.unsigned_abs().min(u64::MAX as u128) as u64;
    let sign = if delta > 0 {
        "+"
    } else if delta < 0 {
        "−"
    } else {
        ""
    };
    format!("{sign}{magnitude} 字节（{sign}{}）", human_bytes(magnitude))
}

fn render_duplicate_group(html: &mut String, index: usize, group: &DuplicateGroup) {
    let search = group
        .files
        .iter()
        .map(|file| file.path.display().to_string())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let first_path = group
        .files
        .first()
        .map(|file| file.path.display().to_string())
        .unwrap_or_default();
    html.push_str(&format!(
        "<details class=\"group\" data-search=\"{}\" data-size=\"{}\" data-occupied=\"{}\" data-reclaimable=\"{}\" data-path=\"{}\"><summary><strong class=\"group-number\">重复组 {}</strong><span>{} 个路径 · 文件占用合计 {}</span><span>可释放 {}</span></summary>",
        escape(&search),
        group.size,
        group.duplicate_bytes,
        group.reclaimable_bytes,
        escape(&first_path),
        index + 1,
        group.files.len(),
        human_bytes(group.duplicate_bytes),
        human_bytes(group.reclaimable_bytes)
    ));
    for file in &group.files {
        let path = file.path.display().to_string();
        let relation = group
            .identity_for_path(&file.path)
            .map(|identity| identity.relation_label())
            .unwrap_or_else(|| "文件身份未知，无法确认硬链接关系".to_owned());
        html.push_str(&format!(
            "<div class=\"group-file\"><span class=\"file path\">{}</span><span class=\"muted\">{}</span><span class=\"muted\">{}</span><a href=\"/hardlinks?path={}\">查看硬链接关系</a><button type=\"button\" data-copy-path=\"{}\">复制路径</button></div>",
            escape(&path),
            human_bytes(file.size),
            escape(&relation),
            percent_encode_component(&path),
            escape(&path)
        ));
    }
    html.push_str("</details>");
}

fn duplicate_markdown_manifest(groups: &[&DuplicateGroup]) -> String {
    let mut markdown = String::from(
        "# Spacehound 重复文件清单\n\n文件大小为逻辑长度，可释放空间为估算值。此清单供人工核对，不会删除文件。\n\n| 重复组 | 单个文件大小（字节） | 文件数 | 文件占用合计（字节） | 可释放空间（字节） | 硬链接关系 | 文件路径 |\n| ---: | ---: | ---: | ---: | ---: | --- | --- |\n",
    );
    for (index, group) in groups.iter().enumerate() {
        for file in &group.files {
            let relation = group
                .identity_for_path(&file.path)
                .map(|identity| identity.relation_label())
                .unwrap_or_else(|| "文件身份未知，无法确认硬链接关系".to_owned());
            markdown.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                index + 1,
                group.size,
                group.files.len(),
                group.duplicate_bytes,
                group.reclaimable_bytes,
                markdown_table_cell(&relation),
                markdown_table_cell(&file.path.display().to_string())
            ));
        }
    }
    markdown
}

fn markdown_table_cell(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\r', '\n'], "<br>")
}

fn changes_json(growth: &GrowthReport) -> String {
    let mut json = format!(
        "{{\"root\":{},\"old_total_bytes\":{},\"current_total_bytes\":{},\"total_delta\":{},\"directories\":[",
        json_string(&growth.root.display().to_string()),
        growth.old_total_bytes,
        growth.current_total_bytes,
        growth.total_delta
    );
    for (index, change) in growth.directories.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"type\":{},\"path\":{},\"previous_size\":{},\"current_size\":{},\"delta\":{}}}",
            json_string(change.status),
            json_string(&change.path.display().to_string()),
            change.previous_size,
            change.current_size,
            change.delta
        ));
    }
    json.push_str("],\"file_changes\":[");
    let mut file_change_count = 0;
    for change in &growth.file_changes {
        let kind = match (change.previous_size, change.current_size) {
            (None, Some(_)) => "新增",
            (Some(_), None) => "消失",
            (Some(_), Some(_)) => "大小变化",
            (None, None) => continue,
        };
        if file_change_count > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"type\":{},\"path\":{},\"previous_size\":{},\"current_size\":{},\"delta\":{}}}",
            json_string(kind),
            json_string(&change.path.display().to_string()),
            change
                .previous_size
                .map_or_else(|| "null".to_owned(), |size| size.to_string()),
            change
                .current_size
                .map_or_else(|| "null".to_owned(), |size| size.to_string()),
            change.delta
        ));
        file_change_count += 1;
    }
    json.push_str("],\"incomplete_directories\":[");
    for (index, path) in growth.incomplete_directories.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        json.push_str(&json_string(&path.display().to_string()));
    }
    json.push_str("]}");
    json
}

fn json_string(value: &str) -> String {
    let mut encoded = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => encoded.push_str("\\\""),
            '\\' => encoded.push_str("\\\\"),
            '\u{0008}' => encoded.push_str("\\b"),
            '\u{000C}' => encoded.push_str("\\f"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            character if character.is_control() => {
                encoded.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => encoded.push(character),
        }
    }
    encoded.push('"');
    encoded
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut amount = bytes as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{amount:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::{
        changes_json, compare_snapshot_directories, escape, handle_connection, json_string,
        render_directory_changes, render_directory_contribution_detail, render_file_changes,
        render_growth, render_snapshot_selector, DirectoryComparison, GrowthDirection,
        GrowthFilters, GrowthRenderOptions,
    };
    use crate::growth_compare::{FileChange, GrowthReport};
    use crate::snapshots::{NamedSnapshot, Snapshot};
    use crate::{FileEntry, ScanReport};
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "spacehound-web-test-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn get_response(root: &Path, snapshot: &Snapshot, route: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        write!(
            client,
            "GET {route} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let (server, _) = listener.accept().unwrap();
        handle_connection(server, root, Some(snapshot)).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        response
    }

    fn entry(path: PathBuf, size: u64) -> FileEntry {
        FileEntry {
            path,
            size,
            allocated_size: None,
            modified: UNIX_EPOCH,
        }
    }

    fn snapshot(
        root: &Path,
        directories: &[PathBuf],
        files: Vec<FileEntry>,
        incomplete_directories: &[PathBuf],
    ) -> Snapshot {
        Snapshot {
            root: root.to_path_buf(),
            captured_at: 0,
            files,
            directories: directories.to_vec(),
            incomplete_directories: incomplete_directories.to_vec(),
        }
    }

    #[test]
    fn json_and_html_are_escaped() {
        assert_eq!(json_string("a,\"b\""), "\"a,\\\"b\\\"\"");
        assert_eq!(escape("<a&\"b\">"), "&lt;a&amp;&quot;b&quot;&gt;");
    }

    #[test]
    fn snapshot_selector_explains_scope_and_only_offers_current_for_new_snapshot() {
        let root = PathBuf::from("scan-root");
        let snapshots = [NamedSnapshot {
            name: "before".to_owned(),
            path: PathBuf::from("before.snapshot"),
            captured_at: 0,
            files: 1,
            total_bytes: 4,
        }];
        let filters = GrowthFilters {
            path: String::new(),
            direction: GrowthDirection::All,
        };
        let mut html = String::new();

        render_snapshot_selector(&mut html, &root, &snapshots, None, None, &filters);

        let previous_start = html.find("<select id=\"snapshot-old\"").unwrap();
        let previous_end = html[previous_start..].find("</select>").unwrap() + previous_start;
        assert!(!html[previous_start..previous_end].contains("@current"));
        let current_start = html.find("<select id=\"snapshot-new\"").unwrap();
        let current_end = html[current_start..].find("</select>").unwrap() + current_start;
        assert!(html[current_start..current_end].contains("本次扫描"));
        assert!(html.contains("同一扫描根目录"));
        assert!(html.contains("文件逻辑长度"));
    }

    #[test]
    fn comparison_page_explains_mismatched_snapshot_roots() {
        let directory = TestDirectory::new();
        let previous_root = directory.0.join("previous-root");
        let previous = snapshot(&previous_root, &[], Vec::new(), &[]);

        let response = get_response(&directory.0, &previous, "/");

        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(response.contains("扫描根目录范围不同，无法可靠比较"));
        assert!(response.contains(&previous_root.display().to_string()));
        assert!(response.contains(&directory.0.display().to_string()));
        assert!(response.contains("请确保两个快照对应同一扫描目录范围"));
    }

    #[test]
    fn growth_rendering_clarifies_incomplete_scans_and_disappeared_paths() {
        let root = PathBuf::from("scan-root");
        let growth = GrowthReport {
            root: root.clone(),
            old_total_bytes: 0,
            current_total_bytes: 0,
            total_delta: 0,
            directories: Vec::new(),
            new_files: Vec::new(),
            added_files: Vec::new(),
            removed_files: Vec::new(),
            resized_files: Vec::new(),
            file_changes: Vec::new(),
            incomplete_directories: Vec::new(),
        };
        let report = ScanReport {
            root,
            excluded_directories: Vec::new(),
            files: Vec::new(),
            directories: Vec::new(),
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::new(),
            allocated_dir_sizes: BTreeMap::new(),
            total_bytes: 0,
            type_stats: BTreeMap::new(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
        };
        let filters = GrowthFilters {
            path: String::new(),
            direction: GrowthDirection::All,
        };
        let mut html = String::new();

        render_growth(
            &mut html,
            &growth,
            &report,
            GrowthRenderOptions {
                description: "",
                csv_url: "/growth.csv",
                json_url: "/growth.json",
                filters: &filters,
                selected_old: None,
                selected_new: None,
                selected_change_dir: None,
                directory_snapshots: None,
            },
        );

        assert!(html.contains("根目录总量按文件逐个计入一次"));
        assert!(html.contains("未完整读取的位置不判定为消失"));
        assert!(html.contains("“消失”仅表示当前扫描未发现该路径，不代表物理空间已释放"));
    }

    #[test]
    fn snapshot_directory_comparison_reports_added_removed_and_unchanged_sizes() {
        let root = PathBuf::from("scan-root");
        let stable = root.join("stable");
        let removed = root.join("removed");
        let added = root.join("added");
        let empty_removed = root.join("empty-removed");
        let empty_added = root.join("empty-added");
        let previous = snapshot(
            &root,
            &[
                root.clone(),
                stable.clone(),
                removed.clone(),
                empty_removed.clone(),
            ],
            vec![
                entry(stable.join("same.txt"), 12),
                entry(removed.join("gone.txt"), 7),
            ],
            &[],
        );
        let current = snapshot(
            &root,
            &[
                root.clone(),
                stable.clone(),
                added.clone(),
                empty_added.clone(),
            ],
            vec![
                entry(stable.join("same.txt"), 12),
                entry(added.join("new.txt"), 5),
            ],
            &[],
        );

        let changes = compare_snapshot_directories(&previous, &current);
        let get_change =
            |path: &PathBuf| changes.iter().find(|change| &change.path == path).unwrap();

        assert_eq!(get_change(&stable).status, "仍存在");
        assert_eq!(get_change(&stable).previous_size, Some(12));
        assert_eq!(get_change(&stable).current_size, Some(12));
        assert_eq!(get_change(&stable).delta, 0);
        assert_eq!(get_change(&removed).status, "消失");
        assert_eq!(get_change(&removed).previous_size, Some(7));
        assert_eq!(get_change(&removed).current_size, None);
        assert_eq!(get_change(&removed).delta, -7);
        assert_eq!(get_change(&added).status, "新增");
        assert_eq!(get_change(&added).previous_size, None);
        assert_eq!(get_change(&added).current_size, Some(5));
        assert_eq!(get_change(&added).delta, 5);
        assert_eq!(get_change(&empty_removed).status, "消失");
        assert_eq!(get_change(&empty_removed).previous_size, Some(0));
        assert_eq!(get_change(&empty_added).status, "新增");
        assert_eq!(get_change(&empty_added).current_size, Some(0));
    }

    #[test]
    fn snapshot_directory_comparison_excludes_incomplete_paths_and_ancestors() {
        let root = PathBuf::from("scan-root");
        let uncertain = root.join("uncertain");
        let nested = uncertain.join("nested");
        let unaffected = root.join("unaffected");
        let previous = snapshot(
            &root,
            &[
                root.clone(),
                uncertain.clone(),
                nested.clone(),
                unaffected.clone(),
            ],
            vec![
                entry(nested.join("old.txt"), 4),
                entry(unaffected.join("same.txt"), 9),
            ],
            &[],
        );
        let current = snapshot(
            &root,
            &[
                root.clone(),
                uncertain.clone(),
                nested.clone(),
                unaffected.clone(),
            ],
            vec![
                entry(nested.join("new.txt"), 8),
                entry(unaffected.join("same.txt"), 9),
            ],
            std::slice::from_ref(&uncertain),
        );

        let changes = compare_snapshot_directories(&previous, &current);

        assert!(changes.iter().all(|change| {
            change.path != root && change.path != uncertain && change.path != nested
        }));
        assert_eq!(
            changes
                .iter()
                .find(|change| change.path == unaffected)
                .unwrap()
                .status,
            "仍存在"
        );
    }

    #[test]
    fn directory_change_links_only_directories_in_the_current_scan() {
        let root = PathBuf::from("scan-root");
        let present = root.join("present");
        let gone = root.join("gone");
        let present_change = DirectoryComparison {
            path: present.clone(),
            status: "仍存在",
            previous_size: Some(10),
            current_size: Some(10),
            delta: 0,
        };
        let gone_change = DirectoryComparison {
            path: gone.clone(),
            status: "消失",
            previous_size: Some(6),
            current_size: None,
            delta: -6,
        };
        let report = ScanReport {
            root,
            excluded_directories: Vec::new(),
            files: Vec::new(),
            directories: vec![present.clone()],
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::new(),
            allocated_dir_sizes: BTreeMap::new(),
            total_bytes: 0,
            type_stats: BTreeMap::new(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
        };
        let filters = GrowthFilters {
            path: String::new(),
            direction: GrowthDirection::All,
        };
        let mut html = String::new();

        render_directory_changes(
            &mut html,
            &[&present_change, &gone_change],
            &report,
            "缩减或消失",
            None,
            None,
            &filters,
        );

        assert!(html.contains("data-order=\"asc\""));
        assert_eq!(html.matches("class=\"location-link\"").count(), 1);
        assert!(html.contains("scan-root/gone"));
        assert!(html.contains("当前扫描未发现"));
        assert!(html.contains("之前占用"));
        assert!(html.contains("当前占用"));
        assert!(html.contains("历史详情"));
    }

    #[test]
    fn disappeared_file_is_rendered_in_html_and_json() {
        let root = PathBuf::from("scan-root");
        let file = FileChange {
            path: root.join("gone.txt"),
            previous_size: Some(12),
            current_size: None,
            delta: -12,
        };
        let growth = GrowthReport {
            root,
            old_total_bytes: 12,
            current_total_bytes: 0,
            total_delta: -12,
            directories: Vec::new(),
            new_files: Vec::new(),
            added_files: Vec::new(),
            removed_files: Vec::new(),
            resized_files: Vec::new(),
            file_changes: vec![file.clone()],
            incomplete_directories: Vec::new(),
        };
        let mut html = String::new();

        render_file_changes(&mut html, &[&file], "相对基线消失的");
        let json = changes_json(&growth);

        assert!(html.contains("scan-root/gone.txt"));
        assert!(html.contains("12 B（12 字节）"));
        assert!(html.contains("—"));
        assert!(json.contains("\"type\":\"消失\""));
        assert!(json.contains("\"previous_size\":12,\"current_size\":null"));
    }

    #[test]
    fn historical_directories_can_be_opened_one_level_at_a_time() {
        let root = PathBuf::from("scan-root");
        let gone = root.join("gone");
        let nested = gone.join("nested");
        let report = ScanReport {
            root: root.clone(),
            excluded_directories: Vec::new(),
            files: Vec::new(),
            directories: Vec::new(),
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::new(),
            allocated_dir_sizes: BTreeMap::new(),
            total_bytes: 0,
            type_stats: BTreeMap::new(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
        };
        let growth = GrowthReport {
            root,
            old_total_bytes: 9,
            current_total_bytes: 0,
            total_delta: -9,
            directories: vec![
                crate::growth_compare::DirectoryChange {
                    path: gone.clone(),
                    status: "消失",
                    previous_size: 9,
                    current_size: 0,
                    delta: -9,
                },
                crate::growth_compare::DirectoryChange {
                    path: nested.clone(),
                    status: "消失",
                    previous_size: 9,
                    current_size: 0,
                    delta: -9,
                },
            ],
            new_files: Vec::new(),
            added_files: Vec::new(),
            removed_files: Vec::new(),
            resized_files: Vec::new(),
            file_changes: vec![FileChange {
                path: nested.join("gone.txt"),
                previous_size: Some(9),
                current_size: None,
                delta: -9,
            }],
            incomplete_directories: Vec::new(),
        };
        let filters = GrowthFilters {
            path: String::new(),
            direction: GrowthDirection::All,
        };
        let mut first_level = String::new();

        render_directory_contribution_detail(
            &mut first_level,
            &growth,
            &report,
            Some("before"),
            Some("@current"),
            &filters,
            &gone,
        );

        assert!(first_level.contains("scan-root/gone/nested"));
        assert!(first_level.contains("change_dir=scan-root%2Fgone%2Fnested"));
        assert!(first_level.contains("展开变化"));

        let mut second_level = String::new();
        render_directory_contribution_detail(
            &mut second_level,
            &growth,
            &report,
            Some("before"),
            Some("@current"),
            &filters,
            &nested,
        );
        assert!(second_level.contains("scan-root/gone/nested/gone.txt"));
    }

    #[test]
    fn legacy_change_exports_reject_snapshot_root_mismatches() {
        let directory = TestDirectory::new();
        let snapshot = snapshot(&directory.0.join("different-root"), &[], Vec::new(), &[]);

        for route in ["/changes.csv", "/changes.json"] {
            let response = get_response(&directory.0, &snapshot, route);
            assert!(
                response.starts_with("HTTP/1.1 400 Bad Request"),
                "{route}: {response}"
            );
        }
    }
}
