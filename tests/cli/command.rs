//! Runs the real command on small projects, offline. The targets for Linux and Windows must be
//! installed: `rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc`.

use crate::project::{LINUX, Project, WINDOWS, other_systems};

/// Needs a C compiler and archiver for the target, checks what they wrote, and checks that the
/// tools of this computer were left alone.
const NATIVE_BUILD: &str = r##"
use std::{env, path::Path, process::Command};
fn main() {
    let target = env::var("TARGET").unwrap();
    let host = env::var("HOST").unwrap();
    let under = |t: &str| t.replace('-', "_");
    assert!(env::var_os(format!("CC_{}", under(&host))).is_none(), "host compiler changed");
    let tool = |name: &str| env::var(format!("{name}_{}", under(&target))).expect("no C toolchain for the target");
    let out = env::var("OUT_DIR").unwrap();
    let (object, library) = (format!("{out}/a.o"), format!("{out}/liba.a"));
    std::fs::write(format!("{out}/a.c"), "#include <only_there.h>\n").unwrap();
    let run = |program: String, args: &[&str]| assert!(Command::new(program).args(args).status().unwrap().success());
    run(tool("CC"), &["-c", &format!("{out}/a.c"), "-o", &object]);
    run(tool("AR"), &["cq", &library, &object]);
    assert!(Path::new(&object).is_file() && Path::new(&library).is_file());
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=a");
}
"##;

fn native(project: &Project) {
    project.package("native", "", "pub fn n() -> u32 { 1 }");
    project.write("native/build.rs", NATIVE_BUILD);
}

#[test]
fn a_project_with_c_code_passes_where_plain_cargo_check_stops() {
    let project = Project::new(
        "native = { path = \"../native\" }",
        "pub fn f() -> u32 { native::n() }",
    );
    native(&project);
    for target in other_systems() {
        let plain = project.cargo(&["check", "--target", target]);
        assert!(!plain.status.success(), "the control needs no C toolchain");
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 0, "{}", run.text);
        let report = run.target(0);
        assert_eq!(report["outcome"], "passed");
        assert_eq!(
            report["stand_ins"],
            serde_json::json!(["C archiver", "C compiler"])
        );
        // The second run does not start the build script again and still says what was assumed.
        assert_eq!(
            project.offhost(&["--target", target]).target(0)["stand_ins"],
            report["stand_ins"]
        );
    }
}

#[test]
fn code_only_another_platform_compiles_is_checked() {
    let source = "#[cfg(target_os = \"linux\")]\npub const N: u32 = \"x\";\n\
                  #[cfg(windows)]\npub const N: u32 = \"x\";\n\
                  #[cfg(target_os = \"macos\")]\npub const N: u32 = \"x\";\n";
    let project = Project::new("", source);
    for target in other_systems() {
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 1, "{}", run.text);
        let report = run.target(0);
        assert_eq!(report["outcome"], "failed");
        assert_eq!(report["diagnostics"][0]["code"], "E0308");
        let line = if target == LINUX {
            2
        } else if target == WINDOWS {
            4
        } else {
            6
        };
        assert_eq!(report["diagnostics"][0]["line"], line);
    }
}

#[test]
fn a_mistake_in_the_tests_is_found_only_when_they_are_included() {
    let project = Project::new("", "#[test]\nfn t() { let _: u32 = \"x\"; }\n");
    let target = other_systems()[0];
    assert_eq!(project.offhost(&["--target", target]).code, 0);
    assert_eq!(
        project.offhost(&["--target", target, "--all-targets"]).code,
        1
    );
}

#[test]
fn warnings_fail_only_when_denied() {
    let project = Project::new("", "pub fn f() { let mut a = 1; let _ = a; }");
    let target = other_systems()[0];
    let run = project.offhost(&["--target", target]);
    assert_eq!(
        (run.code, run.target(0)["diagnostics"][0]["code"].as_str()),
        (0, Some("unused_mut"))
    );
    assert_eq!(
        project
            .offhost(&["--target", target, "--deny-warnings"])
            .code,
        1
    );
}

#[test]
fn a_build_script_that_stops_is_no_answer() {
    let project = Project::new("native = { path = \"../native\" }", "");
    project.package("native", "", "");
    project.write(
        "native/build.rs",
        "fn main() { panic!(\"needs a real sysroot\") }",
    );
    let run = project.offhost(&["--target", other_systems()[0]]);
    assert_eq!(run.code, 2, "{}", run.text);
    let reason = run.target(0)["reason"].as_str().unwrap().to_owned();
    assert!(
        reason.contains("native") && reason.contains("needs a real sysroot"),
        "{reason}"
    );
}

#[test]
fn a_dependency_that_does_not_compile_is_no_answer() {
    let project = Project::new("other = { path = \"../other\" }", "");
    project.package("other", "", "pub const N: u32 = \"x\";");
    let run = project.offhost(&["--target", other_systems()[0]]);
    assert_eq!(run.code, 2, "{}", run.text);
    assert!(
        run.target(0)["reason"]
            .as_str()
            .unwrap()
            .ends_with(": other")
    );
}

#[test]
fn a_target_that_is_not_installed_is_no_answer_and_hides_no_failure() {
    let project = Project::new(
        "",
        "#[cfg(not(target_os = \"none\"))]\npub const N: u32 = \"x\";",
    );
    let missing = "sparc64-unknown-linux-gnu";
    let run = project.offhost(&["--target", missing]);
    assert_eq!(run.code, 2);
    assert!(
        run.target(0)["reason"]
            .as_str()
            .unwrap()
            .contains(&format!("rustup target add {missing}"))
    );
    let both = project.offhost(&["--target", missing, "--target", other_systems()[0]]);
    assert_eq!(both.code, 1);
}

#[test]
fn a_real_build_never_sees_the_stand_ins_output() {
    let project = Project::new("native = { path = \"../native\" }", "");
    native(&project);
    let target = other_systems()[0];
    assert_eq!(project.offhost(&["--target", target]).code, 0);
    let made: Vec<_> = std::fs::read_dir(project.path("app/target"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with('.') && name != "CACHEDIR.TAG")
        .collect();
    assert_eq!(made, ["offhost"]);
    let plain = project.cargo(&["check", "--target", target]);
    assert!(
        !plain.status.success(),
        "a plain check used the stand-ins' files"
    );
}

#[test]
fn a_build_script_can_build_a_windows_program() {
    if cfg!(windows) {
        return;
    }
    let project = Project::new("native = { path = \"../native\" }", "");
    project.package("native", "", "");
    project.write(
        "native/build.rs",
        r##"
        fn main() {
            let out = std::env::var("OUT_DIR").unwrap();
            std::fs::write(format!("{out}/h.rs"), "fn main() {}").unwrap();
            let status = std::process::Command::new(std::env::var("RUSTC").unwrap())
                .args(["--target", &std::env::var("TARGET").unwrap(), "-o"])
                .arg(format!("{out}/h.exe")).arg(format!("{out}/h.rs")).status().unwrap();
            assert!(status.success() && std::path::Path::new(&format!("{out}/h.exe")).is_file());
        }"##,
    );
    let run = project.offhost(&["--target", WINDOWS]);
    assert_eq!(run.code, 0, "{}", run.text);
    assert_eq!(run.target(0)["stand_ins"], serde_json::json!(["linker"]));
}

#[test]
fn options_offhost_sets_itself_and_broken_projects_are_refused() {
    let project = Project::new("", "");
    for arguments in [
        &["--message-format=short"][..],
        &["--target-dir", "x"],
        &["--target"],
        &["--target", "../x"],
    ] {
        let run = project.offhost(arguments);
        assert_eq!(run.code, 2, "{arguments:?}");
        assert!(run.text.starts_with("error: "), "{}", run.text);
    }
    project.write("app/Cargo.toml", "not toml");
    assert_eq!(project.offhost(&[]).code, 2);
}
