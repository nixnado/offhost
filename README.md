# offhost

`offhost` checks whether your Rust code compiles on Linux, Windows and macOS from whichever one you are using. You do not need a C compiler or SDK for the others.

`cargo check --target x86_64-pc-windows-msvc` can stop before it reaches your code when a dependency needs a Windows C compiler. Offhost gives supported build scripts stand-in tools that create placeholder files. This lets Rust check the selected targets. You still need a working host toolchain to build scripts and procedural macros.

## Before and after

The [fixture](tests/portability/src/main.rs) in this repository depends on `ring` and has a type error that only Windows compiles. From a Mac, Cargo stops at `ring` and never reaches the error (output shortened):

```console
$ cargo check --target x86_64-pc-windows-msvc --features ring,broken
fatal error: 'assert.h' file not found
error: failed to run custom build command for `ring v0.17.14`
```

Offhost gets past `ring` and finds it:

```console
$ cargo offhost --target x86_64-pc-windows-msvc --features ring,broken
error[E0308]: mismatched types
  --> src/main.rs:11:18
   |
11 |     let _: u32 = "windows";
   |            ---   ^^^^^^^^^ expected `u32`, found `&str`
   |            |
   |            expected due to this

x86_64-pc-windows-msvc: does not pass, 1 error, 0 warnings (4.8s)
  stand-ins: C archiver, C compiler
```

The same check from Windows, for the other two systems:

![Windows terminal showing Linux and macOS type errors with the broken feature, followed by passing checks without it](docs/demo.gif)

[Try the demo](USECASES.md#try-a-passing-and-a-failing-check) · [Compatibility](COMPATIBILITY.md) · [Changelog](CHANGELOG.md)

## Install

With Rust 1.98 or newer:

```sh
cargo install offhost --locked
rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-apple-darwin
```

For unreleased changes, use `cargo install --git https://github.com/nixnado/offhost --locked`, or `cargo install --path . --locked` from a checkout. If you use a binary archive from the [releases page](https://github.com/nixnado/offhost/releases) or [your own build](CONTRIBUTING.md#build-a-local-archive), choose the archive for the computer running Cargo. The Linux one runs on any x86-64 distribution. Verify its checksum, extract it and put `cargo-offhost` (or `cargo-offhost.exe`) on your PATH. Run `cargo offhost --version` to confirm. You still need Rust and the standard libraries for your target platforms.

## Use

See [use cases](USECASES.md) for Linux and Windows quick starts, a working example with native dependencies and guidance on interpreting CI results.

```sh
cargo offhost                                  # the other two systems
cargo offhost clippy --deny-warnings           # requires the Clippy component
cargo offhost --parallel 2                     # two Cargo processes
cargo offhost --arch arm64 --parallel 2        # Linux, Windows and macOS on ARM64
cargo offhost --watch --short                  # repeat on edits, one line per location
cargo offhost --explain                        # show checked targets and tool use by package
cargo offhost --all-targets --deny-warnings    # tests too, and fail on warnings
cargo offhost -p my-crate --target aarch64-unknown-linux-gnu --json
```

Other options go to `cargo check`. Offhost reserves `--target`, `--target-dir`, `--config` and `--message-format` to keep the check isolated. Library callers select targets through `Request.targets`. `cargo offhost --help` lists the rest.

| Exit code | Meaning |
| --- | --- |
| 0 | The Rust code compiles for every platform checked |
| 1 | At least one project check failed, even if another target was unchecked |
| 2 | No project failure was reported and at least one answer is missing, or the command could not run |

"No answer" is never reported as a pass. You get it when a target is not installed, when a build script needs something the stand-ins cannot give, or when a dependency does not compile with them.

## Local feedback

`--parallel` accepts 1 to 3 and defaults to 1. Free workers pick up the next target immediately. Overlapping targets run once per invocation in order of first appearance in the report. Parallel checks share available CPUs by default. Explicit Cargo job settings can increase resource use.

Each target has its own build folder under `target/offhost`, so host build scripts and procedural macros are compiled once per target. The first check of a target therefore takes longer than later ones. On one Linux machine the fixture took 7.6 seconds the first time and 0.1 seconds after that. Plan disk space for each target you check.

Use `--arch x86_64` or `--arch arm64` to check all three systems for that architecture, including a matching host. Repeat the flag for both architectures. See [setup and target names](COMPATIBILITY.md#architecture-presets).

`--watch` checks immediately and scans the workspace every second for changes in file size or modification time. It skips symlinks, Windows directory reparse points (including junctions), Git metadata, directories named `target` and the configured Cargo target directory. Dependencies outside the workspace are outside its scope. Stop with Ctrl-C. Use a single run for JSON.

The [VS Code task](.vscode/tasks.json) runs the installed command and sends diagnostics to the Problems panel. Choose **Tasks: Run Task** and **offhost: check portability**. Other editors can parse `--short` as `file:line: severity: message [targets]`.

The [VS Code extension](editors/vscode/README.md) adds a command for trusted workspaces, target settings and diagnostics in Problems. See [integrations](INTEGRATIONS.md) for local installation, GitHub Actions and JSON reports.

## What a pass means

The Rust code of the packages you chose compiles for that platform, with the features you chose. It does **not** mean that:

- the C code compiles or the program links;
- the program runs, or its tests pass;
- an installed library has the version your crate needs. OpenSSL is assumed to be 3.0. `pkg-config` agrees to whatever version is asked for and answers empty flags and variables.

Cargo must report at least one workspace artifact other than a build script. Procedural macros count only when the target is this computer's own, because Cargo builds them for the host. Cached artifacts count. If Cargo skips every target because required features are missing, the result is `Unchecked`. With a mix of enabled and skipped targets, use `--explain` to see which targets Cargo reported. Build scripts can select different Rust code when given simulated headers or libraries.

The report lists the stand-ins that were used. Offhost associates tool calls with build scripts through `OUT_DIR`. It reuses evidence when Cargo reports the same build script invocation. This relies on Cargo's timestamp layout. If that layout is unknown, only live calls are listed. If the record of tool calls is damaged, the result is `Unchecked` until you delete the target's folder named in the message. An empty list does not prove that native dependencies were verified.

Offhost does not replace CI on the real platform; it finds compile errors before you push.

## What it stands in for

| Tool | For |
| --- | --- |
| C and C++ compiler, archiver, assembler | crates built with `cc`, such as `ring`, `aws-lc-sys`, `zstd-sys`, `libgit2-sys` |
| CMake | crates built with `cmake`, such as `libz-ng-sys` |
| `pkg-config` | installed libraries, such as GTK |
| OpenSSL headers | `openssl-sys`, also with its `vendored` feature |
| Windows resource compiler and linker | version resources and icons, with `embed-resource` or `winresource`, and helper programs |

Crates that generate Rust from the platform's C headers with `bindgen`, or download files while building, may give no answer.

For macro expansion the stand-in tries `clang` on Windows and `cc` elsewhere. Set `OFFHOST_HOST_CC` to the full path of a trusted host compiler that accepts `-E` to override this. If the compiler is missing, offhost can answer compiler family probes and the known `openssl-sys` version probe for its simulated headers. It cannot expand arbitrary headers on its own. Resource scripts (`.rc`) are passed on unexpanded, because the resource compiler stand-in does not read them, so mistakes in them and missing headers are not found.

## How it compares

Offhost answers one question: does the Rust code compile there? If you need more than that, use a tool with a real toolchain.

| Tool | Use it when |
| --- | --- |
| `cargo check --target` | Your dependencies need no C compiler for the target. Try it first. |
| [cargo-xwin](https://github.com/rust-cross/cargo-xwin) | You need real Windows MSVC builds. It uses Clang and downloads Microsoft's CRT and SDK under Microsoft's license. |
| [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) | You need real builds, with Zig as the C compiler and linker. macOS targets may need Apple's SDK. |
| [cross](https://github.com/cross-rs/cross) | You need to build or test for another target, and can run Docker or Podman. |
| [cargo-hack](https://github.com/taiki-e/cargo-hack) | You want to check many feature combinations. |
| CI on each system | You need to know that it links, runs and passes its tests. |

## Safety

- Like `cargo check`, offhost runs the build scripts and macros of your project and its dependencies. It adds no protection: use a sandbox for code you do not trust.
- Offhost directs Cargo builds to the `offhost` subdirectory of the configured target directory (normally `target/offhost`), apart from your real builds, because the C libraries in it are empty.
- Most stand-ins use target-specific variables. When checking MSVC from another system, offhost adds `nasm`, `llvm-rc` and `link.exe` to `PATH`. These forward to the original search path for build scripts with matching `HOST` and `TARGET`. Other subprocesses can see the stand-ins. Use trusted build directories and caches.

## Library

```rust,no_run
use offhost::{Outcome, Request, check};

let mut request = Request::new("/path/to/project", "/path/to/cargo-offhost");
request.targets.push("x86_64-pc-windows-msvc".into());
let report = check(&request)?;
assert_eq!(report.outcome(), Outcome::Passed);
# Ok::<(), offhost::Error>(())
```

The library needs the path of the installed command, which acts as the stand-ins. `Report` is the same data that `--json` prints, with a `format` number that changes when readers would have to.

JSON format 2 adds `checked`, `stand_ins_by_package` and `reason_code`. The package map groups versions by name. The reason code is null for completed checks. Possible codes are `missing_target`, `toolchain_failure`, `no_workspace_artifact`, `dependency_failure`, `build_script_failure`, `incomplete_build` and `unreadable_evidence`.

## Dependency compatibility

See the [tested versions and results](COMPATIBILITY.md) for the Windows snapshot, including the published crate checks.

If a crate you depend on gives no answer, [report it](https://github.com/nixnado/offhost/issues/new?template=compatibility.md) with its version and the output of `cargo offhost --explain`. Those reports decide which stand-ins come next.

Open the **compatibility** job summary in the [macOS and compatibility workflow](https://github.com/nixnado/offhost/actions/workflows/macos.yml) for the matrix associated with a revision. Each row compares a native Cargo build with offhost checks from both other systems. The [fixture](tests/portability/Cargo.toml) pins the dependencies and uses the same lockfile on all hosts.

| Case | Expected native result on Apple silicon macOS, x86-64 Linux GNU and Windows MSVC |
| --- | --- |
| ring 0.17.14 | Build and link |
| zstd 0.14.6 | Build and link |
| Both with the broken feature | E0308 on the platform-specific line |

A missing reference, different Rust compiler, failed positive control, unexpected pass, unchecked result or different error location fails the comparison. These small cases exercise specific code paths. They cannot establish compatibility for every use of these crates.

## Development

See [Contributing](CONTRIBUTING.md) for setup and Windows commands. Use the [security policy](SECURITY.md) to report sensitive issues.

Install Clippy, rustfmt, Python 3 and the Linux GNU and Windows MSVC targets for `make check`. It runs formatting, Clippy and offline tests. Run `make test-integrations` with Node.js for the GitHub action and VS Code extension. `make test-real` checks published crates and downloads them.

On a reference host with both foreign Rust targets installed, `make differential` collects one host's results under `target/comparison`. Use the default Cargo output location. With all three JSON files from the same revision, run `python3 tests/portability/compare.py compare`.

`make bench` fetches the locked fixture dependencies and times the debug CLI with both dependencies enabled. Each worker count gets a fresh temporary build directory, one cold run and five warm runs. The warm figure is the median. Downloads are excluded.

## Disclaimer

Offhost is experimental. A pass is not a guarantee that your project builds, links or runs on the target platform. Verify it with a real build there before you release. Never link against or distribute files from the `offhost` output directory.

The software is provided "as is", without warranties or conditions of any kind. See sections 7 and 8 of the [license](LICENSE) for the warranty disclaimer and limitation of liability.

Third-party crates, tools and platforms named here belong to their owners. Naming them does not imply endorsement or affiliation.

## License

Licensed under [Apache-2.0](LICENSE).
