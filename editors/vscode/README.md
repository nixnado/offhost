# Offhost for Rust

Install the command with `cargo install offhost --locked` and add the Rust target libraries with rustup. Confirm `cargo offhost --version` works in the environment running VS Code.

From the repository root, see [integration instructions](../../INTEGRATIONS.md) for local VSIX packaging and installation.

Open a trusted Cargo workspace, at its root or in one of its packages. Save changes and run **Offhost: Check Portability** from the Command Palette. In a multi-root window choose one folder. The command checks files on disk, replaces the previous diagnostics in Problems, and lists each target in Output > Offhost. Run **Offhost: Clear Diagnostics** to remove them.

Configure `offhost.targets` with an array of Rust triples, `offhost.parallel` with 1 to 3, and `offhost.allTargets` to include tests and examples. The defaults use offhost's other systems, one worker and all Cargo targets.

Build scripts run with your permissions. No check runs automatically. A pass covers Rust type checking under simulated native dependencies. Keep native CI.
