//! Match tool calls to build scripts Cargo used, including cached results.
use crate::TargetReport;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

// Cargo reuses OUT_DIR even when a script reruns. Its invocation timestamp changes
// on a rerun, while a cached build-script-executed message retains the same stamp.
// Support both Cargo layouts. Unknown layouts only get live evidence.
fn invocation(out: &Path) -> Option<std::time::SystemTime> {
    let parent = out.parent()?;
    ["run/invoked.timestamp", "invoked.timestamp"]
        .iter()
        .find_map(|file| fs::metadata(parent.join(file)).ok()?.modified().ok())
}

type Tools = BTreeSet<String>;
type Cache = BTreeMap<PathBuf, (SystemTime, Tools)>;

/// Adds the stand-ins that were used to `report`. The log is removed only once the cache holds
/// what it says. Cargo does not repeat a finished build script, so a log left by an interrupted
/// check, or one that cannot be read, must still be there for the next.
pub(crate) fn collect(
    log: &Path,
    scripts: &BTreeMap<PathBuf, String>,
    report: &mut TargetReport,
) -> io::Result<()> {
    let file = log.with_extension("json");
    if file.is_symlink() {
        return Err(io::Error::other("unexpected symlink in stand-in cache"));
    }
    let mut cache: Cache = match fs::read(&file) {
        Ok(data) => serde_json::from_slice(&data).map_err(|error| unreadable(&file, error))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Cache::new(),
        Err(error) => return Err(unreadable(&file, error)),
    };
    let mut calls = BTreeMap::<PathBuf, Tools>::new();
    let mut all = Tools::new();
    if log.exists() {
        for line in BufReader::new(fs::File::open(log)?).lines() {
            let (out, tool): (Option<PathBuf>, String) = line
                .and_then(|line| Ok(serde_json::from_str(&line)?))
                .map_err(|error| unreadable(log, error))?;
            if let Some(out) = out {
                calls.entry(out).or_default().insert(tool.clone());
            }
            all.insert(tool);
        }
    }
    let mut dirty = false;
    for (out, package) in scripts {
        let mut tools = calls.remove(out).unwrap_or_default();
        if let Some(stamp) = invocation(out) {
            if tools.is_empty() {
                if let Some((previous, cached)) = cache.get(out)
                    && *previous == stamp
                {
                    tools.clone_from(cached);
                }
            } else {
                cache.insert(out.clone(), (stamp, tools.clone()));
                dirty = true;
            }
        }
        if !tools.is_empty() {
            all.extend(tools.iter().cloned());
            let used = report
                .stand_ins_by_package
                .entry(package.clone())
                .or_default();
            used.extend(tools);
            used.sort();
            used.dedup();
        }
    }
    if dirty {
        replace(&file, &serde_json::to_vec(&cache)?).map_err(|error| unreadable(&file, error))?;
    }
    if log.exists() {
        fs::remove_file(log).map_err(|error| unreadable(log, error))?;
    }
    report.stand_ins = all.into_iter().collect();
    Ok(())
}

fn unreadable(file: &Path, error: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("{}: {error}", file.display()))
}

/// Puts `data` in `file` in one step, so an interrupted check never leaves half of it.
fn replace(file: &Path, data: &[u8]) -> io::Result<()> {
    let new = file.with_extension("json.new");
    match fs::remove_file(&new) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    fs::File::create_new(&new)?.write_all(data)?;
    fs::rename(new, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Outcome, TargetReport};

    #[test]
    fn the_log_goes_only_after_the_cache_holds_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let log = path("stand-ins.log");
        let out = path("script/out");
        fs::create_dir_all(&out).unwrap();
        fs::write(path("script/invoked.timestamp"), "").unwrap();
        let scripts = BTreeMap::from([(out.clone(), "native".to_owned())]);
        let used = || {
            let mut report = TargetReport {
                target: "t".into(),
                outcome: Outcome::Passed,
                reason: None,
                reason_code: None,
                checked: vec![],
                diagnostics: vec![],
                stand_ins: vec![],
                stand_ins_by_package: Default::default(),
                elapsed_ms: 0,
            };
            collect(&log, &scripts, &mut report).map(|()| report.stand_ins)
        };
        // The second round replaces an existing cache, beside what an interrupted check left.
        for tool in ["C compiler", "linker"] {
            fs::write(path("stand-ins.json.new"), "half").unwrap();
            fs::write(&log, serde_json::to_vec(&(&out, tool)).unwrap()).unwrap();
            assert_eq!(used().unwrap(), [tool]);
            assert!(!log.exists() && !path("stand-ins.json.new").exists());
            assert_eq!(used().unwrap(), [tool], "from the cache");
        }
        fs::write(&log, "not json\n").unwrap();
        for _ in 0..2 {
            assert!(used().unwrap_err().to_string().contains("stand-ins.log"));
        }
    }
}
