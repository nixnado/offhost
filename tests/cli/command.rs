//! Runs the real command on small projects, offline. The targets for Linux and Windows must be
//! installed: `rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc`.

use crate::project::{LINUX, Project, WINDOWS, other_systems};

#[cfg(unix)]
#[test]
fn preprocessor_preserves_absolute_source_paths() {
    let dir = tempfile::tempdir().unwrap();
    let cc = dir.path().join("cc");
    std::fs::copy(env!("CARGO_BIN_EXE_cargo-offhost"), &cc).unwrap();
    let output = std::process::Command::new(cc)
        .env("OFFHOST_HOST_CC", "/bin/echo")
        .args(["-E", "/UOLD", "/DVALUE=1", "/Iinc", "/Users/me/sample.c"])
        .output()
        .unwrap();
    assert!(output.status.success());
    // GNU echo consumes the leading -E, while BSD echo prints it.
    let args = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        args.strip_prefix("-E ").unwrap_or(&args).trim_end(),
        "-UOLD -DVALUE=1 -Iinc /Users/me/sample.c"
    );
}

#[test]
fn only_the_openssl_version_probe_gets_a_version_without_a_host_compiler() {
    let project = Project::new("openssl-sys = { path = \"../openssl-sys\" }", "");
    project.package("openssl-sys", "", "");
    project.write(
        "openssl-sys/build/expando.c",
        r#"
#include <openssl/opensslv.h>
#define NEW_VERSION(a,b,c) RUST_VERSION_NEW_OPENSSL_##a##_##b##_##c
NEW_VERSION(OPENSSL_VERSION_MAJOR, OPENSSL_VERSION_MINOR, OPENSSL_VERSION_PATCH)
"#,
    );
    project.write(
        "openssl-sys/build.rs",
        r#"
use std::{env, process::Command};
fn main() {
    let target = env::var("TARGET").unwrap().replace('-', "_");
    let cc = env::var_os(format!("CC_{target}")).unwrap();
    let headers = env::var(format!("{}_OPENSSL_INCLUDE_DIR", target.to_uppercase())).unwrap();
    let probe = |path: &str| {
        Command::new(&cc)
            .env("OFFHOST_HOST_CC", "missing-offhost-test-compiler")
            .args(["-E", "-I", path, "build/expando.c"]).output().unwrap()
    };
    assert!(!probe(&format!("{headers}-other")).status.success());
    for inputs in [
        &["-include", "build/expando.c", "missing.c"][..],
        &["build/expando.c", "missing.c"],
        &["other/build/expando.c"],
    ] {
        let result = Command::new(&cc)
            .env("OFFHOST_HOST_CC", "missing-offhost-test-compiler")
            .args(["-E", "-I", &headers]).args(inputs).output().unwrap();
        assert!(!result.status.success(), "{inputs:?}");
    }
    let version = probe(&headers);
    assert!(version.status.success());
    assert_eq!(String::from_utf8(version.stdout).unwrap().trim(), "RUST_VERSION_NEW_OPENSSL_3_0_0");
}
"#,
    );
    for target in other_systems() {
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 0, "{}", run.text);
        assert_eq!(
            run.target(0)["stand_ins_by_package"]["openssl-sys"],
            serde_json::json!(["openssl 3.0"])
        );
    }
}

#[test]
fn an_unreadable_record_of_stand_ins_is_no_answer_but_hides_no_error() {
    // The build script uses the C stand-ins and leaves a line offhost cannot read.
    let corrupted = |source: &str| {
        let project = Project::new("native = { path = \"../native\" }", source);
        native(&project);
        let build = NATIVE_BUILD.replace(
            "fn main() {",
            "fn main() {\n    use std::io::Write;\n    \
             std::fs::OpenOptions::new().append(true).create(true)\
             .open(env::var(\"OFFHOST_LOG\").unwrap()).unwrap()\
             .write_all(b\"not json\\n\").unwrap();",
        );
        project.write("native/build.rs", &build);
        let run = project.offhost(&["--target", other_systems()[0]]);
        (project, run)
    };
    let (project, run) = corrupted("");
    assert_eq!(run.code, 2, "{}", run.text);
    assert_eq!(run.target(0)["outcome"], "unchecked");
    assert_eq!(run.target(0)["reason_code"], "unreadable_evidence");
    // Cargo does not run the build script again, so the record is still missing.
    let again = project.offhost(&["--target", other_systems()[0]]);
    assert_eq!(again.code, 2, "{}", again.text);
    assert_eq!(again.target(0)["reason_code"], "unreadable_evidence");
    let (_, run) = corrupted("pub const BAD: u8 = false;");
    assert_eq!(run.code, 1, "{}", run.text);
    assert_eq!(run.target(0)["outcome"], "failed");
}

#[test]
fn a_damaged_cache_of_stand_ins_is_no_answer_until_its_folder_is_deleted() {
    let project = Project::new("native = { path = \"../native\" }", "");
    native(&project);
    let target = other_systems()[0];
    let used = serde_json::json!(["C archiver", "C compiler"]);
    let check = || project.offhost(&["--target", target]);
    let folder = project.path(&format!("app/target/offhost/{target}"));
    let cache = folder.join("stand-ins.json");
    assert_eq!(check().target(0)["stand_ins"], used);
    let intact = std::fs::read(&cache).unwrap();
    for damaged in [&b"garbage"[..], &intact[..intact.len() / 2], b""] {
        std::fs::write(&cache, damaged).unwrap();
        for _ in 0..2 {
            let run = check();
            assert_eq!(run.code, 2, "{}", run.text);
            assert_eq!(run.target(0)["reason_code"], "unreadable_evidence");
            let reason = run.target(0)["reason"].as_str().unwrap().to_owned();
            assert!(reason.contains("stand-ins.json"), "{reason}");
            assert!(reason.contains("delete"), "{reason}");
        }
    }
    // The control: the intact cache passes, and so does a check that follows the advice.
    std::fs::write(&cache, intact).unwrap();
    assert_eq!(check().target(0)["stand_ins"], used);
    std::fs::write(&cache, "garbage").unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let run = check();
    assert_eq!(run.code, 0, "{}", run.text);
    assert_eq!(run.target(0)["stand_ins"], used);
}

#[test]
fn an_interrupted_check_does_not_lose_the_record_of_stand_ins() {
    let project = Project::new("native = { path = \"../native\" }", "");
    native(&project);
    // The project's own build script waits, so the check can be stopped after `native` is done.
    project.write(
        "app/build.rs",
        r#"
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::write(folder.join("started"), "").unwrap();
    for _ in 0..600 {
        if folder.join("go").exists() { return; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
"#,
    );
    let target = other_systems()[0];
    let folder = project.path(&format!("app/target/offhost/{target}"));
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_cargo-offhost"))
        .args(["offhost", "--target", target])
        .current_dir(project.path("app"))
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let ready = || {
        project.path("app/started").exists()
            && std::fs::read_to_string(folder.join("stand-ins.log"))
                .is_ok_and(|log| log.contains("C archiver"))
    };
    let begun = std::time::Instant::now();
    while !ready() && begun.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let was_ready = ready();
    child.kill().unwrap();
    child.wait().unwrap();
    project.write("app/go", "");
    assert!(was_ready, "the build scripts did not run");
    // Cargo itself may outlive offhost. The next check waits for its build folder.
    for _ in 0..2 {
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 0, "{}", run.text);
        assert_eq!(
            run.target(0)["stand_ins_by_package"]["native"],
            serde_json::json!(["C archiver", "C compiler"])
        );
    }
}

#[test]
fn verbose_and_response_file_calls_still_write_their_outputs() {
    let project = Project::new("", "");
    project.write("app/a.c", "int a;\n");
    project.write(
        "app/build.rs",
        r#"
use std::{env, fs, process::Command};
fn main() {
    let target = env::var("TARGET").unwrap().replace('-', "_");
    let out = env::var("OUT_DIR").unwrap();
    let run = |name: &str, args: &[&str]| {
        let done = Command::new(env::var(format!("{name}_{target}")).unwrap()).args(args).output().unwrap();
        assert!(done.status.success(), "{name} {args:?}");
        String::from_utf8(done.stdout).unwrap()
    };
    let file = |name: &str| format!("{out}/{name}");
    // Alone, `-v` asks for the version. This is no use of the compiler.
    assert!(run("CC", &["-v"]).contains("clang version"));
    if env::var_os("CARGO_FEATURE_COMPILE").is_none() { return; }
    run("CC", &["-v", "-c", "a.c", "-o", &file("v.o")]);
    assert!(fs::exists(file("v.o")).unwrap(), "no object with -v");
    let quoted = |path: &str| format!("\"{}\"", path.replace('\\', "\\\\"));
    fs::write(file("cc.rsp"), format!("-c a.c\n-o {}", quoted(&file("a b.o")))).unwrap();
    run("CC", &[&format!("@{}", file("cc.rsp"))]);
    assert!(fs::exists(file("a b.o")).unwrap(), "no object with a response file");
    fs::write(file("ar.rsp"), format!("cq {} a.o", quoted(&file("liba.a")))).unwrap();
    run("AR", &[&format!("@{}", file("ar.rsp"))]);
    assert!(fs::exists(file("liba.a")).unwrap(), "no archive with a response file");
    // Not a response file, although it starts like one.
    run("CC", &["a.o", "-install_name", "@rpath/a.dylib", "-o", &file("a.dylib")]);
    assert!(fs::exists(file("a.dylib")).unwrap());
}
"#,
    );
    let manifest = std::fs::read_to_string(project.path("app/Cargo.toml")).unwrap();
    project.write(
        "app/Cargo.toml",
        &format!("{manifest}[features]\ncompile = []\n"),
    );
    for target in other_systems() {
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 0, "{}", run.text);
        assert_eq!(run.target(0)["stand_ins"], serde_json::json!([]));
        let run = project.offhost(&["--target", target, "--features", "compile"]);
        assert_eq!(run.code, 0, "{}", run.text);
        assert_eq!(
            run.target(0)["stand_ins"],
            serde_json::json!(["C archiver", "C compiler"])
        );
    }
}

#[test]
fn a_failed_host_preprocessor_says_why() {
    let project = Project::new("", "");
    project.write("app/a.c", "#include <offhost-missing-header.h>\n");
    project.write(
        "app/build.rs",
        r#"
fn main() {
    let target = std::env::var("TARGET").unwrap().replace('-', "_");
    let cc = std::env::var(format!("CC_{target}")).unwrap();
    let done = std::process::Command::new(cc).args(["-E", "a.c"]).status().unwrap();
    if !done.success() { std::process::exit(1); }
}
"#,
    );
    // Any program that fails with a message will do, so no C compiler is needed.
    let run = project.offhost_with(
        &["--target", other_systems()[0]],
        &[("OFFHOST_HOST_CC", "rustc")],
    );
    assert_eq!(run.code, 2, "{}", run.text);
    assert_eq!(run.target(0)["reason_code"], "build_script_failure");
    let reason = run.target(0)["reason"].as_str().unwrap().to_owned();
    assert!(reason.contains("error: "), "{reason}");
    assert!(!reason.contains("host preprocessing failed"), "{reason}");
}

#[test]
fn a_manifest_path_selects_another_project() {
    let project = Project::new("", "");
    project.package("other", "", "pub const BAD: u8 = false;");
    let target = other_systems()[0];
    assert_eq!(project.offhost(&["--target", target]).code, 0);
    let path = "../other/Cargo.toml";
    for args in [
        &["--manifest-path", path][..],
        &["--manifest-path=../other/Cargo.toml"],
    ] {
        let run = project.offhost(&[&["--target", target], args].concat());
        assert_eq!(run.code, 1, "{}", run.text);
        assert_eq!(run.target(0)["diagnostics"][0]["package"], "other");
    }
}

#[test]
fn offhost_variables_from_the_callers_environment_are_ignored() {
    let project = Project::new("", "");
    project.write(
        "app/build.rs",
        r#"
fn main() {
    println!("cargo:rerun-if-env-changed=OFFHOST_PREPROCESSING");
    let cc = std::env::var_os(format!("CC_{}", std::env::var("TARGET").unwrap().replace('-', "_"))).unwrap();
    let out = std::process::Command::new(cc)
        .env("OFFHOST_HOST_CC", "missing-offhost-test-compiler")
        .args(["-E", "detect_compiler_family.c"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
"#,
    );
    let target = other_systems()[0];
    let control = project.offhost_with(&["--target", target], &[]);
    assert_eq!(control.code, 0, "{}", control.text);
    let inherited = [
        ("OFFHOST_PREPROCESSING", "1"),
        ("OFFHOST_HOST_PATH", "/nowhere"),
    ];
    let run = project.offhost_with(&["--target", target], &inherited);
    assert_eq!(run.code, 0, "{}", run.text);
}

#[test]
fn a_nested_preprocessor_stops_before_starting_another_compiler() {
    let dir = tempfile::tempdir().unwrap();
    let cc = dir
        .path()
        .join(format!("cc{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_cargo-offhost"), &cc).unwrap();
    let mut command = std::process::Command::new(cc);
    command
        .arg("-E")
        .env_remove("OFFHOST_LOG")
        .env_remove("OFFHOST_PREPROCESSING")
        .env("OFFHOST_HOST_CC", dir.path().join("missing"));
    let unknown = command.output().unwrap();
    assert!(!unknown.status.success());
    let first = command.arg("detect_compiler_family.c").output().unwrap();
    assert!(first.status.success());
    assert_eq!(String::from_utf8_lossy(&first.stdout).trim(), "clang");
    let nested = command.env("OFFHOST_PREPROCESSING", "1").output().unwrap();
    assert!(!nested.status.success());
    assert!(String::from_utf8_lossy(&nested.stderr).contains("recursive offhost preprocessor"));
}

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
        assert_eq!(
            report["stand_ins_by_package"]["native"],
            report["stand_ins"]
        );
        // The second run does not start the build script again and still says what was assumed.
        assert_eq!(
            project.offhost(&["--target", target]).target(0)["stand_ins_by_package"]["native"],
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
    // CI often asks Cargo for color, which must not hide why it stopped.
    for color in ["never", "always"] {
        let run = project.offhost_with(
            &["--target", other_systems()[0]],
            &[("CARGO_TERM_COLOR", color)],
        );
        assert_eq!(run.code, 2, "{}", run.text);
        let reason = run.target(0)["reason"].as_str().unwrap().to_owned();
        assert!(
            reason.starts_with("failed to run custom build command for `native")
                && reason.contains("needs a real sysroot")
                && !reason.contains('\u{1b}'),
            "{color}: {reason}"
        );
    }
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
fn custom_cargo_directories_keep_real_intermediates_separate() {
    let project = Project::new("native = { path = \"../native\" }", "");
    native(&project);
    project.write(
        "app/.cargo/config.toml",
        "[build]\ntarget-dir = 'output files'\nbuild-dir = 'intermediates'\n",
    );
    let target = other_systems()[0];
    let run = project.offhost(&["--offline", "--target", target]);
    assert_eq!(run.code, 0, "{}", run.text);
    assert!(project.path("app/output files/offhost").is_dir());
    assert!(!project.path("app/intermediates").exists());

    let plain = project.cargo(&["check", "--offline", "--target", target]);
    assert!(!plain.status.success());
    assert!(project.path("app/intermediates").is_dir());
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

#[test]
fn skipped_binary_is_not_a_pass() {
    let project = Project::new("", "");
    project.write(
        "app/Cargo.toml",
        r#"[package]
name="app"
version="0.1.0"
edition="2024"
autolib=false
[features]
app=[]
[[bin]]
name="app"
required-features=["app"]
"#,
    );
    project.write(
        "app/src/main.rs",
        r#"compile_error!("broken"); fn main() {}"#,
    );
    let target = other_systems()[0];
    assert_eq!(
        project
            .offhost(&["--target", target, "--features", "app"])
            .code,
        1
    );
    let skipped = project.offhost(&["--target", target]);
    assert_eq!(skipped.code, 2, "{}", skipped.text);
    assert_eq!(skipped.target(0)["reason_code"], "no_workspace_artifact");
}

#[test]
fn replacing_a_build_script_retires_its_assumptions() {
    let project = Project::new("", "");
    project.write("app/build.rs", NATIVE_BUILD);
    let args = ["--target", other_systems()[0]];
    let first = project.offhost(&args);
    assert_eq!(first.code, 0, "{}", first.text);
    assert_eq!(first.target(0)["stand_ins"].as_array().unwrap().len(), 2);
    project.write("app/build.rs", "fn main() {}");
    let changed = project.offhost(&args);
    assert_eq!(changed.code, 0, "{}", changed.text);
    assert_eq!(changed.target(0)["stand_ins"], serde_json::json!([]));
    assert_eq!(
        changed.target(0)["stand_ins_by_package"],
        serde_json::json!({})
    );
}

#[test]
fn library_rejects_directory_and_target_overrides_before_starting_cargo() {
    let project = Project::new("", "");
    let mut request =
        offhost::Request::new(project.path("app"), env!("CARGO_BIN_EXE_cargo-offhost"));
    for option in [
        "--target-dir=outside",
        "--target=x",
        "--config=build.build-dir='outside'",
        "--message-format=short",
    ] {
        request.cargo_args = vec![option.into()];
        assert!(offhost::check(&request).is_err(), "{option}");
    }
    request.cargo_args.clear();
    request.targets = vec!["../outside".into()];
    assert!(offhost::check(&request).is_err());
    assert!(!project.path("app/target").exists());
}

#[test]
fn concurrent_checks_share_only_complete_results() {
    let project = Project::new("", "");
    project.write("app/build.rs", NATIVE_BUILD);
    let args = ["--target", other_systems()[0]];
    std::thread::scope(|scope| {
        let first = scope.spawn(|| project.offhost(&args));
        let second = project.offhost(&args);
        for run in [first.join().unwrap(), second] {
            assert_eq!(run.code, 0, "{}", run.text);
            let report = run.target(0);
            assert_eq!(report["checked"], serde_json::json!(["app lib app"]));
            assert_eq!(
                report["stand_ins"],
                serde_json::json!(["C archiver", "C compiler"])
            );
        }
    });
}

#[test]
fn denied_warning_does_not_hide_a_stopped_build() {
    let project = Project::new("", "");
    project.write(
        "app/build.rs",
        r#"fn main() { let unused = 1; panic!("no headers"); }"#,
    );
    let args = ["--target", other_systems()[0], "--deny-warnings"];
    let run = project.offhost(&args);
    assert_eq!(run.code, 2, "{}", run.text);
    assert_eq!(run.target(0)["reason_code"], "build_script_failure");
    assert_eq!(run.target(0)["diagnostics"][0]["level"], "warning");
}

#[cfg(windows)]
#[test]
fn windows_junctions_are_rejected_inside_the_tool_tree() {
    let project = Project::new("", "");
    let root = project.path(&format!("app/target/offhost/{LINUX}"));
    std::fs::create_dir_all(&root).unwrap();
    project.write("outside/cc.exe", "preserve");
    let junction = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "New-Item -ItemType Junction -Path tools -Target $env:TEST_DIRECTORY -ErrorAction Stop",
        ])
        .env("TEST_DIRECTORY", project.path("outside"))
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(junction.status.success(), "{junction:?}");
    let run = project.offhost(&["--target", LINUX]);
    assert_eq!(run.code, 2, "{}", run.text);
    assert!(
        run.text.contains("refusing redirected path"),
        "{}",
        run.text
    );
    assert_eq!(
        std::fs::read_to_string(project.path("outside/cc.exe")).unwrap(),
        "preserve"
    );
    std::fs::remove_dir(root.join("tools")).unwrap();
    assert_eq!(project.offhost(&["--target", LINUX]).code, 0);
}

#[cfg(unix)]
#[test]
fn a_symlink_cannot_redirect_the_tool_directory() {
    let project = Project::new("", "");
    let target = other_systems()[0];
    let root = project.path(&format!("app/target/offhost/{target}"));
    std::fs::create_dir_all(&root).unwrap();
    project.write("outside/cc", "preserve");
    std::os::unix::fs::symlink(project.path("outside"), root.join("tools")).unwrap();
    let run = project.offhost(&["--target", target]);
    assert_eq!(run.code, 2, "{}", run.text);
    assert_eq!(
        std::fs::read_to_string(project.path("outside/cc")).unwrap(),
        "preserve"
    );
}

#[test]
fn explain_lists_only_active_native_dependencies() {
    let project = Project::new("native = { path = \"../native\", optional = true }", "");
    native(&project);
    let target = other_systems()[0];
    for _ in 0..2 {
        let run = std::process::Command::new(env!("CARGO_BIN_EXE_cargo-offhost"))
            .current_dir(project.path("app"))
            .env_remove("CARGO_TARGET_DIR")
            .args([
                "--target",
                target,
                "--explain",
                "--offline",
                "--features",
                "native",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8(run.stdout).unwrap();
        assert!(
            run.status.success()
                && text.contains("checked: app lib app")
                && text.contains("native used C archiver, C compiler"),
            "{text}"
        );
    }
    let run = project.offhost(&["--target", target]);
    assert_eq!(run.code, 0, "{}", run.text);
    assert_eq!(run.target(0)["stand_ins"], serde_json::json!([]));
}

#[test]
fn installed_libraries_and_cmake_are_simulated_only_for_the_target() {
    let project = Project::new("found = { path = \"../found\" }", "");
    project.package("found", "", "");
    project.write(
        "found/build.rs",
        r#"
use std::{env, process::Command};
fn main() {
    let under = |name: &str| env::var(name).unwrap().replace('-', "_");
    let (target, host) = (under("TARGET"), under("HOST"));
    assert!(env::var_os(format!("PKG_CONFIG_{host}")).is_none(), "host pkg-config changed");
    let tool = |name: &str| env::var(format!("{name}_{target}")).expect("no tool for the target");
    let run = |name: &str, args: &[&str]| {
        let out = Command::new(tool(name)).args(args).output().unwrap();
        assert!(out.status.success(), "{name} {args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    assert_eq!(run("PKG_CONFIG", &["--modversion", "libfoo >= 1.2"]), "1.2");
    assert_eq!(run("PKG_CONFIG", &["--modversion", "libfoo > 1.0"]), "1.0.1");
    assert_eq!(run("PKG_CONFIG", &["--libs", "--cflags", "libfoo"]), "");
    // A value after an option is not a library.
    for option in ["--variable", "--atleast-version", "--define-variable"] {
        run("PKG_CONFIG", &[option, "value", "libfoo"]);
    }
    run("PKG_CONFIG", &["--atleast-pkgconfig-version", "0.9"]);
    assert!(run("CMAKE", &["--version"]).starts_with("cmake version 3."));
    run("CMAKE", &["-S", ".", "-B", "build"]);
}
"#,
    );
    for target in other_systems() {
        let plain = project.cargo(&["check", "--offline", "--target", target]);
        assert!(!plain.status.success(), "the control needs no stand-ins");
        let run = project.offhost(&["--offline", "--target", target]);
        assert_eq!(run.code, 0, "{}", run.text);
        assert_eq!(
            run.target(0)["stand_ins_by_package"]["found"],
            serde_json::json!(["cmake", "pkg-config libfoo"])
        );
    }
}

#[test]
fn a_resource_script_needs_no_platform_headers_but_c_code_still_does() {
    let project = Project::new("", "");
    // The steps `embed-resource` takes: name the compiler, expand the script, compile it.
    project.write(
        "app/build.rs",
        r#"
use std::{env, fs, process::{Command, Output}};
fn main() {
    let target = env::var("TARGET").unwrap().replace('-', "_");
    let run = |name: &str, args: &[&str]| -> Output {
        Command::new(env::var(format!("{name}_{target}")).unwrap()).args(args).output().unwrap()
    };
    let named = run("RC", &["-V", "/?"]);
    assert!(String::from_utf8(named.stdout).unwrap().contains("Resource Converter"));
    println!("cargo::rerun-if-env-changed=OFFHOST_TEST_SOURCE");
    let source = env::var("OFFHOST_TEST_SOURCE").unwrap();
    let expanded = run("CC", &["-Xclang", "-xc", "-DRC_INVOKED", "-E", "--", &source]);
    assert!(expanded.status.success(), "could not expand {source}");
    assert_eq!(expanded.stdout, fs::read(&source).unwrap());
    let out = env::var("OUT_DIR").unwrap() + "/a.res";
    assert!(run("RC", &["/fo", &out, "--", &source]).status.success());
    assert!(fs::exists(out).unwrap());
}
"#,
    );
    let text = "#include <offhost-missing-header.h>\n";
    project.write("app/a.rc", text);
    project.write("app/a.c", text);
    let target = other_systems()[0];
    let check = |source| {
        project.offhost_with(
            &["--offline", "--target", target],
            &[("OFFHOST_TEST_SOURCE", source)],
        )
    };
    let run = check("a.rc");
    assert_eq!(run.code, 0, "{}", run.text);
    assert_eq!(
        run.target(0)["stand_ins"],
        serde_json::json!(["resource compiler"])
    );
    // The control: headers missing from C code are never waved through, nor is a missing script.
    for source in ["a.c", "missing.rc"] {
        let run = check(source);
        assert_eq!(run.code, 2, "{source}: {}", run.text);
        assert_eq!(run.target(0)["reason_code"], "build_script_failure");
        assert!(run.text.contains(&format!("could not expand {source}")));
    }
}

#[cfg(unix)]
#[test]
fn a_resource_compiler_is_found_on_path_only_for_windows() {
    let project = Project::new("", "");
    // The step `winresource` takes.
    project.write(
        "app/build.rs",
        r#"
fn main() {
    let out = std::env::var("OUT_DIR").unwrap() + "/main_res.res";
    let run = std::process::Command::new("llvm-rc").args([&format!("/fo{out}"), "a.rc"]).status();
    assert!(run.expect("no llvm-rc").success());
    assert!(std::fs::exists(out).unwrap());
}
"#,
    );
    let run = project.offhost(&["--offline", "--target", WINDOWS]);
    assert_eq!(run.code, 0, "{}", run.text);
    assert_eq!(
        run.target(0)["stand_ins"],
        serde_json::json!(["resource compiler"])
    );
    // The control: this computer's own target gets the real tool, or none.
    let host = offhost::host_triple(&project.path("app")).unwrap();
    let native = project.offhost(&["--offline", "--target", &host]);
    assert_eq!(native.target(0)["stand_ins"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn unexpected_programs_cannot_enter_the_host_search_path() {
    let project = Project::new("", "");
    project.write(
        &format!("app/target/offhost/{WINDOWS}/tools/path/rustc"),
        "unexpected",
    );
    let run = project.offhost(&["--target", WINDOWS]);
    assert_eq!(run.code, 2, "{}", run.text);
    assert!(run.text.contains("unexpected program"));
}

#[cfg(unix)]
#[test]
fn host_build_dependencies_keep_their_assembler_and_resource_compiler() {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new("", "");
    project.package("helper", "", "");
    project.write(
        "app/Cargo.toml",
        r#"[package]
name="app"
version="0.1.0"
edition="2024"
[build-dependencies]
helper={path="../helper"}
"#,
    );
    project.write("app/build.rs", "fn main() {}");
    project.write(
        "helper/build.rs",
        r#"fn main() {
        for (tool, flag) in [("nasm", "-v"), ("llvm-rc", "/?")] {
            let result = std::process::Command::new(tool).arg(flag).output().unwrap();
            assert_eq!(result.stdout, b"host", "{tool}");
        }
    }"#,
    );
    for tool in ["bin/nasm", "bin/llvm-rc"] {
        project.write(tool, "#!/bin/sh\nprintf host\n");
        std::fs::set_permissions(project.path(tool), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    let path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(project.path("bin")).chain(std::env::split_paths(&path)),
    )
    .unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_cargo-offhost"))
        .current_dir(project.path("app"))
        .env_remove("CARGO_TARGET_DIR")
        .env("PATH", path)
        .args(["--target", WINDOWS, "--offline"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );
}

#[test]
fn identical_errors_are_printed_once_with_both_platforms() {
    let project = Project::new("", "pub const N: u32 = \"x\";");
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_cargo-offhost"))
        .current_dir(project.path("app"))
        .env_remove("CARGO_TARGET_DIR")
        .args(["--target", LINUX, "--target", WINDOWS, "--offline"])
        .output()
        .unwrap();
    let text = String::from_utf8(run.stdout).unwrap();
    assert_eq!(run.status.code(), Some(1), "{text}");
    assert!(
        text.contains(&format!("app on {LINUX}, {WINDOWS}")),
        "{text}"
    );
    assert_eq!(text.matches("error[E0308]").count(), 1, "{text}");
    assert_eq!(text.matches("does not pass").count(), 2, "{text}");
}

#[test]
fn overlapping_targets_check_each_workspace_once_and_preserve_errors() {
    let project = Project::new("", "#[cfg(windows)] const BAD: u8 = false;");
    let run = project.offhost(&[
        "--workspace",
        "--parallel",
        "2",
        "--target",
        LINUX,
        "--target",
        LINUX,
        "--target",
        WINDOWS,
    ]);
    assert_eq!(run.code, 1, "{}", run.text);
    assert_eq!(run.target(0)["outcome"], "passed");
    assert_eq!(run.target(1)["outcome"], "failed");
    assert!(run.target(2).is_null());
}

#[test]
fn architecture_presets_include_all_systems_even_when_a_target_is_missing() {
    let project = Project::new("", "#[cfg(windows)] const BAD: u8 = false;");
    let run = project.offhost(&["--arch", "x86_64", "--arch", "arm64", "--parallel", "2"]);
    assert_eq!(run.code, 1, "{}", run.text);
    assert_eq!(run.target(0)["outcome"], "passed");
    assert_eq!(run.target(1)["outcome"], "failed");
    assert_eq!(run.target(2)["target"], "x86_64-apple-darwin");
    assert_eq!(run.target(3)["target"], "aarch64-unknown-linux-gnu");
    assert_eq!(run.target(4)["target"], "aarch64-pc-windows-msvc");
    assert_eq!(run.target(5)["target"], "aarch64-apple-darwin");
    assert_eq!(project.offhost(&["--arch", "invalid"]).code, 2);
    // The attached forms select the same targets.
    let attached = project.offhost(&["--arch=x86_64", "--arch=arm64", "--parallel=2"]);
    assert_eq!(attached.code, 1, "{}", attached.text);
    for at in 0..6 {
        assert_eq!(attached.target(at)["target"], run.target(at)["target"]);
    }
    assert_eq!(project.offhost(&["--parallel=4"]).code, 2);
}

#[test]
fn parallel_checks_preserve_order_and_do_not_hide_errors() {
    let project = Project::new("", "#[cfg(windows)] const BAD:u8 = false;");
    let run = project.offhost(&["--parallel", "2", "--target", WINDOWS, "--target", LINUX]);
    assert_eq!(run.code, 1, "{}", run.text);
    assert_eq!(run.target(0)["target"], WINDOWS);
    assert_eq!(run.target(0)["outcome"], "failed");
    assert_eq!(run.target(1)["target"], LINUX);
    assert_eq!(run.target(1)["outcome"], "passed");
    for bad in ["0", "4", "-1", "no"] {
        assert_eq!(project.offhost(&["--parallel", bad]).code, 2);
    }
    assert_eq!(project.offhost(&["--watch"]).code, 2);
}

#[test]
fn clippy_finds_a_lint_that_check_allows() {
    let project = Project::new(
        "",
        "#![deny(clippy::bool_comparison)]\npub fn f(x:bool)->bool { x == true }",
    );
    let target = other_systems()[0];
    assert_eq!(project.offhost(&["--target", target]).code, 0);
    let run = project.offhost(&["--clippy", "--target", target]);
    assert_eq!(run.code, 1, "{}", run.text);
    assert_eq!(
        run.target(0)["diagnostics"][0]["code"],
        "clippy::bool_comparison"
    );
}

#[test]
fn options_after_a_double_dash_go_to_the_compiler() {
    let project = Project::new("", "pub fn f(x:bool)->bool { x == true }");
    let target = other_systems()[0];
    let run = project.offhost(&["--clippy", "--target", target]);
    assert_eq!(run.code, 0, "the lint only warns: {}", run.text);
    let denied = project.offhost(&["--clippy", "--target", target, "--", "-D", "warnings"]);
    assert_eq!(denied.code, 1, "{}", denied.text);
    // Offhost does not take an option of its own from the compiler's part, and does not
    // refuse a reserved Cargo option there.
    for option in ["--deny-warnings", "--config=x"] {
        let run = project.offhost(&["--clippy", "--target", target, "--", option]);
        assert_eq!(run.code, 2, "{option}: {}", run.text);
        assert_eq!(
            run.target(0)["outcome"],
            "unchecked",
            "{option}: {}",
            run.text
        );
    }
}

#[test]
fn watch_recovers_after_an_edit_and_reports_editor_locations() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::mpsc,
        time::Duration,
    };
    // A module folder named `target` is source, not build output.
    let project = Project::new("", "mod target;");
    project.write("app/src/target/mod.rs", "");
    let mut child = Command::new(env!("CARGO_BIN_EXE_cargo-offhost"))
        .current_dir(project.path("app"))
        .env_remove("CARGO_TARGET_DIR")
        .args([
            "--offline",
            "--watch",
            "--short",
            "--target",
            other_systems()[0],
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line.replace('\\', "/")).is_err() {
                break;
            }
        }
    });
    let wait = |needle: &str| {
        let start = std::time::Instant::now();
        while let Ok(line) =
            rx.recv_timeout(Duration::from_secs(30).saturating_sub(start.elapsed()))
        {
            if line.contains(needle) {
                return true;
            }
            if start.elapsed() >= Duration::from_secs(30) {
                break;
            }
        }
        false
    };
    let initial = wait(": compiles");
    project.write("app/src/target/mod.rs", "pub const BAD:u8=false;");
    let failed = initial && wait("src/target/mod.rs:1: error:");
    project.write("app/src/target/mod.rs", "pub const GOOD:u8=42;");
    let recovered = failed && wait(": compiles");
    let _ = child.kill();
    child.wait().unwrap();
    assert!(
        recovered,
        "initial={initial} failed={failed} recovered={recovered}"
    );
}

#[test]
fn a_missing_host_linker_is_no_answer() {
    let project = Project::new("", "");
    let args = ["--target", other_systems()[0]];
    project.write("app/build.rs", "fn main() {}");
    let host = offhost::host_triple(&project.path("app")).unwrap();
    project.write(
        "app/.cargo/config.toml",
        &format!("[target.{host}]\nlinker = \"missing-offhost-test-linker\"\n"),
    );
    let run = project.offhost(&args);
    assert_eq!(run.code, 2, "{}", run.text);
    assert_eq!(run.target(0)["reason_code"], "toolchain_failure");
    assert!(
        run.target(0)["reason"]
            .as_str()
            .unwrap()
            .contains("missing-offhost-test-linker")
    );
    // The project's own mistake in the same build script is still a failure.
    project.write("app/build.rs", "fn main() { let _: u32 = \"x\"; }");
    assert_eq!(project.offhost(&args).code, 1);
    project.write("app/build.rs", "fn main() {}");
    std::fs::remove_file(project.path("app/.cargo/config.toml")).unwrap();
    assert_eq!(project.offhost(&args).code, 0);
}

#[test]
fn a_macro_built_only_for_this_computer_is_not_a_pass_elsewhere() {
    let target = other_systems()[0];
    let system = if target == LINUX { "linux" } else { "windows" };
    let source = format!("#[cfg(target_os = \"{system}\")]\npub const N: u32 = \"x\";");
    let project = Project::new("", &source);
    let manifest = std::fs::read_to_string(project.path("app/Cargo.toml")).unwrap();
    // The control is the same source as an ordinary library.
    assert_eq!(project.offhost(&["--target", target]).code, 1);
    project.write(
        "app/Cargo.toml",
        &format!("{manifest}[lib]\nproc-macro = true\n"),
    );
    let run = project.offhost(&["--target", target]);
    assert_eq!(run.code, 2, "{}", run.text);
    assert_eq!(run.target(0)["reason_code"], "no_workspace_artifact");
    // On this computer the macro really is compiled for the target.
    let host = offhost::host_triple(&project.path("app")).unwrap();
    let native = project.offhost(&["--target", &host]);
    assert_eq!(native.code, 0, "{}", native.text);
}
