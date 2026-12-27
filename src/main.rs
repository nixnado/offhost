//! The `cargo offhost` command, which also acts as the stand-in tools under their own names.

use std::{collections::HashMap, ffi::OsString, process::ExitCode};

use offhost::{Outcome, Report, Request, TargetReport, check, standin::Tool};

const HELP: &str = "\
Type-check a Rust project for other platforms, without a C toolchain for them.

Usage: cargo offhost [clippy] [options] [cargo check options] [-- compiler options]

Options:
  --target <triple>   Check this platform. Repeat for more. Default: x86-64 Linux, x86-64
                      Windows and Apple silicon macOS, without this computer's system
  --arch <name>       Linux GNU, Windows MSVC and macOS for arm64 or x86_64 (repeatable)
  --parallel <n>      Check up to 1, 2 or 3 targets at once (default 1)
  --watch             Repeat after workspace edits until interrupted
  --short             Print file:line diagnostics for editors
  clippy, --clippy    Run cargo clippy instead of cargo check
  --deny-warnings     Count warnings in the project's own code as failures
  --explain           List workspace targets checked and assumptions
  --json              Print the report as JSON
  -h, --help          Print this help
  -V, --version       Print the version

Anything else goes to `cargo check`, for example -p <package>, --all-targets, --features,
--locked and --offline. Everything after -- goes to the compiler unread, as with cargo clippy.

Exit code: 0 every platform passed, 1 the project does not compile for one, 2 no answer for one.

A pass covers the Rust code only: not C code, linking or running. This runs build scripts and
macros, as `cargo check` does.
";

fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let program = args.next().unwrap_or_default();
    let args: Vec<OsString> = args.collect();
    if let Some(tool) = Tool::named(&program) {
        return ExitCode::from(u8::try_from(tool.run(&args)).unwrap_or(1));
    }
    match command(args) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

fn command(args: Vec<OsString>) -> Result<u8, String> {
    let project = std::env::current_dir().map_err(|error| error.to_string())?;
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut request = Request::new(project, program);
    let mut json = false;
    let mut watch = false;
    let mut short = false;
    let mut explain = false;
    let mut args = args.into_iter().peekable();
    // Cargo repeats the subcommand's name.
    args.next_if(|argument| argument == "offhost");
    request.clippy = args.next_if(|a| a == "clippy").is_some();
    while let Some(argument) = args.next() {
        // Options that take a value accept it attached with `=` as well, as Cargo's do.
        let text = argument.to_str();
        let (name, mut inline) = match text.and_then(|text| text.split_once('=')) {
            Some((name @ ("--target" | "--arch" | "--parallel"), value)) => {
                (Some(name), Some(OsString::from(value)))
            }
            _ => (text, None),
        };
        let mut value = || inline.take().or_else(|| args.next());
        match name {
            // The rest belongs to the compiler, even where it looks like an offhost option.
            Some("--") => {
                request.cargo_args.push(argument);
                request.cargo_args.extend(args.by_ref());
                break;
            }
            Some("-h" | "--help") => {
                print!("{HELP}");
                return Ok(0);
            }
            Some("-V" | "--version") => {
                println!("offhost {}", env!("CARGO_PKG_VERSION"));
                return Ok(0);
            }
            Some("--watch") => watch = true,
            Some("--short") => short = true,
            Some("--clippy") => request.clippy = true,
            Some("--arch") => {
                let arch = match value().as_deref().and_then(|a| a.to_str()) {
                    Some("arm64" | "aarch64") => "aarch64",
                    Some("x86_64") => "x86_64",
                    _ => return Err("--arch expects arm64 or x86_64".into()),
                };
                for platform in ["unknown-linux-gnu", "pc-windows-msvc", "apple-darwin"] {
                    request.targets.push(format!("{arch}-{platform}"));
                }
            }
            Some("--parallel") => {
                request.parallel = value()
                    .and_then(|n| n.to_str()?.parse().ok())
                    .ok_or("--parallel expects 1, 2 or 3")?
            }
            Some("--explain") => explain = true,
            Some("--json") => json = true,
            Some("--deny-warnings") => request.deny_warnings = true,
            Some("--target") => {
                let target = value().ok_or("--target needs a triple")?;
                request.targets.push(triple(&target)?);
            }
            _ => request.cargo_args.push(argument),
        }
    }
    if json && (watch || short) {
        return Err("--json cannot be combined with --watch or --short".into());
    }
    if watch {
        return offhost::watch(&request, |result| match result {
            Ok(report) => print(&report, explain, short),
            Err(error) => eprintln!("error: {error}"),
        })
        .map(|()| 0)
        .map_err(|e| e.to_string());
    }
    let report = check(&request).map_err(|error| error.to_string())?;
    if json {
        let text = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
        println!("{text}");
    } else {
        print(&report, explain, short);
    }
    Ok(match report.outcome() {
        Outcome::Passed => 0,
        Outcome::Failed => 1,
        Outcome::Unchecked => 2,
    })
}

fn triple(value: &std::ffi::OsStr) -> Result<String, String> {
    value
        .to_str()
        .filter(|text| !text.is_empty() && !text.starts_with('-') && !text.contains(['/', '\\']))
        .map(str::to_owned)
        .ok_or_else(|| "--target needs a triple such as x86_64-pc-windows-msvc".to_owned())
}

fn print(report: &Report, explain: bool, short: bool) {
    // Preserve Cargo's order and show identical diagnostics once across platforms.
    let mut affected = HashMap::new();
    for target in &report.targets {
        for found in &target.diagnostics {
            affected
                .entry(found)
                .or_insert_with(Vec::new)
                .push(target.target.as_str());
        }
    }
    for target in &report.targets {
        for found in &target.diagnostics {
            if let Some(platforms) = affected.remove(found) {
                if short && let (Some(file), Some(line)) = (&found.file, found.line) {
                    println!(
                        "{file}:{line}: {}: {} [{}]",
                        found.level,
                        found.message.replace(['\n', '\r'], " "),
                        platforms.join(", ")
                    );
                    continue;
                }
                if report.targets.len() > 1 {
                    println!("{} on {}", found.package, platforms.join(", "));
                }
                println!("{}", found.rendered.trim_end());
                println!();
            }
        }
    }
    for target in &report.targets {
        println!("{}", summary(target));
        if explain {
            for item in &target.checked {
                println!("  checked: {item}");
            }
            for (package, tools) in &target.stand_ins_by_package {
                println!("  {package} used {}", tools.join(", "));
            }
            println!("  native compilation, linking and execution are unverified");
        }
        if !target.stand_ins.is_empty() {
            println!("  stand-ins: {}", target.stand_ins.join(", "));
        }
    }
}

fn summary(target: &TargetReport) -> String {
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let warnings = target.warnings();
    let detail = match target.outcome {
        Outcome::Passed if warnings == 0 => "compiles".to_owned(),
        Outcome::Passed => format!("compiles, {}", count(warnings, "warning")),
        Outcome::Failed => format!(
            "does not pass, {}, {}",
            count(target.errors(), "error"),
            count(warnings, "warning")
        ),
        Outcome::Unchecked => {
            format!(
                "NOT CHECKED: {}",
                target.reason.as_deref().unwrap_or("no reason given")
            )
        }
    };
    let seconds = target.elapsed_ms as f64 / 1000.0;
    format!("{}: {detail} ({seconds:.1}s)", target.target)
}
