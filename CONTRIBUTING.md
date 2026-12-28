# Contributing to offhost

Follow the [code of conduct](CODE_OF_CONDUCT.md). Start with [what a pass means](README.md#what-a-pass-means) and the [examples](USECASES.md). Report security concerns through [the private reporting process](SECURITY.md).

## Set up

Use Rust 1.98 or newer with a working native linker and Python 3. Run these commands from the repository root.

```sh
rustup component add clippy rustfmt
rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-apple-darwin
make check
```

On Linux and macOS, run `make test-integrations` with Node.js 24 to exercise the GitHub action and VS Code extension. This builds the local CLI and puts it first on PATH for the test process.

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

The Linux archive is a static musl build, so it does not depend on the C library of the computer that runs it. Add its target first with `rustup target add x86_64-unknown-linux-musl`.

Prefer native builds on x86-64 Windows MSVC, x86-64 Linux and Apple silicon macOS. For a cross-build, pass `--target` to the Python script and configure a real target linker and system libraries. Do not use offhost stand-ins to build binaries. Run the resulting command on its destination before distribution.

Compare `Get-FileHash -Algorithm SHA256 <archive>` with the trusted checksum on Windows. From the archive directory, use `sha256sum -c <archive>.sha256` on Linux or `shasum -a 256 -c <archive>.sha256` on macOS. Checksums alone do not authenticate the producer.

## Change a check

* Add an offline case in `tests/cli/command.rs` with a control that would fail if the behaviour regressed. Keep published dependency cases in `tests/cli/real_crates.rs`.
* Keep native placeholders inside the isolated output directory. Scope build tool overrides to the requested target and preserve the host toolchain.
* Return `Unchecked` if the check cannot reach the selected Rust code. A failed dependency or build script cannot establish a project error.
* Explain any new simulated behaviour in the README and make the assumption visible in the report.

## Compare platforms

Run `make differential` on x86-64 Windows MSVC, x86-64 Linux GNU and Apple silicon macOS. Without Make, run `cargo build --locked` followed by `python -B tests/portability/compare.py`. Use the default Cargo output directory and the same revision and Rust version on all three hosts.

Collect the three JSON files in `target/comparison` and run `python -B tests/portability/compare.py compare`. The macOS and compatibility workflow performs this comparison. It is separate from CI because GitHub can cancel a macOS job that waits too long for a runner. If that happens, rerun the failed jobs. A cancelled job is a missing answer, not a pass. A single host can confirm only its own native build and two outgoing checks.

In a pull request, describe the behaviour, commands run, host and target triples, and any unchecked cases. Include a small reproduction for bugs. Do not attach build directories.

## Linux and minimum Rust checks

CI runs the offline suite on Rust 1.98.0, native ARM64 Linux GNU and x86-64 Linux musl. The musl job runs the musl binary on Ubuntu with a GNU host toolchain. The archive workflow also starts the packaged Linux binary on Alpine. To repeat the extra x86-64 checks after setup, run

```sh
rustup toolchain install 1.98.0 --profile minimal --component clippy --target x86_64-pc-windows-msvc
cargo +1.98.0 test --locked
rustup target add x86_64-unknown-linux-musl
cargo test --locked --target x86_64-unknown-linux-musl
cargo run --locked --target x86_64-unknown-linux-musl -- --target x86_64-unknown-linux-musl --locked --all-targets
```

On ARM64 Ubuntu, install the same targets as in setup and run the last two Cargo commands with `aarch64-unknown-linux-gnu` in place of the musl triple.

## Compare performance

Run `make bench` on an idle reference host. Each complete run appends a JSON line to `target/benchmarks.jsonl` with the Git revision when available, Rust version, worker counts and all samples. Local changes can affect results at the same revision. On Linux install GNU time at `/usr/bin/time` for maximum resident set size in KiB. This measures the largest individual process in the check. Concurrent processes can use more memory in total. Missing measurements are null.

The Linux benchmark workflow stores a report for each push to main for up to 90 days. Compare cold times, warm medians and peak RSS on similar runners with the same toolchain. Repeat any apparent regression before attributing it to a change. Cleaning the Cargo target directory removes local history.

## Prepare a release

1. Review the changelog and version in Cargo.toml. Check CI, the macOS and compatibility workflow, and dependency advisories for the release revision.
2. Run the archive workflow manually for a rehearsal. It uploads workflow artifacts only.
3. Run `cargo publish --dry-run --locked` on the release revision, then `cargo publish --locked`. A published version cannot be replaced, only yanked.
4. Push a reviewed tag matching the package version, for example `v0.1.0`. Restrict creation and updates of release tags to maintainers in repository settings.
5. The workflow tests and packages the three hosts, checks the tag and checksums, attests the files and creates a draft GitHub release. Inspect the assets and edit the generated notes before publishing manually. This workflow never publishes to crates.io.

Verify a downloaded archive with `gh attestation verify <archive> --repo nixnado/offhost` and the checksum command above. Check the reported workflow and revision against the intended release.
