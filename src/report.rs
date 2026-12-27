//! What a check found, in a form other programs can read.

use serde::{Deserialize, Serialize};

/// The version of the JSON form of [`Report`]. It changes when a reader would have to.
pub const FORMAT: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub format: u32,
    pub targets: Vec<TargetReport>,
}

/// Machine-readable reason for an incomplete check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UncheckedReason {
    MissingTarget,
    ToolchainFailure,
    NoWorkspaceArtifact,
    DependencyFailure,
    BuildScriptFailure,
    IncompleteBuild,
    /// The record of which stand-ins ran could not be read.
    UnreadableEvidence,
}

/// The answer for one platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The Rust code of the chosen packages compiles for the target.
    Passed,
    /// The project's own Rust code does not compile, or warns when warnings are denied.
    Failed,
    /// No answer: something other than the project's own Rust code stopped the check.
    Unchecked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetReport {
    pub target: String,
    pub outcome: Outcome,
    /// Why there is no answer. Set only when the outcome is [`Outcome::Unchecked`].
    pub reason: Option<String>,
    pub reason_code: Option<UncheckedReason>,
    /// Workspace targets reported by Cargo, including fresh artifacts.
    pub checked: Vec<String>,
    /// Errors and warnings in the project's own packages.
    pub diagnostics: Vec<Diagnostic>,
    /// The stand-ins build scripts used, so a reader can see what was assumed.
    pub stand_ins: Vec<String>,
    /// Stand-ins attributed to completed build scripts by Cargo package name.
    pub stand_ins_by_package: std::collections::BTreeMap<String, Vec<String>>,
    pub elapsed_ms: u64,
}

impl TargetReport {
    pub fn errors(&self) -> usize {
        self.count("error")
    }

    pub fn warnings(&self) -> usize {
        self.count("warning")
    }

    fn count(&self, level: &str) -> usize {
        self.diagnostics
            .iter()
            .filter(|found| found.level == level)
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Diagnostic {
    /// `error` or `warning`.
    pub level: String,
    pub code: Option<String>,
    pub message: String,
    pub package: String,
    /// The primary location, relative to the workspace when the compiler reports it that way.
    pub file: Option<String>,
    pub line: Option<u32>,
    /// The compiler's own text, without color.
    pub rendered: String,
}

impl Report {
    /// The worst outcome: a known failure first, then a missing answer.
    pub fn outcome(&self) -> Outcome {
        let has = |outcome| self.targets.iter().any(|target| target.outcome == outcome);
        if has(Outcome::Failed) {
            Outcome::Failed
        } else if has(Outcome::Unchecked) || self.targets.is_empty() {
            Outcome::Unchecked
        } else {
            Outcome::Passed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(outcome: Outcome) -> TargetReport {
        TargetReport {
            target: "t".into(),
            outcome,
            reason: None,
            reason_code: None,
            checked: vec![],
            diagnostics: vec![],
            stand_ins: vec![],
            stand_ins_by_package: Default::default(),
            elapsed_ms: 0,
        }
    }

    #[test]
    fn a_report_passes_only_when_every_target_passed() {
        let report = |outcomes: &[Outcome]| Report {
            format: FORMAT,
            targets: outcomes.iter().copied().map(target).collect(),
        };
        use Outcome::*;
        assert_eq!(report(&[Passed, Passed]).outcome(), Passed);
        assert_eq!(report(&[Passed, Unchecked]).outcome(), Unchecked);
        assert_eq!(report(&[Unchecked, Failed]).outcome(), Failed);
        assert_eq!(
            report(&[]).outcome(),
            Unchecked,
            "nothing checked is no pass"
        );
    }
}
