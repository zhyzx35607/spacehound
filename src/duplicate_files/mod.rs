use crate::{DuplicateGroup, ScanReport};

/// Return duplicate groups ordered by reclaimable space, then occupied bytes.
pub fn ordered_groups(report: &ScanReport) -> Vec<&DuplicateGroup> {
    let mut groups = report.duplicate_groups.iter().collect::<Vec<_>>();
    groups.sort_by(|left, right| {
        right
            .reclaimable_bytes
            .cmp(&left.reclaimable_bytes)
            .then_with(|| right.duplicate_bytes.cmp(&left.duplicate_bytes))
            .then_with(|| {
                left.files
                    .first()
                    .map(|file| &file.path)
                    .cmp(&right.files.first().map(|file| &file.path))
            })
    });
    groups
}

/// Build a CSV inventory of duplicate groups for manual review.
pub fn csv_manifest(report: &ScanReport) -> String {
    let groups = ordered_groups(report);
    csv_manifest_groups(&groups)
}

/// Build a CSV inventory from an already filtered and ordered set of groups.
pub fn csv_manifest_groups(groups: &[&DuplicateGroup]) -> String {
    let mut csv = String::from(
        "\u{feff}重复组,单个文件大小_字节,文件数,文件占用合计_字节,可释放空间_字节,硬链接关系,文件路径\r\n",
    );
    for (index, group) in groups.iter().enumerate() {
        for file in &group.files {
            let relation = group
                .identity_for_path(&file.path)
                .map(|identity| identity.relation_label())
                .unwrap_or_else(|| "文件身份未知，无法确认硬链接关系".to_owned());
            csv.push_str(&format!(
                "{},{},{},{},{},{},{}\r\n",
                index + 1,
                group.size,
                group.files.len(),
                group.duplicate_bytes,
                group.reclaimable_bytes,
                csv_field(&relation),
                csv_field(&file.path.display().to_string())
            ));
        }
    }
    csv
}

fn csv_field(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
