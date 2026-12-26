//! The `cargo offhost` command, which also acts as the stand-in tools under their own names.

use std::{ffi::OsString, process::ExitCode};

use offhost::{Outcome, Report, Request, TargetReport, check, standin::Tool};

const HELP: &str = "\
Type-check a Rust project for other platforms, without a C toolchain for them.

Usage: cargo offhost [options] [cargo check options]

Options:
  --target <triple>   Check this platform. Repeat for more. Default: x86-64 Linux, x86-64
                      Windows and Apple silicon macOS, without this computer's system
  --deny-warnings     Count warnings in the project's own code as failures
  --json              Print the report as JSON
  -h, --help          Print this help
  -V, --version       Print the version

Anything else goes to `cargo check`, for example -p <package>, --all-targets, --features,
--locked and --offline.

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
    let mut args = args.into_iter().peekable();
    // Cargo repeats the subcommand's name.
    args.next_if(|argument| argument == "offhost");
    while let Some(argument) = args.next() {
        match argument.to_str() {
            Some("-h" | "--help") => {
                print!("{HELP}");
                return Ok(0);
            }
            Some("-V" | "--version") => {
                println!("offhost {}", env!("CARGO_PKG_VERSION"));
                return Ok(0);
            }
            Some("--json") => json = true,
            Some("--deny-warnings") => request.deny_warnings = true,
            Some("--target") => {
                let target = args.next().ok_or("--target needs a triple")?;
                request.targets.push(triple(&target)?);
            }
            Some(text) if text.starts_with("--target=") => {
                request
                    .targets
                    .push(triple(text["--target=".len()..].as_ref())?);
            }
            Some(text)
                if text.starts_with("--message-format") || text.starts_with("--target-dir") =>
            {
                return Err(format!("{text} is set by offhost and cannot be changed"));
            }
            _ => request.cargo_args.push(argument),
        }
    }
    let report = check(&request).map_err(|error| error.to_string())?;
    if json {
        let text = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
        println!("{text}");
    } else {
        print(&report);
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

fn print(report: &Report) {
    for target in &report.targets {
        for found in &target.diagnostics {
            println!("{}", found.rendered.trim_end());
            println!();
        }
        println!("{}", summary(target));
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
