# offhost

`offhost` checks whether your Rust code compiles on Linux, Windows and macOS from whichever one you are using. You do not need a C compiler or SDK for the others.

`cargo check --target x86_64-pc-windows-msvc` ought to do this. It compiles no Rust to machine code and links nothing. But if any dependency contains C code, its build script asks for a Windows C compiler and the check stops before it reaches your code. offhost gives those build scripts stand-in tools that accept any command and write empty files, so the Rust compiler gets to check all the Rust.

```console
$ cargo offhost --target x86_64-pc-windows-msvc
error[E0433]: cannot find `unix` in `os`
  --> src/lib.rs:12:18
...
x86_64-pc-windows-msvc: does not pass, 1 error, 0 warnings (6.0s)
  stand-ins: C archiver, C compiler
```

## Install

With Rust 1.98 or newer, from the repository root:

```sh
cargo install --path . --locked
rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc
```

## Use

```sh
cargo offhost                                  # the other two systems
cargo offhost --all-targets --deny-warnings    # tests too, and fail on warnings
cargo offhost -p my-crate --target aarch64-unknown-linux-gnu --json
```

Options offhost does not know go to `cargo check`. `cargo offhost --help` lists the rest.

| Exit code | Meaning |
| --- | --- |
| 0 | The Rust code compiles for every platform checked |
| 1 | Your code does not compile for at least one |
| 2 | There is no answer for at least one, or the command could not run |

"No answer" is never reported as a pass. You get it when a target is not installed, when a build script needs something the stand-ins cannot give, or when a dependency does not compile with them.

## What a pass means

The Rust code of the packages you chose compiles for that platform, with the features you chose. It does **not** mean that:

- the C code compiles or the program links;
- the program runs, or its tests pass;
- an installed library has the version your crate needs. OpenSSL is assumed to be 3.0, and `pkg-config` agrees to whatever version is asked for.

The report lists the stand-ins that were used. offhost does not replace CI on the real platform; it finds compile errors before you push.

## What it stands in for

| Tool | For |
| --- | --- |
| C and C++ compiler, archiver, assembler | crates built with `cc`, such as `ring`, `aws-lc-sys`, `zstd-sys`, `libgit2-sys` |
| CMake | crates built with `cmake`, such as `libz-ng-sys` |
| `pkg-config` | installed libraries, such as GTK |
| OpenSSL headers | `openssl-sys`, also with its `vendored` feature |
| Windows resource compiler and linker | version resources and helper programs |

Crates that generate Rust from the platform's C headers with `bindgen`, or download files while building, may give no answer.

## Safety

- Like `cargo check`, offhost runs the build scripts and macros of your project and its dependencies. It adds no protection: use a sandbox for code you do not trust.
- Everything it builds goes into `target/offhost`, apart from your real builds, because the C libraries in it are empty.
- The stand-ins are set for the checked platform only. Build scripts and macros for your own computer keep using its tools.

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

## Development

`make check` runs formatting, clippy and the offline tests. `make test-real` checks published crates and downloads them.

Licensed under [Apache-2.0](LICENSE).
