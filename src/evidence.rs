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
    if file.is_symlink() {
        return Err(io::Error::other("unexpected symlink in stand-in cache"));
    }
    let mut cache: Cache = fs::read(&file)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let mut calls = BTreeMap::<PathBuf, Tools>::new();
    let mut all = Tools::new();
    if log.exists() {
        for line in BufReader::new(fs::File::open(log)?).lines() {
            let (out, tool): (Option<PathBuf>, String) = serde_json::from_str(&line?)?;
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
        if file.exists() {
            fs::remove_file(&file)?;
        }
        serde_json::to_writer(fs::File::create_new(file)?, &cache)?;
    }
    report.stand_ins = all.into_iter().collect();
    Ok(())
}
