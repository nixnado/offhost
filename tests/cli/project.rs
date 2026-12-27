use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

pub const LINUX: &str = "x86_64-unknown-linux-gnu";
pub const WINDOWS: &str = "x86_64-pc-windows-msvc";

/// Linux and Windows, without this computer's own system.
pub fn other_systems() -> Vec<&'static str> {
    let mut targets = vec![LINUX, WINDOWS];
    if cfg!(target_os = "linux") {
        targets.remove(0);
    } else if cfg!(windows) {
        targets.remove(1);
    }
    targets
}

/// A package named `app`, with others beside it.
pub struct Project {
    folder: tempfile::TempDir,
}

pub struct Run {
    pub code: i32,
    pub text: String,
}

impl Run {
    pub fn target(&self, at: usize) -> serde_json::Value {
        let report: serde_json::Value = serde_json::from_str(&self.text).expect(&self.text);
        report["targets"][at].clone()
    }
}

impl Project {
    pub fn new(dependencies: &str, source: &str) -> Self {
        let project = Self {
            folder: tempfile::tempdir().unwrap(),
        };
        project.package("app", dependencies, source);
        project
    }

    pub fn package(&self, name: &str, dependencies: &str, source: &str) {
        self.write(
            &format!("{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 [dependencies]\n{dependencies}\n[workspace]\n"
            ),
        );
        self.write(&format!("{name}/src/lib.rs"), source);
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    pub fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn run(&self, program: &str, args: &[&str]) -> Output {
        self.run_with(program, args, &[])
    }

    fn run_with(&self, program: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(program)
            .args(args)
            .envs(env.iter().copied())
            .current_dir(self.path("app"))
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .output()
            .unwrap()
    }

    pub fn cargo(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO"), args)
    }

    pub fn offhost(&self, args: &[&str]) -> Run {
        self.offhost_with(args, &[])
    }

    /// Runs offhost with these variables added to its environment.
    pub fn offhost_with(&self, args: &[&str], env: &[(&str, &str)]) -> Run {
        let args = [&["offhost", "--json"], args].concat();
        let output = self.run_with(env!("CARGO_BIN_EXE_cargo-offhost"), &args, env);
        let text = if output.stdout.is_empty() {
            output.stderr
        } else {
            output.stdout
        };
        Run {
            code: output.status.code().unwrap(),
            text: String::from_utf8(text).unwrap(),
        }
    }
}
