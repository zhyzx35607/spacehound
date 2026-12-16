use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{FileEntry, ScanReport};

const DAY_SECONDS: u64 = 24 * 60 * 60;
const MONTH_DAYS: u64 = 30;
const HALF_YEAR_DAYS: u64 = 180;
const YEAR_DAYS: u64 = 365;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AgeBucket {
    WithinMonth,
    MonthToHalfYear,
    HalfYearToYear,
    OverYear,
}

impl AgeBucket {
    pub const ALL: [Self; 4] = [
        Self::WithinMonth,
        Self::MonthToHalfYear,
        Self::HalfYearToYear,
        Self::OverYear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::WithinMonth => "一个月内",
            Self::MonthToHalfYear => "1 至 6 个月",
            Self::HalfYearToYear => "6 至 12 个月",
            Self::OverYear => "一年以上",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::WithinMonth => "within_month",
            Self::MonthToHalfYear => "month_to_half_year",
            Self::HalfYearToYear => "half_year_to_year",
            Self::OverYear => "over_year",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgeGroup {
    pub bucket: AgeBucket,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileAgeFilters {
    pub min_size: u64,
    pub directory: Option<PathBuf>,
    pub modified_after: Option<SystemTime>,
    pub modified_before: Option<SystemTime>,
    pub bucket: Option<AgeBucket>,
    pub sort: FileAgeSort,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileAgeSort {
    Size,
    Modified,
}

pub fn distribution(files: &[FileEntry], now: SystemTime) -> Vec<AgeGroup> {
    let mut groups: Vec<_> = AgeBucket::ALL
        .into_iter()
        .map(|bucket| AgeGroup {
            bucket,
            files: 0,
            bytes: 0,
        })
        .collect();

    for file in files {
        let group = &mut groups[age_bucket(file.modified, now) as usize];
        group.files = group.files.saturating_add(1);
        group.bytes = group.bytes.saturating_add(file.size);
    }
    groups
}

pub fn filter_files(
    report: &ScanReport,
    filters: &FileAgeFilters,
    now: SystemTime,
) -> Vec<FileEntry> {
    let directory = filters.directory.as_ref().map(|directory| {
        let path = if directory.is_absolute() {
            directory.clone()
        } else {
            report.root.join(directory)
        };
        normalize_path(&path)
    });
    let modified_before = filters
        .modified_before
        .and_then(|date| date.checked_add(Duration::from_secs(DAY_SECONDS)));

    let mut files: Vec<_> = report
        .files
        .iter()
        .filter(|file| file.size >= filters.min_size)
        .filter(|file| {
            directory
                .as_ref()
                .is_none_or(|directory| normalize_path(&file.path).starts_with(directory))
        })
        .filter(|file| {
            filters
                .modified_after
                .is_none_or(|date| file.modified >= date)
        })
        .filter(|file| modified_before.is_none_or(|exclusive_end| file.modified < exclusive_end))
        .filter(|file| {
            filters
                .bucket
                .is_none_or(|bucket| age_bucket(file.modified, now) == bucket)
        })
        .cloned()
        .collect();

    match filters.sort {
        FileAgeSort::Size => {
            files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)))
        }
        FileAgeSort::Modified => files.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.path.cmp(&b.path))
        }),
    }
    files
}

pub fn parse_date(value: &str) -> Option<SystemTime> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return None;
    }

    let year = value[0..4].parse::<i64>().ok()?;
    let month = value[5..7].parse::<i64>().ok()?;
    let day = value[8..10].parse::<i64>().ok()?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }

    let days = days_from_civil(year, month, day);
    let seconds = days.checked_mul(i64::try_from(DAY_SECONDS).ok()?)?;
    if seconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(seconds).ok()?))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(u64::try_from(-seconds).ok()?))
    }
}

pub fn format_modified(modified: SystemTime) -> String {
    let (seconds, nanoseconds) = match modified.duration_since(UNIX_EPOCH) {
        Ok(duration) => (i128::from(duration.as_secs()), duration.subsec_nanos()),
        Err(error) => {
            let duration = error.duration();
            let seconds = -i128::from(duration.as_secs());
            if duration.subsec_nanos() == 0 {
                (seconds, 0)
            } else {
                (seconds - 1, 1_000_000_000 - duration.subsec_nanos())
            }
        }
    };
    let days = seconds.div_euclid(i128::from(DAY_SECONDS));
    let seconds_of_day = seconds.rem_euclid(i128::from(DAY_SECONDS)) as u32;
    let (year, month, day) = civil_from_days(i64::try_from(days).unwrap_or_else(|_| {
        if days.is_negative() {
            i64::MIN
        } else {
            i64::MAX
        }
    }));
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;

    if nanoseconds == 0 {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
    } else {
        let fraction = format!("{nanoseconds:09}");
        format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{}Z",
            fraction.trim_end_matches('0')
        )
    }
}

pub fn csv_manifest(files: &[FileEntry]) -> String {
    let mut csv = String::from("\u{feff}路径,大小_字节,最后修改时间\r\n");
    for file in files {
        csv.push_str(&csv_field(&file.path.to_string_lossy()));
        csv.push(',');
        csv.push_str(&file.size.to_string());
        csv.push(',');
        csv.push_str(&csv_field(&format_modified(file.modified)));
        csv.push_str("\r\n");
    }
    csv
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

fn age_bucket(modified: SystemTime, now: SystemTime) -> AgeBucket {
    let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
    if age < Duration::from_secs(MONTH_DAYS * DAY_SECONDS) {
        AgeBucket::WithinMonth
    } else if age < Duration::from_secs(HALF_YEAR_DAYS * DAY_SECONDS) {
        AgeBucket::MonthToHalfYear
    } else if age < Duration::from_secs(YEAR_DAYS * DAY_SECONDS) {
        AgeBucket::HalfYearToYear
    } else {
        AgeBucket::OverYear
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() && !normalized.has_root() {
                    normalized.push(component.as_os_str());
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_from_civil(mut year: i64, month: i64, day: i64) -> i64 {
    year -= i64::from(month <= 2);
    let era = if year >= 0 {
        year / 400
    } else {
        (year - 399) / 400
    };
    let year_of_era = year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let days = days_since_epoch + 719_468;
    let era = if days >= 0 {
        days / 146_097
    } else {
        (days - 146_096) / 146_097
    };
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{
        csv_manifest, distribution, filter_files, format_modified, parse_date, AgeBucket,
        FileAgeFilters, FileAgeSort,
    };
    use crate::{FileEntry, ScanReport, TypeStat};
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn entry(name: &str, size: u64, modified: SystemTime) -> FileEntry {
        FileEntry {
            path: PathBuf::from(name),
            size,
            allocated_size: None,
            modified,
        }
    }

    fn report(root: PathBuf, files: Vec<FileEntry>) -> ScanReport {
        ScanReport {
            root,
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
    fn distribution_includes_every_group_and_uses_exact_day_boundaries() {
        let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let files = [
            entry("new", 1, now - Duration::from_secs(29 * 86_400)),
            entry("month", 2, now - Duration::from_secs(30 * 86_400)),
            entry("half", 4, now - Duration::from_secs(180 * 86_400)),
            entry("year", 8, now - Duration::from_secs(365 * 86_400)),
        ];

        assert_eq!(
            distribution(&files, now),
            [
                super::AgeGroup {
                    bucket: AgeBucket::WithinMonth,
                    files: 1,
                    bytes: 1,
                },
                super::AgeGroup {
                    bucket: AgeBucket::MonthToHalfYear,
                    files: 1,
                    bytes: 2,
                },
                super::AgeGroup {
                    bucket: AgeBucket::HalfYearToYear,
                    files: 1,
                    bytes: 4,
                },
                super::AgeGroup {
                    bucket: AgeBucket::OverYear,
                    files: 1,
                    bytes: 8,
                },
            ]
        );
        assert_eq!(
            distribution(&[], now)
                .iter()
                .map(|group| group.files)
                .sum::<u64>(),
            0
        );
    }

    #[test]
    fn filters_by_root_relative_directory_size_dates_bucket_and_sort() {
        let root = PathBuf::from("/scan");
        let day = parse_date("2024-02-28").unwrap();
        let now = day + Duration::from_secs(400 * 86_400);
        let report = report(
            root.clone(),
            vec![
                entry("/scan/sub/b", 8, day + Duration::from_secs(86_399)),
                entry("/scan/sub/a", 8, day),
                entry("/scan/sub/c", 10, day + Duration::from_secs(86_400)),
                entry("/scan/other/d", 20, day),
            ],
        );
        let selected = filter_files(
            &report,
            &FileAgeFilters {
                min_size: 8,
                directory: Some(PathBuf::from("sub")),
                modified_after: Some(day),
                modified_before: Some(day),
                bucket: None,
                sort: FileAgeSort::Size,
            },
            now,
        );

        assert_eq!(
            selected
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [PathBuf::from("/scan/sub/a"), PathBuf::from("/scan/sub/b")]
        );
    }

    #[test]
    fn modified_sort_is_descending_with_path_tie_breaker() {
        let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let report = report(
            PathBuf::from("/scan"),
            vec![
                entry("/scan/z", 1, now),
                entry("/scan/b", 1, now - Duration::from_secs(1)),
                entry("/scan/a", 1, now - Duration::from_secs(1)),
            ],
        );
        let selected = filter_files(
            &report,
            &FileAgeFilters {
                min_size: 0,
                directory: None,
                modified_after: None,
                modified_before: None,
                bucket: Some(AgeBucket::WithinMonth),
                sort: FileAgeSort::Modified,
            },
            now,
        );
        assert_eq!(
            selected
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                PathBuf::from("/scan/z"),
                PathBuf::from("/scan/a"),
                PathBuf::from("/scan/b")
            ]
        );
    }

    #[test]
    fn parses_and_formats_utc_dates_and_csv_escapes_path() {
        let date = parse_date("2024-02-29").unwrap();
        assert_eq!(format_modified(date), "2024-02-29T00:00:00Z");
        assert!(parse_date("2023-02-29").is_none());
        assert!(parse_date("2024-2-09").is_none());

        let csv = csv_manifest(&[entry("a,\"b\n", 5, date)]);
        assert!(csv.starts_with("\u{feff}路径,大小_字节,最后修改时间\r\n"));
        assert!(csv.contains("\"a,\"\"b\n\",5,2024-02-29T00:00:00Z\r\n"));
    }
}
