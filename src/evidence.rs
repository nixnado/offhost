//! Match tool calls to build scripts Cargo used, including cached results.
use crate::TargetReport;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Maximum length of one JSON line in `stand-ins.log` (1 MiB).
const MAX_LOG_LINE_BYTES: usize = 1024 * 1024;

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
    crate::environment::reject_non_regular_or_link(log)?;
    let file = log.with_extension("json");
    crate::environment::reject_non_regular_or_link(&file)?;
    let raw_cache: Cache = match fs::read(&file) {
        Ok(data) => serde_json::from_slice(&data).map_err(|error| unreadable(&file, error))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Cache::new(),
        Err(error) => return Err(unreadable(&file, error)),
    };
    let mut cache: Cache = raw_cache
        .into_iter()
        .map(|(k, v)| (crate::environment::normalize_path_key(&k), v))
        .collect();
    let mut calls = BTreeMap::<PathBuf, Tools>::new();
    let mut all = Tools::new();
    if log.exists() {
        let mut reader = BufReader::new(fs::File::open(log)?);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            let n = reader
                .by_ref()
                .take((MAX_LOG_LINE_BYTES + 1) as u64)
                .read_until(b'\n', &mut raw)?;
            if n == 0 {
                break;
            }
            if raw.len() > MAX_LOG_LINE_BYTES {
                return Err(unreadable(
                    log,
                    "stand-in log line exceeds maximum allowed size",
                ));
            }
            let (out, tool): (Option<PathBuf>, String) =
                serde_json::from_slice(&raw).map_err(|error| unreadable(log, error))?;
            if let Some(out) = out {
                calls
                    .entry(crate::environment::normalize_path_key(&out))
                    .or_default()
                    .insert(tool.clone());
            }
            all.insert(tool);
        }
    }
    let mut dirty = false;
    for (out, package) in scripts {
        let key = crate::environment::normalize_path_key(out);
        let mut tools = calls.remove(&key).unwrap_or_default();
        if let Some(stamp) = invocation(out) {
            if tools.is_empty() {
                if let Some((previous, cached)) = cache.get(&key)
                    && *previous == stamp
                {
                    tools.clone_from(cached);
                }
            } else {
                cache.insert(key, (stamp, tools.clone()));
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
        let temp = crate::environment::sibling_temp_path(&file);
        let write_result = crate::environment::create_new_private(&temp)
            .and_then(|f| serde_json::to_writer(f, &cache).map_err(io::Error::other));
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        if let Err(error) = crate::environment::rename_replace(&temp, &file) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Outcome;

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
        // The second round replaces an existing cache.
        for tool in ["C compiler", "linker"] {
            fs::write(&log, serde_json::to_vec(&(&out, tool)).unwrap()).unwrap();
            assert_eq!(used().unwrap(), [tool]);
            assert!(!log.exists());
            assert_eq!(used().unwrap(), [tool], "from the cache");
        }
        fs::write(&log, "not json\n").unwrap();
        for _ in 0..2 {
            assert!(used().unwrap_err().to_string().contains("stand-ins.log"));
        }
    }

    #[test]
    fn evidence_matches_and_persists_cache_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let out_dir = dir.path().join("build/pkg/out");
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(dir.path().join("build/pkg/invoked.timestamp"), b"").unwrap();

        let log = dir.path().join("stand-ins.log");
        let logged_out = if cfg!(windows) {
            out_dir.to_string_lossy().to_uppercase()
        } else {
            out_dir.to_string_lossy().into_owned()
        };
        let line = serde_json::to_string(&(Some(logged_out), "C compiler")).unwrap();
        fs::write(&log, format!("{line}\n")).unwrap();

        let mut scripts = BTreeMap::new();
        scripts.insert(out_dir.clone(), "pkg".to_owned());
        let mut report = TargetReport {
            target: "x86_64-pc-windows-msvc".into(),
            outcome: Outcome::Passed,
            reason: None,
            reason_code: None,
            checked: vec![],
            diagnostics: vec![],
            stand_ins: vec![],
            stand_ins_by_package: BTreeMap::new(),
            elapsed_ms: 0,
        };
        collect(&log, &scripts, &mut report).unwrap();
        assert_eq!(report.stand_ins, vec!["C compiler"]);
        assert_eq!(
            report.stand_ins_by_package.get("pkg").map(Vec::as_slice),
            Some(&["C compiler".to_owned()][..])
        );
        assert!(log.with_extension("json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn evidence_rejects_symlinked_or_non_regular_log_and_cache() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.log");
        fs::write(&real, "").unwrap();
        let link_log = dir.path().join("stand-ins.log");
        std::os::unix::fs::symlink(&real, &link_log).unwrap();

        let scripts = BTreeMap::new();
        let mut report = TargetReport {
            target: "x86_64-unknown-linux-gnu".into(),
            outcome: Outcome::Passed,
            reason: None,
            reason_code: None,
            checked: vec![],
            diagnostics: vec![],
            stand_ins: vec![],
            stand_ins_by_package: BTreeMap::new(),
            elapsed_ms: 0,
        };
        assert!(collect(&link_log, &scripts, &mut report).is_err());
        assert!(collect(Path::new("/dev/null"), &scripts, &mut report).is_err());

        // Symlinked cache file must also be rejected.
        let clean_log = dir.path().join("clean.log");
        fs::write(&clean_log, "").unwrap();
        std::os::unix::fs::symlink(&real, clean_log.with_extension("json")).unwrap();
        assert!(collect(&clean_log, &scripts, &mut report).is_err());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn evidence_matches_var_and_private_var_out_dir_on_macos() {
        let dir = tempfile::tempdir().unwrap();
        let out_dir = dir.path().join("build/pkg/out");
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(dir.path().join("build/pkg/invoked.timestamp"), b"").unwrap();

        let canon_out = fs::canonicalize(&out_dir).unwrap();
        let non_canon_out = canon_out
            .strip_prefix("/private")
            .map(|rest| Path::new("/").join(rest))
            .unwrap_or_else(|_| out_dir.clone());

        let log = dir.path().join("stand-ins.log");
        let line = serde_json::to_string(&(Some(non_canon_out), "C compiler")).unwrap();
        fs::write(&log, format!("{line}\n")).unwrap();

        let mut scripts = BTreeMap::new();
        scripts.insert(canon_out, "pkg".to_owned());
        let mut report = TargetReport {
            target: "x86_64-unknown-linux-gnu".into(),
            outcome: Outcome::Passed,
            reason: None,
            reason_code: None,
            checked: vec![],
            diagnostics: vec![],
            stand_ins: vec![],
            stand_ins_by_package: BTreeMap::new(),
            elapsed_ms: 0,
        };
        collect(&log, &scripts, &mut report).unwrap();
        assert_eq!(
            report.stand_ins_by_package.get("pkg").map(Vec::as_slice),
            Some(&["C compiler".to_owned()][..])
        );
    }
}
