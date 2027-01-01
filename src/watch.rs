//! Poll workspace metadata so edits also work on mounts without filesystem events.
use crate::{
    Error, Report, Request, check,
    check::{validate, workspace},
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

type Snapshot = BTreeMap<PathBuf, (SystemTime, u64)>;

fn is_skippable_watch_error(error: &io::Error) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    ) {
        return true;
    }
    #[cfg(windows)]
    {
        const ERROR_SHARING_VIOLATION: i32 = 32;
        const ERROR_LOCK_VIOLATION: i32 = 33;
        if matches!(
            error.raw_os_error(),
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
        ) {
            return true;
        }
    }
    false
}

fn name_matches(name: &std::ffi::OsStr, expected: &str) -> bool {
    #[cfg(windows)]
    {
        name.to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(expected))
    }
    #[cfg(not(windows))]
    {
        name == expected
    }
}

fn snapshot(root: &Path, target: &Path) -> io::Result<Snapshot> {
    let target_key = crate::environment::normalize_path_key(target);
    let mut files = Snapshot::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if is_skippable_watch_error(&e) => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) if is_skippable_watch_error(&e) => continue,
                Err(e) => return Err(e),
            };
            let path = entry.path();
            if crate::environment::normalize_path_key(&path) == target_key
                || name_matches(&entry.file_name(), ".git")
            {
                continue;
            }
            let metadata = match entry.metadata() {
                Err(e) if is_skippable_watch_error(&e) => continue,
                result => result?,
            };
            if crate::environment::redirected(&metadata) {
                continue;
            }
            // Nested packages keep their own build output beside their manifest. A source
            // folder that happens to be called `target` is still watched.
            if metadata.is_dir()
                && name_matches(&entry.file_name(), "target")
                && dir.join("Cargo.toml").is_file()
            {
                continue;
            }
            if metadata.is_dir() {
                dirs.push(path);
            } else if metadata.is_file() {
                files.insert(path, (metadata.modified()?, metadata.len()));
            }
        }
    }
    Ok(files)
}

/// Check on startup and after edits, including edits made during a check.
pub fn watch(request: &Request, mut show: impl FnMut(Result<Report, Error>)) -> Result<(), Error> {
    validate(request)?;
    let workspace = workspace(request)?;
    let root = workspace.root;
    let target = workspace.folder.parent().unwrap();
    let mut previous = None;
    loop {
        match snapshot(&root, target) {
            Ok(current) => {
                if previous.as_ref() != Some(&current) {
                    previous = Some(current);
                    show(check(request));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound && root.is_dir() => {}
            Err(error) => return Err(Error::Io(root, error)),
        }
        thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_skips_git_and_target_case_insensitively_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("Cargo.toml"), "[package]\nname=\"a\"\n").unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("artifact.rlib"), "x").unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

        let target_arg = if cfg!(windows) {
            PathBuf::from(target.to_string_lossy().to_uppercase())
        } else {
            target
        };
        let snap = snapshot(root, &target_arg).unwrap();
        assert!(snap.keys().any(|p| p.ends_with("lib.rs")));
        assert!(!snap.keys().any(|p| p.ends_with("artifact.rlib")));
        assert!(!snap.keys().any(|p| p.ends_with("HEAD")));
    }
}
