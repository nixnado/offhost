# Contributing to offhost

Start with [what a pass means](README.md#what-a-pass-means) and the [examples](USECASES.md). Report security concerns through [the private reporting process](SECURITY.md).

## Set up

Use Rust 1.98 or newer with a working native linker and Python 3. Run these commands from the repository root.

```sh
rustup component add clippy rustfmt
rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-apple-darwin
make check
```

On Windows, use PowerShell with Python 3 on your PATH. The script runs from the repository root and stops on errors. Run the tasks separately.

```powershell
.\dev.ps1 help
.\dev.ps1 check
.\dev.ps1 test-real
.\dev.ps1 differential
.\dev.ps1 bench
```

Cargo may need to fetch dependencies the first time. The CLI behaviour tests use local projects. After changing a stand-in, also run `make test-real` or `cargo test --locked --test cli -- --ignored`. These tests download and run published crates.

## Build a local archive

Run `.\dev.ps1 package` on Windows or `python3 scripts/package.py` on Linux or macOS. The script builds the locked release profile, checks the version on the native host and writes an archive and a SHA-256 file under `target/dist`. It does not publish anything.

Prefer native builds on x86-64 Windows MSVC, x86-64 Linux GNU and Apple silicon macOS. For a cross-build, pass `--target` to the Python script and configure a real target linker and system libraries. Do not use offhost stand-ins to build binaries. Run the resulting command on its destination before distribution.

Compare `Get-FileHash -Algorithm SHA256 <archive>` with the trusted checksum on Windows. From the archive directory, use `sha256sum -c <archive>.sha256` on Linux or `shasum -a 256 -c <archive>.sha256` on macOS. Checksums alone do not authenticate the producer.

## Change a check

* Add an offline case in `tests/cli/command.rs` with a control that would fail if the behaviour regressed. Keep published dependency cases in `tests/cli/real_crates.rs`.
* Keep native placeholders inside the isolated output directory. Scope build tool overrides to the requested target and preserve the host toolchain.
* Return `Unchecked` if the check cannot reach the selected Rust code. A failed dependency or build script cannot establish a project error.
* Explain any new simulated behaviour in the README and make the assumption visible in the report.

## Compare platforms

Run `make differential` on x86-64 Windows MSVC, x86-64 Linux GNU and Apple silicon macOS. Without Make, run `cargo build --locked` followed by `python -B tests/portability/compare.py`. Use the default Cargo output directory and the same revision and Rust version on all three hosts.

Collect the three JSON files in `target/comparison` and run `python -B tests/portability/compare.py compare`. CI performs this comparison. A single host can confirm only its own native build and two outgoing checks.

In a pull request, describe the behaviour, commands run, host and target triples, and any unchecked cases. Include a small reproduction for bugs. Do not attach build directories.
