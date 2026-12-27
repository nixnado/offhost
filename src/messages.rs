//! Reads the JSON lines `cargo check` prints and decides what they mean.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::PathBuf,
};

use serde_json::Value;

use crate::report::{Diagnostic, Outcome, UncheckedReason};

#[derive(Debug, Default)]
pub(crate) struct Seen {
    pub own: Vec<Diagnostic>,
    unique: HashSet<Diagnostic>,
    pub checked: BTreeSet<String>,
    pub scripts: BTreeMap<PathBuf, String>,
    pub reason_code: Option<UncheckedReason>,
    /// The target is this computer's own, so host artifacts are checked for it too.
    native: bool,
    /// A compiler crash or failed link of a host program, which says nothing about the project.
    tool_failure: Option<String>,
    /// Dependencies whose Rust code did not compile.
    pub broken_dependencies: BTreeSet<String>,
    pub finished: Option<bool>,
}

impl Seen {
    pub fn new(native: bool) -> Self {
        Self {
            native,
            ..Self::default()
        }
    }

    /// Takes one line of cargo's output. `members` are the package IDs of the workspace.
    pub fn line(&mut self, line: &str, members: &BTreeSet<String>) {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match value["reason"].as_str() {
            Some("build-finished") => self.finished = value["success"].as_bool(),
            Some("build-script-executed") => {
                if let (Some(out), Some(id)) =
                    (value["out_dir"].as_str(), value["package_id"].as_str())
                {
                    self.scripts.insert(out.into(), package_name(id));
                }
            }
            Some("compiler-artifact") => {
                let target = &value["target"];
                if let (Some(id), Some(kind), Some(name)) = (
                    value["package_id"].as_str(),
                    target["kind"][0].as_str(),
                    target["name"].as_str(),
                ) && members.contains(id)
                    && kind != "custom-build"
                    // Cargo builds procedural macros for this computer, not for the target.
                    && (kind != "proc-macro" || self.native)
                {
                    self.checked
                        .insert(format!("{} {kind} {name}", package_name(id)));
                }
            }
            Some("compiler-message") => self.message(&value, members),
            _ => {}
        }
    }

    fn message(&mut self, value: &Value, members: &BTreeSet<String>) {
        let message = &value["message"];
        let level = match message["level"].as_str() {
            Some("warning") => "warning",
            Some(level) if level.starts_with("error") => "error",
            _ => return,
        };
        let id = value["package_id"].as_str().unwrap_or_default();
        let package = package_name(id);
        if !members.contains(id) {
            if level == "error" {
                self.broken_dependencies.insert(package);
            }
            return;
        }
        let text = |field: &Value| field.as_str().unwrap_or_default().to_owned();
        let spans = message["spans"].as_array();
        let primary = spans.and_then(|spans| spans.iter().find(|s| s["is_primary"] == true));
        // "2 warnings emitted" and "aborting due to" repeat what is already listed.
        if primary.is_none() && message["code"].is_null() && is_summary(&text(&message["message"]))
        {
            return;
        }
        // Only build scripts and macros are linked during a check. Linker errors have no code or
        // location. A compiler crash has its own level, "error: internal compiler error".
        let linked = matches!(
            value["target"]["kind"][0].as_str(),
            Some("custom-build" | "proc-macro")
        );
        let unplaced = primary.is_none() && message["code"].is_null();
        if level == "error" && (message["level"] != "error" || (linked && unplaced)) {
            self.tool_failure
                .get_or_insert_with(|| text(&message["message"]));
            return;
        }
        let found = Diagnostic {
            level: level.to_owned(),
            code: message["code"]["code"].as_str().map(str::to_owned),
            message: text(&message["message"]),
            package,
            file: primary.and_then(|span| span["file_name"].as_str().map(str::to_owned)),
            line: primary
                .and_then(|span| span["line_start"].as_u64())
                .and_then(|line| u32::try_from(line).ok()),
            rendered: text(&message["rendered"]),
        };
        // A library is compiled again for its tests and reports the same thing twice.
        if self.unique.insert(found.clone()) {
            self.own.push(found);
        }
    }

    /// The outcome and, when there is no answer, the reason.
    pub fn judge(
        &mut self,
        succeeded: bool,
        deny_warnings: bool,
        stderr: &str,
    ) -> (Outcome, Option<String>) {
        let has = |level: &str| self.own.iter().any(|found| found.level == level);
        use UncheckedReason::*;
        if has("error") {
            return (Outcome::Failed, None);
        }
        if let Some(failure) = &self.tool_failure {
            self.reason_code = Some(ToolchainFailure);
            let reason = format!("the Rust toolchain on this computer failed: {failure}");
            return (Outcome::Unchecked, Some(reason.chars().take(400).collect()));
        }
        if succeeded && self.finished == Some(true) && self.broken_dependencies.is_empty() {
            if self.checked.is_empty() {
                self.reason_code = Some(NoWorkspaceArtifact);
                return (Outcome::Unchecked, Some("Cargo checked no workspace targets for this platform. Check package selection and required features. Procedural macros are built only for this computer.".into()));
            }
            return if deny_warnings && has("warning") {
                (Outcome::Failed, None)
            } else {
                (Outcome::Passed, None)
            };
        }
        self.reason_code = Some(if !self.broken_dependencies.is_empty() {
            DependencyFailure
        } else if stderr.contains("failed to run custom build command") {
            BuildScriptFailure
        } else {
            IncompleteBuild
        });
        let reason = if self.broken_dependencies.is_empty() {
            stopped_by(stderr)
        } else {
            let names: Vec<_> = self.broken_dependencies.iter().cloned().collect();
            format!(
                "the Rust code of a dependency does not compile with stand-in tools: {}",
                names.join(", ")
            )
        };
        (Outcome::Unchecked, Some(reason))
    }
}

fn is_summary(message: &str) -> bool {
    message.starts_with("aborting due to")
        || message.ends_with("warning emitted")
        || message.ends_with("warnings emitted")
}

/// `path+file:///a/b#name@1.0.0`, `path+file:///a/name#1.0.0` and registry forms give the name.
fn package_name(id: &str) -> String {
    let (source, fragment) = id.rsplit_once('#').unwrap_or(("", id));
    match fragment.split_once('@') {
        Some((name, _)) => name.to_owned(),
        None if fragment.starts_with(|c: char| c.is_ascii_digit()) => {
            source.rsplit('/').next().unwrap_or(fragment).to_owned()
        }
        None => fragment.to_owned(),
    }
}

/// `text` without terminal colors, which `CARGO_TERM_COLOR=always` or `--color always` add even
/// when nothing here is a terminal. CI often sets the first.
pub(crate) fn plain(text: &str) -> String {
    let mut parts = text.split("\u{1b}[");
    let mut kept = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        // A sequence ends at its first letter.
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        kept.push_str(end.map_or("", |end| &part[end + 1..]));
    }
    kept
}

/// The first line of cargo's own explanation, with the build script's last words when there are any.
fn stopped_by(stderr: &str) -> String {
    let error = stderr
        .lines()
        .find(|line| line.starts_with("error"))
        .unwrap_or("cargo stopped without saying why")
        .trim_start_matches("error: ");
    let detail = stderr
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("--- stderr"))
        .skip(1)
        .map(str::trim)
        .find(|line| {
            !line.is_empty() && !line.starts_with("thread '") && !line.starts_with("note:")
        });
    let reason = match detail {
        Some(detail) => format!("{error}: {detail}"),
        None => error.to_owned(),
    };
    reason.chars().take(400).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "path+file:///w/app#0.1.0";

    fn seen(lines: &[Value]) -> Seen {
        let members = BTreeSet::from([OWN.to_owned()]);
        let mut seen = Seen::default();
        for line in lines {
            seen.line(&line.to_string(), &members);
        }
        seen
    }

    fn message(id: &str, level: &str) -> Value {
        serde_json::json!({"reason": "compiler-message", "package_id": id, "message": {
            "level": level, "message": "mismatched types", "code": {"code": "E0308"},
            "rendered": "text", "spans": [{"is_primary": true, "file_name": "src/lib.rs", "line_start": 7}]}})
    }

    fn finished(success: bool) -> Value {
        serde_json::json!({"reason": "build-finished", "success": success})
    }

    #[test]
    fn an_error_in_the_project_fails_and_is_listed_once() {
        let mut seen = seen(&[
            message(OWN, "error"),
            message(OWN, "error"),
            finished(false),
        ]);
        assert_eq!(seen.judge(false, false, ""), (Outcome::Failed, None));
        assert_eq!(seen.own.len(), 1);
        assert_eq!(seen.own[0].package, "app");
        assert_eq!(seen.own[0].line, Some(7));
    }

    #[test]
    fn a_compiler_crash_is_no_answer_but_does_not_hide_an_error() {
        let crash = message(OWN, "error: internal compiler error");
        let mut crashed = seen(&[crash.clone(), finished(false)]);
        assert_eq!(crashed.judge(false, false, "").0, Outcome::Unchecked);
        assert_eq!(crashed.reason_code, Some(UncheckedReason::ToolchainFailure));
        let mut both = seen(&[crash, message(OWN, "error"), finished(false)]);
        assert_eq!(both.judge(false, false, "").0, Outcome::Failed);
    }

    #[test]
    fn an_error_in_a_dependency_is_no_answer_about_the_project() {
        let id = "registry+https://github.com/rust-lang/crates.io-index#zlib@1.2.3";
        let mut seen = seen(&[message(id, "error"), finished(false)]);
        let (outcome, reason) = seen.judge(false, false, "");
        assert_eq!(outcome, Outcome::Unchecked);
        assert!(reason.unwrap().ends_with(": zlib"));
        assert!(seen.own.is_empty());
    }

    #[test]
    fn warnings_fail_only_when_denied() {
        let mut seen = seen(&[
            message(OWN, "warning"),
            serde_json::json!({"reason":"compiler-artifact","package_id":OWN,"target":{"name":"app","kind":["lib"]}}),
            finished(true),
        ]);
        assert_eq!(seen.judge(true, false, "").0, Outcome::Passed);
        assert_eq!(seen.judge(true, true, "").0, Outcome::Failed);
        assert_eq!(seen.judge(false, true, "").0, Outcome::Unchecked);
    }

    #[test]
    fn silence_and_broken_output_are_never_a_pass() {
        assert_eq!(seen(&[]).judge(true, false, "").0, Outcome::Unchecked);
        assert_eq!(
            seen(&[finished(true)]).judge(false, false, "").0,
            Outcome::Unchecked
        );
        let mut broken = Seen::default();
        broken.line("{not json", &BTreeSet::new());
        assert_eq!(broken.judge(true, false, "").0, Outcome::Unchecked);
    }

    #[test]
    fn colors_are_removed_and_other_text_is_kept() {
        let colored = "\u{1b}[1m\u{1b}[91merror\u{1b}[0m: a[0] is \u{1b}[38;5;9mred\u{1b}[0m\n";
        assert_eq!(plain(colored), "error: a[0] is red\n");
        assert_eq!(plain("cut \u{1b}[1"), "cut ");
    }

    #[test]
    fn a_stopped_build_script_is_named_with_its_own_words() {
        let stderr = "   Compiling x\nerror: failed to run custom build command for `x-sys v1.0.0`\n\n\
                      Caused by:\n  --- stderr\n\n  thread 'main' panicked at build.rs:1:1:\n  no headers for x\n";
        assert_eq!(
            stopped_by(stderr),
            "failed to run custom build command for `x-sys v1.0.0`: no headers for x"
        );
    }
}
