use std::collections::BTreeMap;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{symlink, PermissionsExt};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = root.join(format!(
            "directory-compare-smoke-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, PartialEq, Eq)]
struct EntryState {
    is_directory: bool,
    length: u64,
    modified: SystemTime,
    readonly: bool,
    contents: Option<Vec<u8>>,
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, EntryState> {
    fn visit(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, EntryState>) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).unwrap();
            let is_directory = metadata.is_dir();
            entries.insert(
                path.strip_prefix(root).unwrap().to_path_buf(),
                EntryState {
                    is_directory,
                    length: metadata.len(),
                    modified: metadata.modified().unwrap(),
                    readonly: metadata.permissions().readonly(),
                    contents: metadata.is_file().then(|| fs::read(&path).unwrap()),
                },
            );
            if is_directory {
                visit(root, &path, entries);
            }
        }
    }

    let metadata = fs::metadata(root).unwrap();
    let mut entries = BTreeMap::from([(
        PathBuf::new(),
        EntryState {
            is_directory: metadata.is_dir(),
            length: metadata.len(),
            modified: metadata.modified().unwrap(),
            readonly: metadata.permissions().readonly(),
            contents: None,
        },
    )]);
    visit(root, root, &mut entries);
    entries
}

fn set_modified(path: &Path, modified: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
}

fn path_arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn assert_json_group_contains(json: &str, group: &str, path: &str) {
    let group_field = format!("\"{group}\": [");
    let group_index = json
        .find(&group_field)
        .unwrap_or_else(|| panic!("JSON export is missing group {group:?}: {json}"));
    let array_start = group_index + group_field.len();
    let array_end = array_start
        + json[array_start..]
            .find(']')
            .expect("JSON path group should be closed");
    let array = &json[array_start..array_end];
    let path_field = format!("\"{path}\"");
    assert!(
        array
            .lines()
            .any(|line| line.trim().trim_end_matches(',') == path_field),
        "expected {path:?} in group {group:?}, got {array}"
    );
}

#[test]
fn compares_directories_and_exports_relative_json_without_mutating_fixtures() {
    let temp = TempDir::new();
    let old = temp.0.join("old");
    let new = temp.0.join("new");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&new).unwrap();

    fs::write(old.join("removed.txt"), b"removed content").unwrap();
    fs::write(old.join("changed.txt"), b"before").unwrap();
    fs::write(new.join("changed.txt"), b"after!").unwrap();
    fs::write(old.join("metadata.txt"), b"same content").unwrap();
    fs::write(new.join("metadata.txt"), b"same content").unwrap();
    fs::write(new.join("added.txt"), b"new file").unwrap();

    let now = SystemTime::now();
    set_modified(
        &old.join("metadata.txt"),
        now - Duration::from_secs(7 * 24 * 60 * 60),
    );
    set_modified(
        &new.join("metadata.txt"),
        now - Duration::from_secs(2 * 24 * 60 * 60),
    );
    assert_ne!(
        fs::metadata(old.join("metadata.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        fs::metadata(new.join("metadata.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        "metadata-only fixture needs distinguishable modification times"
    );

    let old_before = snapshot(&old);
    let new_before = snapshot(&new);
    let result = temp.0.join("result.json");
    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "compare-dirs",
            path_arg(&old),
            path_arg(&new),
            "--format",
            "json",
            "--output",
            path_arg(&result),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(result.is_file(), "JSON output file was not created");

    let json = fs::read_to_string(&result).unwrap();
    assert!(json.starts_with('{'), "expected a JSON object: {json}");
    assert_json_group_contains(&json, "added", "added.txt");
    assert_json_group_contains(&json, "removed", "removed.txt");
    assert_json_group_contains(&json, "content_changed", "changed.txt");
    assert_json_group_contains(&json, "metadata_only", "metadata.txt");

    assert_eq!(
        snapshot(&old),
        old_before,
        "old fixture changed during compare"
    );
    assert_eq!(
        snapshot(&new),
        new_before,
        "new fixture changed during compare"
    );
}

#[cfg(unix)]
#[test]
fn canonicalizes_root_symlinks_and_ignores_child_symlinks() {
    let temp = TempDir::new();
    let old_actual = temp.0.join("old-actual");
    let new_actual = temp.0.join("new-actual");
    fs::create_dir_all(&old_actual).unwrap();
    fs::create_dir_all(&new_actual).unwrap();
    fs::write(old_actual.join("shared.txt"), b"same").unwrap();
    fs::write(new_actual.join("shared.txt"), b"same").unwrap();
    let shared_modified = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    set_modified(&old_actual.join("shared.txt"), shared_modified);
    set_modified(&new_actual.join("shared.txt"), shared_modified);
    assert_eq!(
        fs::metadata(old_actual.join("shared.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        fs::metadata(new_actual.join("shared.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        "identical file fixtures need identical modification times"
    );

    let outside_file = temp.0.join("outside.txt");
    fs::write(&outside_file, b"not part of either root").unwrap();
    symlink(&outside_file, old_actual.join("linked.txt")).unwrap();

    let old_link = temp.0.join("old");
    let new_link = temp.0.join("new");
    symlink(&old_actual, &old_link).unwrap();
    symlink(&new_actual, &new_link).unwrap();

    let report = spacehound::directory_compare::compare(&old_link, &new_link).unwrap();
    assert_eq!(report.old_root, old_actual.canonicalize().unwrap());
    assert_eq!(report.new_root, new_actual.canonicalize().unwrap());
    assert!(report.added.is_empty());
    assert!(report.removed.is_empty());
    assert!(report.content_changed.is_empty());
    assert!(report.metadata_only.is_empty());
    assert!(report.unreadable.is_empty());
}

#[cfg(unix)]
#[test]
fn replacing_an_external_hard_link_does_not_modify_source_files() {
    let temp = TempDir::new();
    let old = temp.0.join("old");
    let new = temp.0.join("new");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&new).unwrap();
    let source = old.join("source.txt");
    fs::write(&source, b"source contents must remain intact").unwrap();
    let output_path = temp.0.join("report.json");
    fs::hard_link(&source, &output_path).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_spacehound"))
        .args([
            "compare-dirs",
            path_arg(&old),
            path_arg(&new),
            "--format",
            "json",
            "--output",
            path_arg(&output_path),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read(&source).unwrap(),
        b"source contents must remain intact"
    );
    assert!(fs::read_to_string(output_path).unwrap().starts_with('{'));
}

#[cfg(unix)]
#[test]
fn unreadable_subtrees_are_reported_without_false_changes() {
    let temp = TempDir::new();
    let old = temp.0.join("old");
    let new = temp.0.join("new");
    let old_private = old.join("private");
    let new_private = new.join("private");
    fs::create_dir_all(&old_private).unwrap();
    fs::create_dir_all(&new_private).unwrap();
    fs::write(old_private.join("old.txt"), b"old").unwrap();
    fs::write(new_private.join("new.txt"), b"new").unwrap();

    fs::set_permissions(&old_private, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&new_private, fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable_to_this_process =
        fs::read_dir(&old_private).is_err() && fs::read_dir(&new_private).is_err();

    let report = spacehound::directory_compare::compare(&old, &new).unwrap();

    fs::set_permissions(&old_private, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&new_private, fs::Permissions::from_mode(0o700)).unwrap();

    if !unreadable_to_this_process {
        return;
    }

    assert!(report
        .unreadable
        .iter()
        .any(|file| { file.path == Path::new("private") && file.side == "old" }));
    assert!(report
        .unreadable
        .iter()
        .any(|file| { file.path == Path::new("private") && file.side == "new" }));
    assert!(report.added.is_empty());
    assert!(report.removed.is_empty());
    assert!(report.content_changed.is_empty());
    assert!(report.metadata_only.is_empty());
}
