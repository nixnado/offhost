# When to use offhost

Use offhost when you need to check a Rust branch that your computer normally skips, and a native dependency stops Cargo before it gets there. For example, a Windows developer can catch a type error in a Linux service that uses `ring` and `zstd` without installing a Linux C toolchain.

If plain `cargo check --target …` already reaches your code, keep using it. For linking, native library versions, generated bindings, tests and runtime behaviour, use a real build on each supported system.

## Start on Linux

From a trusted checkout with Rust 1.98 or newer, a host C compiler and a linker, install the CLI and the two default targets.

```sh
cargo install --path . --locked
rustup target add x86_64-pc-windows-msvc aarch64-apple-darwin
cargo offhost --version
```

In your project, run `cargo check` for Linux and `cargo offhost --explain` for Windows and macOS. For Windows alone, install just the MSVC target and run `cargo offhost --target x86_64-pc-windows-msvc`. To see both outcomes first, [try the fixture](#try-a-passing-and-a-failing-check).

When checking MSVC from Linux, offhost puts `nasm`, `llvm-rc` and `link.exe` first on `PATH` for build scripts. Build scripts for this computer get the real tools back. See [the safety notes](README.md#safety).

Another Linux target, such as `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-gnu`, also gets stand-ins, even if you have a real C toolchain for it. Its `pkg-config` then agrees that every library exists. If plain `cargo check --target …` already works for that target, use it instead.

For a small CI runner, start with one worker. Compare `make bench` results before increasing parallelism. Keep the Cargo output directory private to the job when checking untrusted changes. Run those jobs without secrets in an isolated environment. See [trust boundaries](SECURITY.md#trust-boundaries).

## Start on Windows

From a trusted checkout of offhost in PowerShell, with Rust 1.98 or newer and a working host Rust toolchain:

```powershell
cargo install --path . --locked
rustup target add x86_64-unknown-linux-gnu aarch64-apple-darwin
```

In your own Cargo workspace, run `cargo offhost --explain`. On Windows the defaults are x86-64 Linux GNU and Apple silicon macOS. Check Windows separately with `cargo check`. If you only ship to Linux, install just the Linux target and pass `--target x86_64-unknown-linux-gnu`.

On macOS, follow the [install steps](README.md#install). The defaults are the other two systems.

## Try a passing and a failing check

From the offhost repository root on Linux or macOS:

```sh
(
    cd tests/portability || exit 2
    cargo fetch --locked || exit 2
    cargo offhost --locked --offline --features ring,zstd --explain || exit $?
    status=0
    cargo offhost --locked --offline --features ring,zstd,broken --short || status=$?
    echo "Broken example exit code: $status"
)
```

In PowerShell on Windows:

```powershell
Push-Location tests/portability
cargo fetch --locked
cargo offhost --locked --offline --features ring,zstd --explain
cargo offhost --locked --offline --features ring,zstd,broken --short
$LASTEXITCODE
Pop-Location
```

The first check should report the fixture binary on both targets. The second enables deliberate type errors in [the fixture](tests/portability/src/main.rs). Expect exit 1 and “mismatched types” on a different line for each system: line 9 for Linux, 11 for Windows and 13 for macOS. From Linux the short form looks like this.

```text
src/main.rs:11: error: mismatched types [x86_64-pc-windows-msvc]
src/main.rs:13: error: mismatched types [aarch64-apple-darwin]
```

Exit 2 means the demonstration was inconclusive. Check `rustup target list --installed` from the fixture folder, because a toolchain override can change which targets are available.

## Choose a workflow

| Task | Command | What to look for |
| --- | --- | --- |
| Edit a Linux-only module on Windows | `cargo offhost --target x86_64-unknown-linux-gnu --watch --short` | Save a workspace file to trigger another check. Use Ctrl+C to stop. |
| Edit a Windows-only module on Linux | `cargo offhost --target x86_64-pc-windows-msvc --watch --short` | The same, in the other direction. |
| Review a workspace change | `cargo offhost -p my-crate --all-targets --explain` | Replace the package name. Check that the expected binaries, examples and tests appear. Enable required features explicitly. |
| Catch platform-specific lint failures | `cargo offhost clippy --deny-warnings` | Install Clippy first. Project warnings also fail this check. |
| Check all three systems on one architecture | `cargo offhost --arch arm64 --parallel 2` | Install the [three targets](COMPATIBILITY.md#architecture-presets) first. A missing one is unchecked, not passed. |
| See errors in VS Code | **Offhost: Check Portability** | Install the [extension](INTEGRATIONS.md#vs-code) and save your edits first. Diagnostics appear in Problems. |
| Check a pull request in GitHub Actions | The [repository action](INTEGRATIONS.md#github-actions) | The step fails on project errors and unchecked targets. Read the saved JSON report for details. |
| Collect CI diagnostics | `cargo offhost --locked --json` | Preserve the exit code. Inspect each target's `checked`, `stand_ins_by_package` and `reason_code`. |

Run separate checks for feature combinations you ship. A cached artifact counts, and a passing package can still have a feature-gated binary that Cargo skipped.

## Act on the result

* **0** means the reported Rust targets passed under the simulated native environment. Keep native CI before release.
* **1** means a project diagnostic needs attention. This takes precedence over an unchecked result elsewhere, so review every target. Fix the diagnostic and repeat with the same features.
* **2** means at least one answer is missing or the command could not run. Install missing Rust targets, inspect build script output or move the check to a native runner. Never count it as green.

Build scripts and procedural macros execute on your computer even with `--offline`. Use trusted workspaces and caches or an isolated runner. Never link against or distribute anything under Cargo's `offhost` output directory. The libraries there are empty. See [the safety notes](README.md#safety).

### OpenSSL on Windows

When Clang is missing, offhost recognizes the `openssl-sys` version probe against its simulated headers and answers OpenSSL 3.0. This also applies with the `vendored` feature. It does not build vendored OpenSSL.

If a different probe stops with `build_script_failure`, try setting `$env:OFFHOST_HOST_CC` to the full path of a trusted `clang.exe` in PowerShell. Review the reported assumptions with `--explain`. Confirm the actual OpenSSL version and linking on the destination system.
