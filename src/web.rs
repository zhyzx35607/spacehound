use std::collections::HashSet;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{
    growth_compare::{self, GrowthReport},
    scan,
    snapshots::{self, Snapshot},
    DuplicateGroup, ScanReport,
};

const MAX_REQUEST_BYTES: usize = 1024 * 1024;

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
    let snapshot = snapshot_path.map(snapshots::load).transpose()?;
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
    let mut content_length = 0usize;
    let mut host = String::new();
    let mut origin = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.trim().split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("host") {
                host = value.trim().to_owned();
            } else if name.eq_ignore_ascii_case("origin") {
                origin = Some(value.trim().to_owned());
            }
        }
    }
    if content_length > MAX_REQUEST_BYTES {
        return respond(
            &mut stream,
            "413 Payload Too Large",
            "请求内容过大".to_owned(),
        );
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body)?;

    let response = match (method, target.split('?').next().unwrap_or_default()) {
        ("GET", "/") => page(root, None, snapshot),
        ("POST", "/move") => {
            if origin.is_some_and(|origin| origin != format!("http://{host}")) {
                return respond(&mut stream, "403 Forbidden", "请求来源不匹配".to_owned());
            }
            let fields = parse_form(&body);
            let message = match scan(root) {
                Ok(report) => move_selected(root, &report, &fields),
                Err(error) => format!("重新扫描失败：{error}"),
            };
            page(root, Some(&message), snapshot)
        }
        _ => return respond(&mut stream, "404 Not Found", "找不到此页面".to_owned()),
    };
    respond(&mut stream, "200 OK", response)
}

fn respond(stream: &mut TcpStream, status: &str, body: String) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n{}",
        body.len(),
        body
    )
}

fn page(root: &Path, notice: Option<&str>, snapshot: Option<&Snapshot>) -> String {
    let report = match scan(root) {
        Ok(report) => report,
        Err(error) => return format!("<h1>扫描失败</h1><p>{}</p>", escape(&error.to_string())),
    };
    let growth = match snapshot {
        Some(previous) => {
            let current = Snapshot {
                root: report.root.clone(),
                files: report.files.clone(),
            };
            match growth_compare::compare(previous, &current) {
                Ok(growth) => Some(growth),
                Err(error) => {
                    return render_page(
                        root,
                        &report,
                        Some(&format!("无法比较快照：{error}")),
                        None,
                    )
                }
            }
        }
        None => None,
    };
    render_page(root, &report, notice, growth.as_ref())
}

fn render_page(
    root: &Path,
    report: &ScanReport,
    notice: Option<&str>,
    growth: Option<&GrowthReport>,
) -> String {
    let mut html = String::from(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Spacehound 磁盘空间工作台</title><style>
*{box-sizing:border-box}body{margin:0;background:#f3f5f7;color:#202a33;font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif}header{background:#172b3a;color:#fff;padding:24px max(24px,calc((100% - 1100px)/2))}header h1{margin:0 0 5px;font-size:25px}header p{margin:0;color:#c8d6df;overflow-wrap:anywhere}main{max-width:1100px;margin:22px auto;padding:0 20px}.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:12px}.card,section{background:#fff;border:1px solid #dce2e7;border-radius:9px;padding:16px;margin-bottom:16px}.card strong{display:block;font-size:21px}.card span,.muted{color:#687782}.card span{font-size:13px}h2{font-size:19px;margin:0 0 12px}h3{font-size:16px;margin:0}input[type=search],input[type=text]{padding:9px;border:1px solid #bac5ce;border-radius:6px;max-width:100%}button{border:0;border-radius:6px;padding:10px 15px;background:#176b87;color:#fff;font-weight:650;cursor:pointer}button.danger{background:#9a422e}table{width:100%;border-collapse:collapse;margin-top:12px}th,td{text-align:left;padding:9px;border-bottom:1px solid #e6eaed;vertical-align:top}th{font-size:13px;color:#596a76}td.path{overflow-wrap:anywhere;font-family:ui-monospace,monospace;font-size:13px}details{padding:7px 0 7px 14px}summary{cursor:pointer;overflow-wrap:anywhere}.tree ul{list-style:none;padding-left:15px;margin:4px 0}.tree li{padding:3px 0;overflow-wrap:anywhere}.file{font-family:ui-monospace,monospace;font-size:13px}.controls{display:flex;flex-wrap:wrap;gap:9px;align-items:center;margin:10px 0}.group{border-top:1px solid #e6eaed;padding:12px 0}.group[hidden],tr[hidden]{display:none}.group summary{display:flex;gap:12px;align-items:baseline;flex-wrap:wrap}.group-file{display:flex;gap:8px;padding:5px 0;overflow-wrap:anywhere}.group-file input{flex:none}.notice{background:#e7f4ea;border:1px solid #b9dfc2;border-radius:7px;padding:12px;margin:0 0 16px;overflow-wrap:anywhere}.actions{position:sticky;bottom:0;background:#fff;border-top:1px solid #dce2e7;padding:12px;margin:12px -16px -16px;display:flex;flex-wrap:wrap;gap:12px;align-items:center}.actions label{display:flex;gap:5px;align-items:center}.warning{color:#7c4922;font-size:13px}.location-link{color:#176b87;text-decoration:underline;text-underline-offset:2px}.change-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:14px}.change-grid section{margin:0;padding:12px}.delta-up{color:#9a422e;font-weight:700}.delta-down{color:#237449;font-weight:700}@media(max-width:650px){main{padding:0 12px}}
</style></head><body><header><h1>Spacehound 磁盘空间工作台</h1><p>检查目录占用、筛选大文件和重复文件，并在人工确认后移入废纸篓或隔离目录。</p></header><main>"#,
    );
    if let Some(message) = notice {
        html.push_str(&format!("<p class=\"notice\">{}</p>", escape(message)));
    }
    let duplicate_summary = format!(
        "{} / {}",
        report.duplicate_groups.len(),
        human_bytes(
            report
                .duplicate_groups
                .iter()
                .map(|group| group.reclaimable_bytes)
                .sum()
        )
    );
    html.push_str("<div class=\"cards\">");
    html.push_str(&format!(
        "<div class=\"card\"><strong>{}</strong><span>扫描文件</span></div><div class=\"card\"><strong>{}</strong><span>目录总占用</span></div><div class=\"card\"><strong>{}</strong><span>目录数量</span></div><div class=\"card\"><strong>{}</strong><span>重复组 / 可释放空间</span></div>",
        report.files.len(),
        human_bytes(report.total_bytes),
        report.directories.len(),
        duplicate_summary
    ));
    html.push_str("</div>");

    html.push_str("<section><h2>目录空间</h2><p class=\"muted\">选择目录可展开子目录；目录占用包含其下所有文件。</p><div class=\"tree\">");
    render_directory(&mut html, root, root, report);
    html.push_str("</div></section>");

    if let Some(growth) = growth {
        render_growth(&mut html, growth, report);
    }

    html.push_str("<section><h2>大文件排行</h2><div class=\"controls\"><label for=\"large-filter\">按路径筛选</label><input id=\"large-filter\" type=\"search\" placeholder=\"输入文件名或路径\"><label for=\"large-min-size\">最小文件大小</label><input id=\"large-min-size\" type=\"number\" min=\"0\" value=\"0\" style=\"width:130px\"><span class=\"muted\">字节</span></div><table><thead><tr><th>文件</th><th>大小</th><th>完整路径</th></tr></thead><tbody>");
    for file in &report.largest_files {
        let path = file.path.display().to_string();
        html.push_str(&format!(
            "<tr class=\"large-row\" data-search=\"{}\" data-size=\"{}\"><td class=\"path\">{}</td><td>{}</td><td class=\"path\">{}</td></tr>",
            escape(&path.to_lowercase()),
            file.size,
            escape(file.path.file_name().unwrap_or_default().to_string_lossy().as_ref()),
            human_bytes(file.size),
            escape(&path)
        ));
    }
    if report.largest_files.is_empty() {
        html.push_str("<tr><td colspan=\"3\" class=\"muted\">没有可显示的文件。</td></tr>");
    }
    html.push_str("</tbody></table></section>");

    html.push_str("<section><h2>重复文件与安全处理</h2><p class=\"muted\">按文件大小预筛选，再以内容哈希确认。默认不选中任何文件；勾选后仍需点击按钮并确认，文件才会移动。</p>");
    html.push_str("<div class=\"controls\"><label for=\"dupe-filter\">路径筛选</label><input id=\"dupe-filter\" type=\"search\" placeholder=\"输入文件名或路径\"><label for=\"min-size\">最小文件大小</label><input id=\"min-size\" type=\"number\" min=\"0\" value=\"0\" style=\"width:130px\"><span class=\"muted\">字节</span></div>");
    if report.duplicate_groups.is_empty() {
        html.push_str("<p class=\"muted\">没有发现内容相同的重复文件。</p>");
    } else {
        html.push_str("<form id=\"move-form\" method=\"post\" action=\"/move\">");
        for (index, group) in report.duplicate_groups.iter().enumerate() {
            render_duplicate_group(&mut html, index, group);
        }
        html.push_str("<div class=\"actions\"><label><input type=\"radio\" name=\"mode\" value=\"trash\" checked> 移入系统废纸篓</label><label><input type=\"radio\" name=\"mode\" value=\"quarantine\"> 移入隔离目录</label><label>隔离目录 <input type=\"text\" name=\"quarantine\" placeholder=\"例如 /tmp/spacehound-quarantine\"></label><button class=\"danger\" type=\"submit\">确认移动所选文件</button></div><p class=\"warning\">移动操作不可在此页面撤销。隔离目录需要填写完整路径；系统废纸篓受操作系统支持情况影响。</p></form>");
    }
    html.push_str("</section><section><h2>文件类型</h2><table><thead><tr><th>类型</th><th>文件数</th><th>占用</th></tr></thead><tbody>");
    for (extension, stat) in &report.type_stats {
        html.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape(extension),
            stat.files,
            human_bytes(stat.bytes)
        ));
    }
    html.push_str("</tbody></table></section><p class=\"muted\">扫描根目录：<span class=\"file\">");
    html.push_str(&escape(&root.display().to_string()));
    html.push_str("</span></p></main><script>");
    html.push_str(
        r#"document.querySelectorAll('.location-link').forEach(link=>link.addEventListener('click',event=>{event.preventDefault();const target=document.getElementById(link.dataset.target);if(!target)return;for(let node=target;node;node=node.parentElement)if(node.tagName==='DETAILS')node.open=true;history.replaceState(null,'','#'+target.id);target.scrollIntoView({behavior:'smooth',block:'center'})}));const largeFilter=document.querySelector('#large-filter');const largeMinSize=document.querySelector('#large-min-size');function filterLarge(){const q=(largeFilter?.value||'').toLowerCase();const min=Number(largeMinSize?.value||0);document.querySelectorAll('.large-row').forEach(r=>r.hidden=!r.dataset.search.includes(q)||Number(r.dataset.size)<min)}largeFilter?.addEventListener('input',filterLarge);largeMinSize?.addEventListener('input',filterLarge);const dupeFilter=document.querySelector('#dupe-filter');const minSize=document.querySelector('#min-size');function filterGroups(){const q=(dupeFilter?.value||'').toLowerCase();const min=Number(minSize?.value||0);document.querySelectorAll('.group').forEach(g=>{g.hidden=!g.dataset.search.includes(q)||Number(g.dataset.size)<min;if(g.hidden)g.querySelectorAll('input[name="files"]:checked').forEach(box=>box.checked=false)})}dupeFilter?.addEventListener('input',filterGroups);minSize?.addEventListener('input',filterGroups);document.querySelector('#move-form')?.addEventListener('submit',e=>{const count=document.querySelectorAll('input[name="files"]:checked').length;if(!count){e.preventDefault();alert('请先勾选要移动的文件。');return}const mode=document.querySelector('input[name="mode"]:checked').value;if(mode==='quarantine'&&!document.querySelector('input[name="quarantine"]').value.trim()){e.preventDefault();alert('请填写隔离目录的完整路径。');return}if(!confirm(`即将移动 ${count} 个文件。确认后文件不会被永久删除，是否继续？`))e.preventDefault()});"#,
    );
    html.push_str("</script></body></html>");
    html
}

fn render_directory(html: &mut String, directory: &Path, root: &Path, report: &ScanReport) {
    let relative = directory.strip_prefix(root).unwrap_or(directory);
    let label = if relative.as_os_str().is_empty() {
        root.display().to_string()
    } else {
        relative.display().to_string()
    };
    let size = report.dir_sizes.get(directory).copied().unwrap_or(0);
    html.push_str(&format!(
        "<details id=\"{}\"><summary>{} <span class=\"muted\">{}</span></summary><ul>",
        directory_anchor(directory, report),
        escape(&label),
        human_bytes(size)
    ));
    let mut children: Vec<_> = report
        .directories
        .iter()
        .filter(|path| path.parent() == Some(directory))
        .collect();
    children.sort();
    for child in children {
        html.push_str("<li>");
        render_directory(html, child, root, report);
        html.push_str("</li>");
    }
    let mut files: Vec<_> = report
        .files
        .iter()
        .filter(|file| file.path.parent() == Some(directory))
        .collect();
    files.sort_by(|left, right| left.path.cmp(&right.path));
    for file in files {
        html.push_str(&format!(
            "<li class=\"file\">{} <span class=\"muted\">{}</span></li>",
            escape(&file.path.file_name().unwrap_or_default().to_string_lossy()),
            human_bytes(file.size)
        ));
    }
    html.push_str("</ul></details>");
}

fn render_growth(html: &mut String, growth: &GrowthReport, report: &ScanReport) {
    let total = growth
        .directories
        .iter()
        .find(|change| change.path == growth.root);
    html.push_str("<section><h2>增长与缩减</h2><p class=\"muted\">与已保存快照比较；目录路径可点击并展开当前扫描中的对应位置。</p>");
    if let Some(total) = total {
        html.push_str(&format!(
            "<p>扫描根目录变化：<span class=\"{}\">{}</span>，当前占用 {}</p>",
            if total.delta >= 0 {
                "delta-up"
            } else {
                "delta-down"
            },
            format_delta(total.delta),
            human_bytes(total.current_size)
        ));
    }

    let mut growing: Vec<_> = growth
        .directories
        .iter()
        .filter(|change| change.delta > 0 && change.path != growth.root)
        .collect();
    growing.sort_by(|left, right| {
        right
            .delta
            .cmp(&left.delta)
            .then_with(|| left.path.cmp(&right.path))
    });
    let mut shrinking: Vec<_> = growth
        .directories
        .iter()
        .filter(|change| change.delta < 0 && change.path != growth.root)
        .collect();
    shrinking.sort_by(|left, right| {
        left.delta
            .cmp(&right.delta)
            .then_with(|| left.path.cmp(&right.path))
    });

    html.push_str("<div class=\"change-grid\"><section><h3>增长目录</h3>");
    render_directory_changes(html, &growing, report, "增长");
    html.push_str("</section><section><h3>缩减目录</h3>");
    render_directory_changes(html, &shrinking, report, "缩减");
    html.push_str("</section></div><h3 style=\"margin-top:16px\">新增大文件</h3>");
    if growth.new_files.is_empty() {
        html.push_str("<p class=\"muted\">没有新增文件。</p>");
    } else {
        html.push_str("<table><thead><tr><th>文件大小</th><th>完整路径</th><th>当前位置</th></tr></thead><tbody>");
        for file in &growth.new_files {
            let parent = file.path.parent().unwrap_or(&growth.root);
            let target = directory_anchor(parent, report);
            html.push_str(&format!(
                "<tr><td>{}</td><td class=\"path\">{}</td><td><a class=\"location-link\" href=\"#{}\" data-target=\"{}\">展开目录</a></td></tr>",
                human_bytes(file.size),
                escape(&file.path.display().to_string()),
                target,
                target
            ));
        }
        html.push_str("</tbody></table>");
    }
    html.push_str("</section>");
}

fn render_directory_changes(
    html: &mut String,
    changes: &[&crate::growth_compare::DirectoryChange],
    report: &ScanReport,
    kind: &str,
) {
    if changes.is_empty() {
        html.push_str(&format!("<p class=\"muted\">没有目录{kind}。</p>"));
        return;
    }
    html.push_str(
        "<table><thead><tr><th>变化</th><th>当前大小</th><th>完整路径</th></tr></thead><tbody>",
    );
    for change in changes {
        let class = if change.delta > 0 {
            "delta-up"
        } else {
            "delta-down"
        };
        html.push_str(&format!(
            "<tr><td class=\"{}\">{}</td><td>{}</td><td class=\"path\">",
            class,
            format_delta(change.delta),
            human_bytes(change.current_size)
        ));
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
                "{} <span class=\"muted\">（当前目录已不存在）</span>",
                escape(&change.path.display().to_string())
            ));
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table>");
}

fn directory_anchor(directory: &Path, report: &ScanReport) -> String {
    let index = report
        .directories
        .iter()
        .position(|path| path == directory)
        .unwrap_or(0);
    format!("directory-{index}")
}

fn format_delta(delta: i128) -> String {
    let magnitude = delta.unsigned_abs().min(u64::MAX as u128) as u64;
    if delta > 0 {
        format!("+{}", human_bytes(magnitude))
    } else if delta < 0 {
        format!("−{}", human_bytes(magnitude))
    } else {
        human_bytes(0)
    }
}

fn render_duplicate_group(html: &mut String, index: usize, group: &DuplicateGroup) {
    let search = group
        .files
        .iter()
        .map(|file| file.path.display().to_string())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    html.push_str(&format!(
        "<details class=\"group\" data-search=\"{}\" data-size=\"{}\"><summary><strong>重复组 {}</strong><span>{} × {} 个文件</span><span>可释放 {}</span></summary>",
        escape(&search),
        group.size,
        index + 1,
        human_bytes(group.size),
        group.files.len(),
        human_bytes(group.reclaimable_bytes)
    ));
    for file in &group.files {
        let path = file.path.display().to_string();
        html.push_str(&format!(
            "<label class=\"group-file\"><input type=\"checkbox\" name=\"files\" value=\"{}\"><span class=\"file\">{}</span></label>",
            escape(&form_encode(&path)),
            escape(&path)
        ));
    }
    html.push_str("</details>");
}

fn move_selected(root: &Path, report: &ScanReport, fields: &[(String, String)]) -> String {
    let selected: Vec<_> = fields
        .iter()
        .filter(|(name, _)| name == "files")
        .map(|(_, value)| PathBuf::from(value))
        .collect();
    if selected.is_empty() {
        return "没有选择要移动的文件。".to_owned();
    }
    let mode = fields
        .iter()
        .find(|(name, _)| name == "mode")
        .map(|(_, value)| value.as_str())
        .unwrap_or("trash");
    let quarantine = fields
        .iter()
        .find(|(name, _)| name == "quarantine")
        .map(|(_, value)| value.trim())
        .unwrap_or_default();
    if mode == "quarantine" && quarantine.is_empty() {
        return "请填写隔离目录的完整路径。".to_owned();
    }
    if mode != "trash" && mode != "quarantine" {
        return "不支持的移动方式。".to_owned();
    }

    let duplicates: HashSet<PathBuf> = report
        .duplicate_groups
        .iter()
        .flat_map(|group| group.files.iter())
        .filter_map(|file| file.path.canonicalize().ok())
        .collect();
    let quarantine_dir = if mode == "quarantine" {
        match fs::create_dir_all(quarantine).and_then(|()| Path::new(quarantine).canonicalize()) {
            Ok(path) => Some(path),
            Err(error) => return format!("无法创建或访问隔离目录：{error}"),
        }
    } else {
        None
    };

    let mut moved = 0usize;
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for submitted in selected {
        let canonical = match submitted.canonicalize() {
            Ok(path) => path,
            Err(error) => {
                errors.push(format!("{}：{error}", submitted.display()));
                continue;
            }
        };
        if !canonical.starts_with(root)
            || !duplicates.contains(&canonical)
            || !seen.insert(canonical.clone())
        {
            errors.push(format!(
                "{}：不是当前扫描目录中的重复文件",
                submitted.display()
            ));
            continue;
        }
        if !canonical.is_file() {
            errors.push(format!("{}：不是普通文件", canonical.display()));
            continue;
        }
        let result = if let Some(directory) = &quarantine_dir {
            let destination = unique_destination(directory, &canonical);
            fs::rename(&canonical, destination)
        } else {
            trash::delete(&canonical).map_err(|error| io::Error::other(error.to_string()))
        };
        match result {
            Ok(()) => moved += 1,
            Err(error) => errors.push(format!("{}：{error}", canonical.display())),
        }
    }
    if errors.is_empty() {
        format!(
            "已将 {moved} 个文件移入{}。",
            if mode == "trash" {
                "系统废纸篓"
            } else {
                "隔离目录"
            }
        )
    } else {
        format!("已移动 {moved} 个文件；{}", errors.join("；"))
    }
}

fn unique_destination(directory: &Path, source: &Path) -> PathBuf {
    let name = source.file_name().unwrap_or_default();
    let first = directory.join(name);
    if !path_is_occupied(&first) {
        return first;
    }
    for suffix in 1.. {
        let candidate = directory.join(format!("{} ({suffix})", name.to_string_lossy()));
        if !path_is_occupied(&candidate) {
            return candidate;
        }
    }
    unreachable!("有限的文件系统无法耗尽所有隔离文件名")
}

fn path_is_occupied(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn parse_form(body: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(body)
        .split('&')
        .filter_map(|field| {
            let (name, value) = field.split_once('=').unwrap_or((field, ""));
            Some((form_decode(name)?, form_decode(value)?))
        })
        .collect()
}

fn form_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let high = hex_value(bytes[index + 1])?;
                let low = hex_value(bytes[index + 2])?;
                decoded.push((high << 4) | low);
                index += 2;
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn form_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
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
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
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
    use super::{escape, form_decode, form_encode};

    #[test]
    fn form_values_round_trip_and_html_is_escaped() {
        let path = "/tmp/a file/中文<&>.txt";
        assert_eq!(form_decode(&form_encode(path)).as_deref(), Some(path));
        assert_eq!(escape("<a&\"b\">"), "&lt;a&amp;&quot;b&quot;&gt;");
    }
}
