use std::collections::BTreeMap;
use std::path::Path;

use crate::FileEntry;

pub const NO_EXTENSION: &str = "[无扩展名]";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum FileCategory {
    Video,
    Image,
    Audio,
    Archive,
    Other,
}

impl FileCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "视频",
            Self::Image => "图片",
            Self::Audio => "音频",
            Self::Archive => "压缩包",
            Self::Other => "其他",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionStat {
    pub extension: String,
    pub files: u64,
    pub bytes: u64,
    /// This extension's share of all scanned file bytes, in percent.
    pub percent: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CategoryStat {
    pub category: FileCategory,
    pub files: u64,
    pub bytes: u64,
    /// This category's share of all scanned file bytes, in percent.
    pub percent: f64,
    pub extensions: Vec<ExtensionStat>,
}

/// Summarize the files already collected by a scan, without reading them again.
/// Categories with no matching files are included so callers can render a
/// stable five-category view.
pub fn summarize(files: &[FileEntry]) -> Vec<CategoryStat> {
    let total_bytes = files
        .iter()
        .fold(0_u64, |total, file| total.saturating_add(file.size));
    let mut categories = BTreeMap::<FileCategory, BTreeMap<String, (u64, u64)>>::new();

    for file in files {
        let extension = extension_for_path(&file.path);
        let category = classify_extension(&extension);
        let stat = categories
            .entry(category)
            .or_default()
            .entry(extension)
            .or_default();
        stat.0 = stat.0.saturating_add(1);
        stat.1 = stat.1.saturating_add(file.size);
    }

    let mut result = Vec::with_capacity(5);
    for category in [
        FileCategory::Video,
        FileCategory::Image,
        FileCategory::Audio,
        FileCategory::Archive,
        FileCategory::Other,
    ] {
        let extensions = categories.remove(&category).unwrap_or_default();
        let files = extensions
            .values()
            .fold(0_u64, |total, (count, _)| total.saturating_add(*count));
        let bytes = extensions
            .values()
            .fold(0_u64, |total, (_, size)| total.saturating_add(*size));
        let mut extensions = extensions
            .into_iter()
            .map(|(extension, (files, bytes))| ExtensionStat {
                extension,
                files,
                bytes,
                percent: share(bytes, total_bytes),
            })
            .collect::<Vec<_>>();
        extensions.sort_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then_with(|| left.extension.cmp(&right.extension))
        });
        result.push(CategoryStat {
            category,
            files,
            bytes,
            percent: share(bytes, total_bytes),
            extensions,
        });
    }

    result.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.category.cmp(&right.category))
    });
    result
}

fn share(bytes: u64, total_bytes: u64) -> f64 {
    if total_bytes == 0 {
        0.0
    } else {
        bytes as f64 * 100.0 / total_bytes as f64
    }
}

/// Return the normalized extension used by [`summarize`].
pub fn extension_for_path(path: &Path) -> String {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return NO_EXTENSION.to_owned();
    };
    let lowercase = name.to_lowercase();
    for suffix in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz", ".tar.lz4",
    ] {
        if lowercase.ends_with(suffix) && lowercase.len() > suffix.len() {
            return suffix.to_owned();
        }
    }
    path.extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| !extension.is_empty())
        .map(|extension| format!(".{}", extension.to_lowercase()))
        .unwrap_or_else(|| NO_EXTENSION.to_owned())
}

/// Return the broad category assigned to a file path's normalized extension.
pub fn category_for_path(path: &Path) -> FileCategory {
    classify_extension(&extension_for_path(path))
}

/// Normalize an extension selector, accepting an optional leading dot.
pub fn normalize_extension_filter(value: &str) -> String {
    let extension = value.trim().to_lowercase();
    if matches!(extension.as_str(), "" | "." | NO_EXTENSION | "无扩展名") {
        NO_EXTENSION.to_owned()
    } else if extension.starts_with('.') {
        extension
    } else {
        format!(".{extension}")
    }
}

fn classify_extension(extension: &str) -> FileCategory {
    if matches!(
        extension,
        ".tar.gz" | ".tar.bz2" | ".tar.xz" | ".tar.zst" | ".tar.lz" | ".tar.lz4"
    ) {
        return FileCategory::Archive;
    }
    let extension = extension.strip_prefix('.').unwrap_or(extension);
    if matches!(
        extension,
        "3g2"
            | "3gp"
            | "asf"
            | "avi"
            | "flv"
            | "m2ts"
            | "m4v"
            | "mkv"
            | "mov"
            | "mp4"
            | "mpeg"
            | "mpg"
            | "mts"
            | "ogv"
            | "rm"
            | "rmvb"
            | "ts"
            | "vob"
            | "webm"
            | "wmv"
    ) {
        FileCategory::Video
    } else if matches!(
        extension,
        "apng"
            | "avif"
            | "bmp"
            | "cr2"
            | "dng"
            | "gif"
            | "heic"
            | "heif"
            | "ico"
            | "jpeg"
            | "jpg"
            | "nef"
            | "png"
            | "psd"
            | "raw"
            | "svg"
            | "tif"
            | "tiff"
            | "webp"
    ) {
        FileCategory::Image
    } else if matches!(
        extension,
        "aac"
            | "aiff"
            | "amr"
            | "ape"
            | "au"
            | "flac"
            | "m4a"
            | "mid"
            | "midi"
            | "mp3"
            | "oga"
            | "ogg"
            | "opus"
            | "wav"
            | "wma"
    ) {
        FileCategory::Audio
    } else if matches!(
        extension,
        "7z" | "apk"
            | "bz2"
            | "cab"
            | "deb"
            | "dmg"
            | "ear"
            | "gz"
            | "iso"
            | "jar"
            | "lz"
            | "lz4"
            | "rar"
            | "rpm"
            | "tar"
            | "tbz2"
            | "tgz"
            | "txz"
            | "war"
            | "xz"
            | "zip"
            | "zst"
    ) {
        FileCategory::Archive
    } else {
        FileCategory::Other
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_extension_filter, summarize, FileCategory, NO_EXTENSION};
    use crate::FileEntry;
    use std::path::PathBuf;

    #[test]
    fn summarizes_nested_files_case_insensitively_and_preserves_compound_extensions() {
        let files = [
            ("media/电影.MP4", 500),
            ("media/片段.mp4", 200),
            ("photos/旅行.JPG", 100),
            ("backup/资料.TAR.GZ", 150),
            ("misc/README", 50),
        ]
        .into_iter()
        .map(|(path, size)| FileEntry {
            path: PathBuf::from(path),
            size,
            allocated_size: None,
            modified: std::time::UNIX_EPOCH,
        })
        .collect::<Vec<_>>();

        let stats = summarize(&files);
        let video = stats
            .iter()
            .find(|stat| stat.category == FileCategory::Video)
            .unwrap();
        let archive = stats
            .iter()
            .find(|stat| stat.category == FileCategory::Archive)
            .unwrap();
        let other = stats
            .iter()
            .find(|stat| stat.category == FileCategory::Other)
            .unwrap();

        assert_eq!((video.files, video.bytes), (2, 700));
        assert_eq!(video.extensions[0].extension, ".mp4");
        assert_eq!((archive.files, archive.bytes), (1, 150));
        assert_eq!(archive.extensions[0].extension, ".tar.gz");
        assert_eq!(other.extensions[0].extension, NO_EXTENSION);
        assert_eq!(stats.iter().map(|stat| stat.bytes).sum::<u64>(), 1_000);
        assert!((stats.iter().map(|stat| stat.percent).sum::<f64>() - 100.0).abs() < 0.001);
    }

    #[test]
    fn normalizes_extension_filters_with_optional_dot_and_no_extension_aliases() {
        assert_eq!(normalize_extension_filter(" JPG "), ".jpg");
        assert_eq!(normalize_extension_filter(".TAR.GZ"), ".tar.gz");
        assert_eq!(normalize_extension_filter("无扩展名"), NO_EXTENSION);
        assert_eq!(normalize_extension_filter("[无扩展名]"), NO_EXTENSION);
        assert_eq!(normalize_extension_filter("."), NO_EXTENSION);
    }
}
