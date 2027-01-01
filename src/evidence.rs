//! Match tool calls to build scripts Cargo used, including cached results.
use crate::TargetReport;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader},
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

pub(crate) fn collect(
    log: &Path,
    scripts: &BTreeMap<PathBuf, String>,
    report: &mut TargetReport,
) -> io::Result<()> {
    let file = log.with_extension("json");
    match fs::symlink_metadata(&file) {
        Ok(meta) if crate::environment::redirected(&meta) => {
            return Err(io::Error::other(
                "unexpected redirected path in stand-in cache",
            ));
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let raw_cache: Cache = fs::read(&file)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let mut cache: Cache = raw_cache
        .into_iter()
        .map(|(k, v)| (crate::environment::normalize_path_key(&k), v))
        .collect();
    let mut calls = BTreeMap::<PathBuf, Tools>::new();
    let mut all = Tools::new();
    if log.exists() {
        for line in BufReader::new(fs::File::open(log)?).lines() {
            let (out, tool): (Option<PathBuf>, String) = serde_json::from_str(&line?)?;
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
        let write_result = fs::File::create_new(&temp)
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
    report.stand_ins = all.into_iter().collect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Outcome;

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
}
