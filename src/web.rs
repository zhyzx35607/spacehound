use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use crate::{scan, DuplicateGroup, ScanReport};

/// 在本机启动用于检查磁盘空间的轻量 Web 工作台。
pub fn serve(root: impl AsRef<Path>, bind: &str) -> io::Result<()> {
    let root = root.as_ref().canonicalize()?;
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "扫描路径必须是目录",
        ));
    }
    let listener = TcpListener::bind(bind)?;
    eprintln!("Spacehound 工作台已启动：http://{}", bind);
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                if let Err(error) = handle_connection(stream, &root) {
                    eprintln!("处理网页请求失败：{error}");
                }
            }
            Err(error) => eprintln!("接收网页请求失败：{error}"),
        }
    }
    Ok(())
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }

    match (method, target.split('?').next().unwrap_or_default()) {
        ("GET", "/") => respond(
            &mut stream,
            "200 OK",
            page(root),
            "text/html; charset=utf-8",
            "",
        ),
        ("GET", "/duplicates.csv") => {
            let report = scan(root)?;
            respond(
                &mut stream,
                "200 OK",
                duplicate_csv(&report),
                "text/csv; charset=utf-8",
                "Content-Disposition: attachment; filename=spacehound-duplicates.csv\r\n",
            )
        }
        _ => respond(
            &mut stream,
            "404 Not Found",
            "找不到此页面".to_owned(),
            "text/html; charset=utf-8",
            "",
        ),
    }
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

fn page(root: &Path) -> String {
    let report = match scan(root) {
        Ok(report) => report,
        Err(error) => return format!("<h1>扫描失败</h1><p>{}</p>", escape(&error.to_string())),
    };
    render_page(root, &report)
}

fn render_page(root: &Path, report: &ScanReport) -> String {
    let mut html = String::from(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Spacehound 磁盘空间工作台</title><style>
*{box-sizing:border-box}body{margin:0;background:#f3f5f7;color:#202a33;font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif}header{background:#172b3a;color:#fff;padding:24px max(24px,calc((100% - 1100px)/2))}header h1{margin:0 0 5px;font-size:25px}header p{margin:0;color:#c8d6df;overflow-wrap:anywhere}main{max-width:1100px;margin:22px auto;padding:0 20px}.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:12px}.card,section{background:#fff;border:1px solid #dce2e7;border-radius:9px;padding:16px;margin-bottom:16px}.card strong{display:block;font-size:21px}.card span,.muted{color:#687782}.card span{font-size:13px}h2{font-size:19px;margin:0 0 12px}h3{font-size:16px;margin:0}input[type=search]{padding:9px;border:1px solid #bac5ce;border-radius:6px;max-width:100%}button,.button{border:0;border-radius:6px;padding:8px 11px;background:#176b87;color:#fff;font:inherit;font-size:13px;font-weight:650;cursor:pointer}.button{display:inline-block;text-decoration:none;font-size:15px;padding:10px 15px}table{width:100%;border-collapse:collapse;margin-top:12px}th,td{text-align:left;padding:9px;border-bottom:1px solid #e6eaed;vertical-align:top}th{font-size:13px;color:#596a76}td.path{overflow-wrap:anywhere;font-family:ui-monospace,monospace;font-size:13px}details{padding:7px 0 7px 14px}summary{cursor:pointer;overflow-wrap:anywhere}.tree ul{list-style:none;padding-left:15px;margin:4px 0}.tree li{padding:3px 0;overflow-wrap:anywhere}.file{font-family:ui-monospace,monospace;font-size:13px}.controls{display:flex;flex-wrap:wrap;gap:9px;align-items:center;margin:10px 0}.group{border-top:1px solid #e6eaed;padding:12px 0}.group[hidden],tr[hidden]{display:none}.group summary{display:flex;gap:12px;align-items:baseline;flex-wrap:wrap}.group-file{display:flex;gap:8px;align-items:flex-start;padding:7px 0;overflow-wrap:anywhere}.group-file .path{min-width:0;flex:1;overflow-wrap:anywhere}.copy-notice{min-height:1.5em;color:#28613b}.warning{color:#7c4922;font-size:13px}@media(max-width:650px){th:nth-child(2),td:nth-child(2){display:none}main{padding:0 12px}}
</style></head><body><header><h1>Spacehound 磁盘空间工作台</h1><p>检查目录占用、浏览内容相同的文件并下载人工清理清单。本工具只读扫描，不会移动或删除文件。</p></header><main>"#,
    );
    html.push_str("<div class=\"cards\">");
    let duplicate_bytes = report
        .duplicate_groups
        .iter()
        .map(|group| group.duplicate_bytes)
        .sum();
    let reclaimable_bytes = report
        .duplicate_groups
        .iter()
        .map(|group| group.reclaimable_bytes)
        .sum();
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

    html.push_str("<section><h2>目录空间</h2><p class=\"muted\">选择目录可展开子目录；目录占用包含其下所有文件。</p><div class=\"tree\">");
    render_directory(&mut html, root, root, report);
    html.push_str("</div></section>");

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

    html.push_str("<section><h2>重复文件</h2><p class=\"muted\">按文件大小预筛选，再以内容哈希确认。重复占用按组内所有路径的文件大小合计；可释放空间按保留一份并排除扫描目录内的硬链接重复占用估算。</p>");
    html.push_str("<div class=\"controls\"><a class=\"button\" href=\"/duplicates.csv\">下载重复文件 CSV</a><label for=\"dupe-filter\">路径筛选</label><input id=\"dupe-filter\" type=\"search\" placeholder=\"输入文件名或路径\"><label for=\"min-size\">最小文件大小</label><input id=\"min-size\" type=\"number\" min=\"0\" value=\"0\" style=\"width:130px\"><span class=\"muted\">字节</span></div><p class=\"copy-notice\" aria-live=\"polite\"></p>");
    if report.duplicate_groups.is_empty() {
        html.push_str("<p class=\"muted\">没有发现内容相同的重复文件。</p>");
    } else {
        for (index, group) in report.duplicate_groups.iter().enumerate() {
            render_duplicate_group(&mut html, index, group);
        }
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
        r#"const largeFilter=document.querySelector('#large-filter');const largeMinSize=document.querySelector('#large-min-size');function filterLarge(){const q=(largeFilter?.value||'').toLowerCase();const min=Number(largeMinSize?.value||0);document.querySelectorAll('.large-row').forEach(r=>r.hidden=!r.dataset.search.includes(q)||Number(r.dataset.size)<min)}largeFilter?.addEventListener('input',filterLarge);largeMinSize?.addEventListener('input',filterLarge);const dupeFilter=document.querySelector('#dupe-filter');const minSize=document.querySelector('#min-size');function filterGroups(){const q=(dupeFilter?.value||'').toLowerCase();const min=Number(minSize?.value||0);document.querySelectorAll('.group').forEach(g=>g.hidden=!g.dataset.search.includes(q)||Number(g.dataset.size)<min)}dupeFilter?.addEventListener('input',filterGroups);minSize?.addEventListener('input',filterGroups);document.addEventListener('click',async event=>{const button=event.target.closest('[data-copy-path]');if(!button)return;const notice=document.querySelector('.copy-notice');try{await navigator.clipboard.writeText(button.dataset.copyPath);notice.textContent='路径已复制。'}catch{notice.textContent='复制失败，请手动选择并复制路径。'}});"#,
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
        "<details><summary>{} <span class=\"muted\">{}</span></summary><ul>",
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

fn render_duplicate_group(html: &mut String, index: usize, group: &DuplicateGroup) {
    let search = group
        .files
        .iter()
        .map(|file| file.path.display().to_string())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    html.push_str(&format!(
        "<details class=\"group\" data-search=\"{}\" data-size=\"{}\"><summary><strong>重复组 {}</strong><span>{} 个路径 · 文件占用合计 {}</span><span>可释放 {}</span></summary>",
        escape(&search),
        group.size,
        index + 1,
        group.files.len(),
        human_bytes(group.duplicate_bytes),
        human_bytes(group.reclaimable_bytes)
    ));
    for file in &group.files {
        let path = file.path.display().to_string();
        html.push_str(&format!(
            "<div class=\"group-file\"><span class=\"file path\">{}</span><span class=\"muted\">{}</span><button type=\"button\" data-copy-path=\"{}\">复制路径</button></div>",
            escape(&path),
            human_bytes(file.size),
            escape(&path)
        ));
    }
    html.push_str("</details>");
}

fn duplicate_csv(report: &ScanReport) -> String {
    let mut csv = String::from(
        "\u{feff}重复组,单个文件大小_字节,文件数,文件占用合计_字节,可释放空间_字节,文件路径\r\n",
    );
    for (index, group) in report.duplicate_groups.iter().enumerate() {
        for file in &group.files {
            csv.push_str(&format!(
                "{},{},{},{},{},{}\r\n",
                index + 1,
                group.size,
                group.files.len(),
                group.duplicate_bytes,
                group.reclaimable_bytes,
                csv_field(&file.path.display().to_string())
            ));
        }
    }
    csv
}

fn csv_field(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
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
    use super::{csv_field, escape};

    #[test]
    fn csv_escapes_quotes_and_html_is_escaped() {
        assert_eq!(csv_field("a,\"b\""), "\"a,\"\"b\"\"\"");
        assert_eq!(escape("<a&\"b\">"), "&lt;a&amp;&quot;b&quot;&gt;");
    }
}
