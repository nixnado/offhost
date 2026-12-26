//! Published crates that need C code. These download them, so they run only when asked:
//! `cargo test --test cli -- --ignored`.

use crate::project::{LINUX, Project, WINDOWS, other_systems};

fn passes(dependency: &str, targets: &[&str]) {
    let project = Project::new(dependency, "");
    for target in targets {
        let run = project.offhost(&["--target", target]);
        assert_eq!(run.code, 0, "{dependency} for {target}: {}", run.text);
    }
}

#[test]
#[ignore = "downloads crates"]
fn openssl_installed_and_built_from_source() {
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

#[test]
#[ignore = "downloads crates"]
fn a_linux_desktop_library_found_with_pkg_config() {
    if !cfg!(target_os = "linux") {
        passes("gtk = \"0.18\"", &[LINUX]);
    }
}

#[test]
#[ignore = "downloads crates"]
fn windows_resources() {
    if !cfg!(windows) {
        let project = Project::new("", "");
        project.write("app/build.rs", "fn main() { embed_resource::compile(\"a.rc\", embed_resource::NONE).manifest_optional().unwrap(); }");
        project.write("app/a.rc", "1 VERSIONINFO\nBEGIN\nEND\n");
        project.write("app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[build-dependencies]\nembed-resource = \"3\"\n");
        let run = project.offhost(&["--target", WINDOWS]);
        assert_eq!(run.code, 0, "{}", run.text);
    }
}
