use std::time::{Duration, SystemTime};

use crate::{file_age, FileEntry, ScanReport};

const DAY_SECONDS: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModifiedTimeFilter {
    pub after: Option<SystemTime>,
    pub before_exclusive: Option<SystemTime>,
    pub after_value: Option<String>,
    pub before_value: Option<String>,
}

pub fn parse_filter(
    after: Option<&str>,
    before: Option<&str>,
    now: SystemTime,
) -> Result<ModifiedTimeFilter, String> {
    let after_time = after
        .map(|value| parse_bound(value, now, false))
        .transpose()?;
    let before_time = before
        .map(|value| parse_bound(value, now, true))
        .transpose()?;

    if after_time
        .zip(before_time)
        .is_some_and(|(after, before)| after >= before)
    {
        return Err("修改时间范围无效：起始时间必须早于结束时间".to_owned());
    }

    Ok(ModifiedTimeFilter {
        after: after_time,
        before_exclusive: before_time,
        after_value: after.map(str::to_owned),
        before_value: before.map(str::to_owned),
    })
}

fn parse_bound(value: &str, now: SystemTime, before: bool) -> Result<SystemTime, String> {
    if let Some(date) = file_age::parse_date(value) {
        if before {
            return date
                .checked_add(Duration::from_secs(DAY_SECONDS))
                .ok_or_else(|| "结束日期超出可处理范围".to_owned());
        }
        return Ok(date);
    }

    let Some(days) = value
        .strip_suffix('d')
        .filter(|days| !days.is_empty() && days.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|days| days.parse::<u64>().ok())
    else {
        return Err(format!(
            "无效的修改时间：{value}（请使用 YYYY-MM-DD 或整数天数 Nd）"
        ));
    };

    let seconds = days
        .checked_mul(DAY_SECONDS)
        .ok_or_else(|| "相对天数超出可处理范围".to_owned())?;
    now.checked_sub(Duration::from_secs(seconds))
        .ok_or_else(|| "相对天数超出可处理范围".to_owned())
}

pub fn filter_files(report: &ScanReport, filter: &ModifiedTimeFilter) -> Vec<FileEntry> {
    let mut files: Vec<_> = report
        .files
        .iter()
        .filter(|file| filter.after.is_none_or(|after| file.modified >= after))
        .filter(|file| {
            filter
                .before_exclusive
                .is_none_or(|before| file.modified < before)
        })
        .cloned()
        .collect();
    files.sort_by(|left, right| {
        left.modified
            .cmp(&right.modified)
            .then_with(|| left.path.cmp(&right.path))
    });
    files
}

pub fn csv_manifest(files: &[FileEntry]) -> String {
    let mut csv = String::from("\u{feff}路径,大小_字节,最后修改时间\r\n");
    for file in files {
        csv.push_str(&csv_field(&file.path.to_string_lossy()));
        csv.push(',');
        csv.push_str(&file.size.to_string());
        csv.push(',');
        csv.push_str(&csv_field(&file_age::format_modified(file.modified)));
        csv.push_str("\r\n");
    }
    csv
}

pub fn markdown_manifest(files: &[FileEntry]) -> String {
    let mut markdown = String::from("| 路径 | 大小_字节 | 最后修改时间 |\n| --- | ---: | --- |\n");
    for file in files {
        markdown.push_str(&format!(
            "| {} | {} | {} |\n",
            markdown_field(&file.path.to_string_lossy()),
            file.size,
            markdown_field(&file_age::format_modified(file.modified))
        ));
    }
    markdown
}

fn csv_field(value: &str) -> String {
    if value
        .chars()
        .any(|character| matches!(character, ',' | '"' | '\r' | '\n'))
    {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn markdown_field(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\r', '\n'], "<br>")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use crate::{FileEntry, ScanReport, TypeStat};

    use super::{csv_manifest, filter_files, markdown_manifest, parse_filter};

    fn entry(path: &str, modified: SystemTime) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size: 42,
            allocated_size: None,
            modified,
        }
    }

    fn report(files: Vec<FileEntry>) -> ScanReport {
        ScanReport {
            root: PathBuf::from("/scan"),
            excluded_directories: Vec::new(),
            files,
            directories: Vec::new(),
            incomplete_directories: Vec::new(),
            dir_sizes: BTreeMap::new(),
            allocated_dir_sizes: BTreeMap::new(),
            total_bytes: 0,
            type_stats: BTreeMap::<String, TypeStat>::new(),
            largest_files: Vec::new(),
            duplicate_groups: Vec::new(),
        }
    }

    #[test]
    fn parses_calendar_and_relative_bounds_with_expected_inclusivity() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let date_filter = parse_filter(Some("2024-02-29"), Some("2024-02-29"), now).unwrap();
        let day_start = crate::file_age::parse_date("2024-02-29").unwrap();
        let day_end = day_start + Duration::from_secs(86_400);
        assert_eq!(date_filter.after, Some(day_start));
        assert_eq!(date_filter.before_exclusive, Some(day_end));

        let relative = parse_filter(Some("3d"), Some("2d"), now).unwrap();
        assert_eq!(relative.after, Some(now - Duration::from_secs(3 * 86_400)));
        assert_eq!(
            relative.before_exclusive,
            Some(now - Duration::from_secs(2 * 86_400))
        );
    }

    #[test]
    fn rejects_invalid_or_empty_ranges() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        assert!(parse_filter(Some("2024-02-30"), None, now).is_err());
        assert!(parse_filter(Some("-2d"), None, now).is_err());
        assert!(parse_filter(Some("3d"), Some("3d"), now).is_err());
        assert!(parse_filter(Some("2024-03-02"), Some("2024-03-01"), now).is_err());
    }

    #[test]
    fn filters_boundaries_and_sorts_oldest_first() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let cutoff = now - Duration::from_secs(2 * 86_400);
        let filter = parse_filter(Some("2d"), None, now).unwrap();
        let report = report(vec![
            entry("newer.txt", cutoff + Duration::from_secs(1)),
            entry("at-cutoff.txt", cutoff),
            entry("older.txt", cutoff - Duration::from_secs(1)),
        ]);

        let files = filter_files(&report, &filter);
        assert_eq!(
            files
                .iter()
                .map(|file| file.path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["at-cutoff.txt", "newer.txt"]
        );
    }

    #[test]
    fn manifests_export_chinese_columns_and_escape_paths() {
        let modified = SystemTime::UNIX_EPOCH;
        let files = [entry("dir,\"a|b\n.txt", modified)];

        assert_eq!(
            csv_manifest(&files),
            "\u{feff}路径,大小_字节,最后修改时间\r\n\"dir,\"\"a|b\n.txt\",42,1970-01-01T00:00:00Z\r\n"
        );
        assert_eq!(
            markdown_manifest(&files),
            "| 路径 | 大小_字节 | 最后修改时间 |\n| --- | ---: | --- |\n| dir,\"a\\|b<br>.txt | 42 | 1970-01-01T00:00:00Z |\n"
        );
    }
}
