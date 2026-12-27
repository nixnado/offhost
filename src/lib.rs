//! Type-check a Rust project for platforms other than this computer's, without a C toolchain for
//! them.
//!
//! A dependency's build script can stop `cargo check --target` before it reaches your code.
//! Offhost supplies stand-in tools for supported native dependencies so the Rust compiler
//! can check the selected targets. Host build scripts and procedural macros still run.
//!
//! A pass means the Rust code compiles for the target. It does not mean the C code compiles, that
//! the program links, or that it runs. When offhost cannot reach an answer it says
//! [`Outcome::Unchecked`], never a pass.
//!
//! Like `cargo check`, this runs the build scripts and procedural macros of the project and its
//! dependencies. Run it in a sandbox if you do not trust them.

mod check;
mod environment;
mod evidence;
mod messages;
mod watch;
pub use watch::watch;
pub mod report;
pub mod standin;

// The example in the README is compiled as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use check::{DEFAULT_TARGETS, Error, Request, check, default_targets, host_triple};
pub use report::{Diagnostic, Outcome, Report, TargetReport, UncheckedReason};
