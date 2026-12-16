use std::time::{Duration, SystemTime};

use crate::{FileEntry, ScanReport};

const DAY_SECONDS: u64 = 24 * 60 * 60;

/// Return files at least `min_size` bytes whose modification time is strictly
/// older than `min_age_days`, ordered by allocated size from largest to smallest.
pub fn filter_files(
    report: &ScanReport,
    min_size: u64,
    min_age_days: u64,
    now: SystemTime,
) -> Vec<FileEntry> {
    let Some(cutoff) = min_age_days
        .checked_mul(DAY_SECONDS)
        .and_then(|seconds| now.checked_sub(Duration::from_secs(seconds)))
    else {
        return Vec::new();
    };

    let mut files = report
        .files
        .iter()
        .filter(|file| file.size >= min_size && file.modified < cutoff)
        .cloned()
        .collect::<Vec<_>>();
    files.sort_by(|left, right| {
        right
            .allocated_size
            .cmp(&left.allocated_size)
            .then_with(|| left.path.cmp(&right.path))
    });
    files
}

#[cfg(test)]
mod tests {
    use super::filter_files;
    use crate::{FileEntry, ScanReport, TypeStat};
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn entry(
        path: &str,
        size: u64,
        allocated_size: Option<u64>,
        modified: SystemTime,
    ) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size,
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
    fn filters_inclusive_size_and_strict_age_cutoffs_and_sorts_by_allocated_size() {
        let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let cutoff = now - Duration::from_secs(30 * 86_400);
        let report = report(vec![
            entry(
                "/scan/z-smaller-allocation",
                4096,
                Some(512),
                cutoff - Duration::from_nanos(1),
            ),
            entry(
                "/scan/too-small",
                1023,
                Some(4096),
                cutoff - Duration::from_secs(1),
            ),
            entry("/scan/at-cutoff", 2048, Some(2048), cutoff),
            entry(
                "/scan/newer",
                2048,
                Some(2048),
                cutoff + Duration::from_nanos(1),
            ),
            entry(
                "/scan/a-larger-allocation",
                1024,
                Some(1024),
                cutoff - Duration::from_secs(1),
            ),
            entry(
                "/scan/unknown-allocation",
                8192,
                None,
                cutoff - Duration::from_secs(1),
            ),
            entry(
                "/scan/future",
                4096,
                Some(4096),
                now + Duration::from_secs(1),
            ),
        ]);

        let selected = filter_files(&report, 1024, 30, now);

        assert_eq!(
            selected
                .iter()
                .map(|file| file.path.as_path())
                .collect::<Vec<_>>(),
            [
                PathBuf::from("/scan/a-larger-allocation"),
                PathBuf::from("/scan/z-smaller-allocation"),
                PathBuf::from("/scan/unknown-allocation")
            ]
        );
    }

    #[test]
    fn zero_age_uses_now_and_unrepresentable_age_does_not_panic() {
        let now = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        let report = report(vec![
            entry("/scan/old", 1, Some(1), now - Duration::from_nanos(1)),
            entry("/scan/now", 1, Some(1), now),
        ]);

        assert_eq!(filter_files(&report, 0, 0, now).len(), 1);
        assert!(filter_files(&report, 0, u64::MAX, now).is_empty());
    }
}
