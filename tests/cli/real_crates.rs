//! Published crates that need C code. These download them, so they run only when asked:
//! `cargo test --test cli -- --ignored`.

use crate::project::{Project, other_systems};

fn passes(dependency: &str, targets: &[&str]) {
    let project = Project::new(dependency, "");
    for target in targets {
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 0, "{dependency} for {target}: {}", run.text);
    }
}

#[test]
#[ignore = "downloads crates"]
fn openssl_default_and_vendored_features() {
    passes("openssl = \"0.10\"", &other_systems());
    passes(
        "openssl = { version = \"0.10\", features = [\"vendored\"] }",
        &other_systems(),
    );
}

#[test]
#[ignore = "downloads crates"]
fn cryptography_and_compression() {
    passes(
        "aws-lc-rs = \"1\"\nring = \"0.17\"\nzstd = \"0.13\"\nlibgit2-sys = \"0.18\"",
        &other_systems(),
    );
}

#[test]
#[ignore = "downloads crates"]
fn libraries_built_with_cmake() {
    passes(
        "libz-sys = { version = \"1\", features = [\"zlib-ng\"], default-features = false }",
        &other_systems(),
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
#[ignore = "downloads crates"]
fn a_linux_desktop_library_found_with_pkg_config() {
    passes("gtk = \"0.18\"", &[crate::project::LINUX]);
}

#[cfg(not(windows))]
fn builds_resources(build: &str, script: &str) {
    use crate::project::WINDOWS;
    let project = Project::new("", "");
    let manifest = std::fs::read_to_string(project.path("app/Cargo.toml")).unwrap();
    project.write(
        "app/Cargo.toml",
        &format!("{manifest}[build-dependencies]\n{build}\n"),
    );
    project.write("app/build.rs", &format!("fn main() {{ {script} }}"));
    project.write(
        "app/a.rc",
        "#include <windows.h>\n1 VERSIONINFO\nBEGIN\nEND\n",
    );
    let run = project.offhost(&["--target", WINDOWS]);
    assert_eq!(run.code, 0, "{build}: {}", run.text);
    let used = &run.target(0)["stand_ins_by_package"]["app"];
    assert!(
        used.as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool == "resource compiler")),
        "{build}: {used}"
    );
}

#[cfg(not(windows))]
#[test]
#[ignore = "downloads crates"]
fn windows_resources() {
    builds_resources(
        "embed-resource = \"3\"",
        "embed_resource::compile(\"a.rc\", embed_resource::NONE).manifest_required().unwrap();",
    );
    builds_resources(
        "winresource = \"0.1\"",
        "winresource::WindowsResource::new().set_resource_file(\"a.rc\").compile().unwrap();",
    );
}
