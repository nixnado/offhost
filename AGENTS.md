# AGENTS.md

offhost type-checks Rust for other platforms by giving build scripts stand-in C tools. Read [README.md](README.md) for what a pass means.

- Never report a pass that was not earned. Anything that stops the check other than an error in the project's own Rust is `Unchecked`.
- Keep the build folder apart from real builds: the libraries in it are empty.
- Variables given to build scripts must name the target, so tools for this computer stay as they are. The exceptions are the programs found on `PATH`; `check.rs` says why.
- Behaviour belongs in `tests/cli/command.rs`, offline, with a control that shows the test can fail. Published crates go in `tests/cli/real_crates.rs`.
- `make check` before finishing; `make test-real` after changing a stand-in.
- Plain direct English, no em dashes. Do not commit unless asked.
