//! Runs `cargo check` for each target with the stand-ins in place.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fmt, fs, io,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Instant,
};

use serde_json::Value;

use crate::{
    environment::{reject_link, stand_ins},
    messages::{Seen, plain},
    report::{FORMAT, Outcome, Report, TargetReport, UncheckedReason},
};

/// The platforms checked when none are named, without this computer's own.
pub const DEFAULT_TARGETS: [&str; 3] = [
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
];

/// What to check. Start from [`Request::new`].
#[derive(Debug, Clone)]
pub struct Request {
    /// The folder of the project, where cargo runs.
    pub project: PathBuf,
    /// The `cargo-offhost` program, which acts as the stand-ins.
    pub program: PathBuf,
    /// Target triples. Their standard libraries must be installed.
    pub targets: Vec<String>,
    /// More arguments for `cargo check`, such as `-p name` or `--all-targets`.
    pub cargo_args: Vec<OsString>,
    /// Counts a warning in the project's own code as a failure.
    pub deny_warnings: bool,
    /// Use cargo clippy for each target.
    pub clippy: bool,
    /// Concurrent Cargo processes, between one and three.
    pub parallel: usize,
}

impl Request {
    pub fn new(project: impl Into<PathBuf>, program: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
            program: program.into(),
            targets: vec![],
            cargo_args: vec![],
            deny_warnings: false,
            clippy: false,
            parallel: 1,
        }
    }
}

/// Why no check could start.
#[derive(Debug)]
pub enum Error {
    /// The Rust tools could not be asked, or refused.
    Rust(String),
    Io(PathBuf, io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rust(message) => write!(f, "{message}"),
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

/// This computer's target triple, as the project's own toolchain reports it.
pub fn host_triple(project: &Path) -> Result<String, Error> {
    let text = ask("rustc", project, &["-vV"])?;
    text.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| Error::Rust("rustc did not say which computer this is".into()))
}

/// [`DEFAULT_TARGETS`] without the ones for this computer's operating system.
pub fn default_targets(host: &str) -> Vec<String> {
    let system = |triple: &str| triple.split('-').nth(2).unwrap_or_default().to_owned();
    DEFAULT_TARGETS
        .iter()
        .filter(|target| system(target) != system(host))
        .map(|target| (*target).to_owned())
        .collect()
}

pub(crate) fn validate(request: &Request) -> Result<(), Error> {
    if !(1..=3).contains(&request.parallel) {
        return Err(Error::Rust("--parallel expects 1, 2 or 3".into()));
    }
    for target in &request.targets {
        let stem = target.split('.').next().unwrap_or(target);
        let reserved = matches!(
            stem.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        );
        if target.len() > 128
            || !target.starts_with(|c: char| c.is_ascii_alphanumeric())
            || target.contains("..")
            || target.ends_with('.')
            || reserved
            || !target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(Error::Rust("--target needs a Rust target triple".into()));
        }
    }
    // What follows `--` goes to the compiler, not to Cargo.
    for arg in request.cargo_args.iter().take_while(|arg| *arg != "--") {
        let arg = arg.to_string_lossy();
        let option = arg.split('=').next().unwrap_or_default();
        if ["--target", "--target-dir", "--message-format", "--config"].contains(&option) {
            return Err(Error::Rust(format!(
                "{option} conflicts with offhost's build settings"
            )));
        }
    }
    Ok(())
}

/// Check each distinct target once and keep the order of first appearance.
pub fn check(request: &Request) -> Result<Report, Error> {
    validate(request)?;
    // Workspace discovery and the host query use independent processes.
    let (host, workspace) = thread::scope(|scope| {
        let host = scope.spawn(|| host_triple(&request.project));
        let workspace = workspace(request)?;
        Ok::<_, Error>((
            host.join()
                .map_err(|_| Error::Rust("host query stopped".into()))??,
            workspace,
        ))
    })?;
    let mut targets = if request.targets.is_empty() {
        default_targets(&host)
    } else {
        request.targets.clone()
    };
    let mut seen = BTreeSet::new();
    targets.retain(|t| seen.insert(t.clone()));
    // Workers pick up the next target as soon as they finish a workspace.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let worker = || {
        let mut completed = Vec::new();
        loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(target) = targets.get(i) else { break };
            completed.push((i, check_one(request, &workspace, &host, target)));
        }
        completed
    };
    let mut completed = thread::scope(|scope| {
        let handles: Vec<_> = (1..request.parallel.min(targets.len()))
            .map(|_| scope.spawn(worker))
            .collect();
        let mut results = worker();
        for handle in handles {
            results.extend(
                handle
                    .join()
                    .map_err(|_| Error::Rust("target worker stopped".into()))?,
            );
        }
        Ok::<_, Error>(results)
    })?;
    completed.sort_unstable_by_key(|(i, _)| *i);
    let reports = completed
        .into_iter()
        .map(|(_, result)| result)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Report {
        format: FORMAT,
        targets: reports,
    })
}

pub(crate) struct Workspace {
    pub(crate) root: PathBuf,
    members: BTreeSet<String>,
    /// offhost's own folder. Nothing here may be used by a real build.
    pub(crate) folder: PathBuf,
}

pub(crate) fn workspace(request: &Request) -> Result<Workspace, Error> {
    let mut args = vec!["metadata", "--no-deps", "--format-version", "1"];
    let manifest = manifest_path(&request.cargo_args);
    if let Some(path) = &manifest {
        args.extend(["--manifest-path", path]);
    }
    let text = ask("cargo", &request.project, &args)?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| Error::Rust("cargo metadata gave an unreadable answer".into()))?;
    let members = value["workspace_members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    let folder = value["target_directory"]
        .as_str()
        .ok_or_else(|| Error::Rust("cargo metadata named no target folder".into()))?;
    Ok(Workspace {
        root: value["workspace_root"]
            .as_str()
            .ok_or_else(|| Error::Rust("missing workspace root".into()))?
            .into(),
        members,
        folder: Path::new(folder).join("offhost"),
    })
}

fn manifest_path(args: &[OsString]) -> Option<String> {
    let mut args = args
        .iter()
        .take_while(|argument| *argument != "--")
        .filter_map(|argument| argument.to_str());
    while let Some(argument) = args.next() {
        if argument == "--manifest-path" {
            return args.next().map(str::to_owned);
        }
        if let Some(path) = argument.strip_prefix("--manifest-path=") {
            return Some(path.to_owned());
        }
    }
    None
}

/// Runs a Rust tool and gives what it printed.
fn ask(program: &str, project: &Path, args: &[&str]) -> Result<String, Error> {
    let result = Command::new(rust_tool(program))
        .args(args)
        .current_dir(project)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::Rust(format!("{program} did not start: {error}")))?;
    if !result.status.success() {
        let text = plain(&String::from_utf8_lossy(&result.stderr));
        return Err(Error::Rust(text.trim().to_owned()));
    }
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

/// Cargo names itself and the compiler to its subcommands.
fn rust_tool(program: &str) -> OsString {
    std::env::var_os(program.to_uppercase()).unwrap_or_else(|| program.into())
}

fn check_one(
    request: &Request,
    workspace: &Workspace,
    host: &str,
    target: &str,
) -> Result<TargetReport, Error> {
    let started = Instant::now();
    let mut report = TargetReport {
        target: target.to_owned(),
        outcome: Outcome::Unchecked,
        reason: None,
        reason_code: None,
        checked: vec![],
        diagnostics: vec![],
        stand_ins: vec![],
        stand_ins_by_package: Default::default(),
        elapsed_ms: 0,
    };
    // The host toolchain was already verified by `host_triple`; skip a redundant `rustc` spawn.
    if target != host {
        match ask(
            "rustc",
            &request.project,
            &["--print", "target-libdir", "--target", target],
        ) {
            Ok(folder) if Path::new(folder.trim()).is_dir() => {}
            Ok(_) => {
                report.reason_code = Some(UncheckedReason::MissingTarget);
                report.reason = Some(format!(
                    "the standard library for this target is not installed; run `rustup target add {target}`"
                ));
                return Ok(report);
            }
            Err(error) => {
                report.reason_code = Some(UncheckedReason::ToolchainFailure);
                report.reason = Some(error.to_string());
                return Ok(report);
            }
        }
    }
    let folder = workspace.folder.join(target);
    let failed = |error| Error::Io(folder.clone(), error);
    reject_link(&workspace.folder)?;
    reject_link(&folder)?;
    fs::create_dir_all(&folder).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(&folder).map_err(failed)?;
        if !crate::environment::redirected(&meta) && (meta.permissions().mode() & 0o777) != 0o700 {
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).map_err(failed)?;
        }
    }
    let lock_path = folder.join(".offhost.lock");
    crate::environment::reject_non_regular_or_link(&lock_path).map_err(failed)?;
    // Cargo's lock does not cover tool installation or collection of build evidence.
    struct LockGuard(fs::File);
    impl Drop for LockGuard {
        fn drop(&mut self) {
            let _ = self.0.unlock();
        }
    }
    let mut lock_opts = fs::File::options();
    lock_opts.create(true).append(true).read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        lock_opts.mode(0o600);
    }
    let lock = lock_opts.open(&lock_path).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let _lock = LockGuard(lock);
    let log = folder.join("stand-ins.log");
    crate::environment::reject_non_regular_or_link(&log).map_err(failed)?;
    if log.exists() {
        fs::remove_file(&log).map_err(failed)?;
    }
    let mut command = Command::new(rust_tool("cargo"));
    command
        .arg(if request.clippy { "clippy" } else { "check" })
        .args(["--message-format", "json", "--target", target])
        .args(&request.cargo_args)
        .current_dir(&request.project)
        .env("CARGO_TARGET_DIR", &folder)
        // Newer cargo can keep intermediate files elsewhere, where a real build would find them.
        .env("CARGO_BUILD_BUILD_DIR", &folder)
        // These describe one stand-in call. Set by a caller, they would change every one.
        .env_remove(crate::standin::PREPROCESSING)
        .env_remove(crate::standin::HOST_PATH)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if request.parallel > 1 && std::env::var_os("CARGO_BUILD_JOBS").is_none() {
        let cpus = thread::available_parallelism().map_or(1, usize::from);
        command.env(
            "CARGO_BUILD_JOBS",
            (cpus / request.parallel).max(1).to_string(),
        );
    }
    if target != host {
        command.envs(stand_ins(&request.program, &folder, target, &log)?);
    }
    let start = |error| Error::Rust(format!("cargo did not start: {error}"));
    let mut child = command.spawn().map_err(start)?;
    let errors = child
        .stderr
        .take()
        .map(|stream| thread::spawn(move || head_and_tail(stream)));
    let mut seen = Seen::new(target == host);
    if let Some(output) = child.stdout.take() {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        while output.read_until(b'\n', &mut line).map_err(start)? > 0 {
            seen.line(&String::from_utf8_lossy(&line), &workspace.members);
            line.clear();
        }
    }
    let succeeded = child.wait().map_err(start)?.success();
    let stderr = errors
        .and_then(|reader| reader.join().ok())
        .map(|text| plain(&text))
        .unwrap_or_default();
    (report.outcome, report.reason) = seen.judge(succeeded, request.deny_warnings, &stderr);
    report.reason_code = seen.reason_code;
    report.checked = seen.checked.into_iter().collect();
    report.diagnostics = seen.own;
    // Without the record of stand-in use there is no telling what a pass assumed. A project
    // error or an earlier reason for no answer still stands, and other targets are unaffected.
    if target != host
        && let Err(error) = crate::evidence::collect(&log, &seen.scripts, &mut report)
        && report.outcome == Outcome::Passed
    {
        report.outcome = Outcome::Unchecked;
        report.reason_code = Some(UncheckedReason::UnreadableEvidence);
        report.reason = Some(format!(
            "the record of stand-in use is unreadable: {}: {error}",
            log.display()
        ));
    }
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

/// Kept from each end of Cargo's error output.
const KEPT: usize = 64 * 1024;

/// The start of `stream`, where Cargo names what stopped it, and its end, where a build
/// script's last words are. The pipe is drained to the end in any case.
fn head_and_tail(mut stream: impl Read) -> String {
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let mut skipped = false;
    let mut chunk = [0; 8192];
    while let Ok(n) = stream.read(&mut chunk) {
        if n == 0 {
            break;
        }
        let mut bytes = &chunk[..n];
        let room = KEPT.saturating_sub(head.len()).min(bytes.len());
        head.extend_from_slice(&bytes[..room]);
        bytes = &bytes[room..];
        tail.extend_from_slice(bytes);
        if tail.len() > 2 * KEPT {
            tail.drain(..tail.len() - KEPT);
            skipped = true;
        }
    }
    let mut text = String::from_utf8_lossy(&head).into_owned();
    if skipped {
        text.push_str("\n[offhost skipped part of Cargo's output]\n");
    }
    text.push_str(&String::from_utf8_lossy(&tail));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_error_output_keeps_its_first_error_and_its_last_words() {
        let noise = "   Compiling noisy v1.0.0\n".repeat(20_000);
        let text = format!("error: first\n{noise}--- stderr\nlast words\n");
        let kept = head_and_tail(text.as_bytes());
        assert!(kept.len() < 4 * KEPT, "{}", kept.len());
        assert!(kept.starts_with("error: first\n"));
        assert!(kept.contains("skipped part"));
        assert!(kept.ends_with("--- stderr\nlast words\n"));
        assert_eq!(head_and_tail("short\n".as_bytes()), "short\n");
    }

    #[test]
    fn default_targets_leave_out_this_computers_system() {
        let targets = default_targets("x86_64-apple-darwin");
        assert_eq!(targets, [DEFAULT_TARGETS[0], DEFAULT_TARGETS[1]]);
        assert_eq!(default_targets("aarch64-unknown-linux-musl").len(), 2);
    }

    #[test]
    fn a_manifest_path_is_found_in_both_forms() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            manifest_path(&args(&["--manifest-path", "a"])).as_deref(),
            Some("a")
        );
        assert_eq!(
            manifest_path(&args(&["--manifest-path=b"])).as_deref(),
            Some("b")
        );
        assert_eq!(manifest_path(&args(&["-p", "x"])), None);
    }

    #[test]
    fn validate_rejects_reserved_and_unsafe_target_names() {
        let too_long = "a".repeat(129);
        for bad in [
            "CON",
            "nul",
            "COM1",
            "lpt9.txt",
            "a..b",
            "target.",
            too_long.as_str(),
        ] {
            let mut req = Request::new(".", "cargo-offhost");
            req.targets.push(bad.into());
            assert!(
                validate(&req).is_err(),
                "expected target '{bad}' to be rejected"
            );
        }
        let mut ok = Request::new(".", "cargo-offhost");
        ok.targets.push("x86_64-pc-windows-msvc".into());
        ok.targets.push("x86_64-unknown-linux-musl".into());
        ok.targets.push("aarch64-apple-ios14.0".into());
        assert!(validate(&ok).is_ok());
    }
}
