//! Runs `cargo check` for each target with the stand-ins in place.

use std::{
    collections::{BTreeMap, BTreeSet},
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
    messages::Seen,
    report::{FORMAT, Outcome, Report, TargetReport},
    standin::{HEADERS, LOG, TOOLS, Tool},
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
}

impl Request {
    pub fn new(project: impl Into<PathBuf>, program: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
            program: program.into(),
            targets: vec![],
            cargo_args: vec![],
            deny_warnings: false,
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

/// Checks the project for every target, one after the other.
pub fn check(request: &Request) -> Result<Report, Error> {
    let host = host_triple(&request.project)?;
    let workspace = workspace(request)?;
    let targets = if request.targets.is_empty() {
        default_targets(&host)
    } else {
        request.targets.clone()
    };
    let targets = targets
        .iter()
        .map(|target| check_one(request, &workspace, &host, target))
        .collect::<Result<_, _>>()?;
    Ok(Report {
        format: FORMAT,
        targets,
    })
}

struct Workspace {
    members: BTreeSet<String>,
    /// offhost's own folder. Nothing here may be used by a real build.
    folder: PathBuf,
}

fn workspace(request: &Request) -> Result<Workspace, Error> {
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
        members,
        folder: Path::new(folder).join("offhost"),
    })
}

fn manifest_path(args: &[OsString]) -> Option<String> {
    let mut args = args.iter().filter_map(|argument| argument.to_str());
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
        let text = String::from_utf8_lossy(&result.stderr);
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
    let report = |outcome, reason, diagnostics, stand_ins| TargetReport {
        target: target.to_owned(),
        outcome,
        reason,
        diagnostics,
        stand_ins,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    };
    if !installed(&request.project, target) {
        let reason = format!(
            "the standard library for this target is not installed; run `rustup target add {target}`"
        );
        return Ok(report(Outcome::Unchecked, Some(reason), vec![], vec![]));
    }
    let folder = workspace.folder.join(target);
    fs::create_dir_all(&folder).map_err(|error| Error::Io(folder.clone(), error))?;
    let log = folder.join("stand-ins.log");
    let mut command = Command::new(rust_tool("cargo"));
    command
        .arg("check")
        .args(["--message-format", "json", "--target", target])
        .args(&request.cargo_args)
        .current_dir(&request.project)
        .env("CARGO_TARGET_DIR", &folder)
        // Newer cargo can keep intermediate files elsewhere, where a real build would find them.
        .env("CARGO_BUILD_BUILD_DIR", &folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if target != host {
        command.envs(stand_ins(&request.program, workspace, target, &log)?);
    }
    let start = |error| Error::Rust(format!("cargo did not start: {error}"));
    let mut child = command.spawn().map_err(start)?;
    let errors = child.stderr.take().map(|mut stream| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            // A read that fails leaves a shorter explanation, never a different outcome.
            let _ = stream.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    });
    let mut seen = Seen::default();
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
        .unwrap_or_default();
    let (outcome, reason) = seen.judge(succeeded, request.deny_warnings, &stderr);
    Ok(report(outcome, reason, seen.own, used(&log)))
}

fn installed(project: &Path, target: &str) -> bool {
    ask(
        "rustc",
        project,
        &["--print", "target-libdir", "--target", target],
    )
    .is_ok_and(|folder| Path::new(folder.trim()).is_dir())
}

fn used(log: &Path) -> Vec<String> {
    let text = fs::read_to_string(log).unwrap_or_default();
    let lines: BTreeSet<_> = text.lines().map(str::to_owned).collect();
    lines.into_iter().collect()
}

/// Sets up the stand-ins and gives the variables that point build scripts for `target` at them.
/// Every variable names the target, so build scripts and macros for this computer keep its tools.
fn stand_ins(
    program: &Path,
    workspace: &Workspace,
    target: &str,
    log: &Path,
) -> Result<BTreeMap<OsString, OsString>, Error> {
    let tools = workspace.folder.join("tools");
    let path = tools.join("path");
    let headers = tools.join("openssl/include");
    let libraries = tools.join("openssl/lib");
    let suffix = std::env::consts::EXE_SUFFIX;
    let place = |file: PathBuf| place(program, &file).map(|()| file);

    let mut env = BTreeMap::new();
    let mut set = |name: String, value: OsString| {
        env.insert(OsString::from(name), value);
    };
    let under = target.replace(['-', '.'], "_");
    let upper = under.to_uppercase();
    for (tool, name) in TOOLS {
        let variables: &[&str] = match tool {
            Tool::Compiler => &["CC", "CXX"],
            Tool::Archiver => &["AR", "RANLIB"],
            Tool::Resources => &["RC"],
            Tool::Cmake => &["CMAKE"],
            Tool::PkgConfig => &["PKG_CONFIG"],
            // Found on PATH, below.
            Tool::Assembler | Tool::Linker => continue,
        };
        let file = place(tools.join(format!("{name}{suffix}")))?.into_os_string();
        for variable in variables {
            set(format!("{variable}_{under}"), file.clone());
        }
    }
    set(format!("PKG_CONFIG_ALLOW_CROSS_{under}"), "1".into());
    // Without a choice, CMake's helper looks for Visual Studio.
    set(format!("CMAKE_GENERATOR_{under}"), "Ninja".into());
    // Build scripts for this target look for these on PATH: the assembler by itself, and the
    // linker when they run rustc for a Windows program. No build for this computer uses either.
    if target.ends_with("-msvc") && !cfg!(windows) {
        place(path.join("link.exe"))?;
        place(path.join("nasm"))?;
        let rest = std::env::var_os("PATH").unwrap_or_default();
        let all = std::iter::once(path).chain(std::env::split_paths(&rest));
        let all = std::env::join_paths(all)
            .map_err(|_| Error::Rust("the build folder's path cannot be put on PATH".into()))?;
        set("PATH".into(), all);
    }
    openssl(&headers, &libraries)?;
    set(format!("{upper}_OPENSSL_NO_VENDOR"), "1".into());
    set(
        format!("{upper}_OPENSSL_INCLUDE_DIR"),
        headers.clone().into(),
    );
    set(format!("{upper}_OPENSSL_LIB_DIR"), libraries.into());
    set(HEADERS.into(), headers.into());
    set(LOG.into(), log.into());
    Ok(env)
}

/// Makes `file` run `program`.
fn place(program: &Path, file: &Path) -> Result<(), Error> {
    let failed = |error| Error::Io(file.to_owned(), error);
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
        _ => {}
    }
    #[cfg(unix)]
    let placed = std::os::unix::fs::symlink(program, file);
    #[cfg(not(unix))]
    let placed = fs::copy(program, file).map(|_| ());
    placed.map_err(failed)
}

/// Headers and libraries that say OpenSSL 3.0 is installed. Its Rust bindings only read the
/// version and which features are switched off.
fn openssl(headers: &Path, libraries: &Path) -> Result<(), Error> {
    let folder = headers.join("openssl");
    let version = "#define OPENSSL_VERSION_MAJOR 3\n#define OPENSSL_VERSION_MINOR 0\n\
                   #define OPENSSL_VERSION_PATCH 0\n#define OPENSSL_VERSION_NUMBER 0x30000000L\n\
                   #define OPENSSL_VERSION_STR \"3.0.0\"\n#define OPENSSL_FULL_VERSION_STR \"3.0.0\"\n";
    let mut files = vec![
        (folder.join("opensslv.h"), version),
        (
            folder.join("opensslconf.h"),
            "#define OPENSSL_CONFIGURED_API 30000\n",
        ),
    ];
    for name in ["libssl.a", "libcrypto.a", "libssl.lib", "libcrypto.lib"] {
        files.push((libraries.join(name), "!<arch>\n"));
    }
    for folder in [folder.as_path(), libraries] {
        fs::create_dir_all(folder).map_err(|error| Error::Io(folder.to_owned(), error))?;
    }
    for (file, content) in files {
        // A new time on an unchanged file would make cargo run build scripts again.
        if fs::read(&file).is_ok_and(|now| now == content.as_bytes()) {
            continue;
        }
        fs::write(&file, content).map_err(|error| Error::Io(file, error))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
