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

fn snapshot(root: &Path, target: &Path) -> io::Result<Snapshot> {
    let mut files = Snapshot::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path == target || entry.file_name() == ".git" {
                continue;
            }
            let metadata = match entry.metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            if crate::environment::redirected(&metadata) {
                continue;
            }
            // Nested packages keep their own build output beside their manifest. A source
            // folder that happens to be called `target` is still watched.
            if metadata.is_dir()
                && entry.file_name() == "target"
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
