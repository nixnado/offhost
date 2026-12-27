# Integrations

## GitHub Actions

The repository includes a JavaScript action. It invokes the installed `cargo offhost` on PATH. Install Rust, the desired standard libraries and the CLI first. For a checkout of this repository, these job steps check its workspace.

```yaml
steps:
  - uses: actions/checkout@v4
  - uses: dtolnay/rust-toolchain@stable
    with:
      targets: x86_64-unknown-linux-gnu,x86_64-pc-windows-msvc,aarch64-apple-darwin
  - run: cargo install --path . --locked
  - uses: ./
    id: portability
    with:
      targets: |
        x86_64-unknown-linux-gnu
        x86_64-pc-windows-msvc
        aarch64-apple-darwin
      parallel: '2'
      all-targets: 'true'
  - uses: actions/upload-artifact@v4
    if: always() && steps.portability.outputs.report != ''
    with:
      name: offhost-report
      path: ${{ steps.portability.outputs.report }}
```

For a separate project, check out a trusted copy of offhost in a subdirectory, install from that path and point `uses` to that directory. Set `working-directory` to the Cargo workspace. Keep runner permissions minimal. Build scripts run on the runner, so avoid secrets and shared writable caches for untrusted changes.

Omit `targets` for the CLI defaults. Use space or newline separated triples for an explicit list. Defaults are one worker, `all-targets: 'false'` and `locked: 'true'`. The step fails on both project errors and incomplete checks. Its log shows the diagnostics and the reason for each unchecked target. The `outcome` output is `passed`, `failed` or `unchecked`. The `report` output is a temporary file path when a valid report exists. A startup error leaves it unset. Review reports before sharing them.

## VS Code

From the repository root, install the CLI and build the extension with Node.js and the VS Code packaging tool. The directory creation command works in PowerShell and POSIX shells.

```sh
cargo install --path . --locked
node -e "require('node:fs').mkdirSync('target/dist', {recursive: true})"
cd editors/vscode
npx --package @vscode/vsce vsce package --no-dependencies --out ../../target/dist/offhost-0.1.0.vsix
code --install-extension ../../target/dist/offhost-0.1.0.vsix
```

Alternatively use **Extensions: Install from VSIX**. Open a trusted Cargo workspace root, save your edits and run **Offhost: Check Portability**. See [extension settings](editors/vscode/README.md). The main extension has no runtime npm dependencies.

## JSON reports

* **Single run, format 2.** Run `cargo offhost --json` and capture stdout separately from stderr. Check the process exit code and each target's `outcome`, `reason_code`, `checked`, `diagnostics` and `stand_ins_by_package`. A failure on one target takes precedence over an unchecked result on another. Empty or unreadable output cannot establish a pass.
* **Three-host compatibility, format 1.** After [collecting the reference files](CONTRIBUTING.md#compare-platforms), run `python3 tests/portability/compare.py compare`. The command prints a Markdown table and writes `target/comparison/compatibility.json`. CI saves the latter as the compatibility artifact. The top level contains `compiler`, `fixture`, `passed` and `rows`. Each row includes the target, feature set, native result, results by cross host, control validity, mismatching hosts and `matched`. Each result is an outcome paired with a list of error code and line pairs. Deliberate errors must match the native control. A mismatch writes a failing report and exits nonzero. Missing inputs or inconsistent fixtures or compilers stop generation and remove any old aggregate.

## Local integration tests

Run `cargo build --locked` and put the absolute path of `target/debug` first on PATH. With Node.js 22 or newer and the Linux GNU Rust target installed, run `node --test tests/integrations/offhost.test.cjs`. These tests use temporary offline projects, the real CLI and a simulated VS Code API.
