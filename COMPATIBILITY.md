# Dependency compatibility

These results cover offhost 0.1.0. They were taken shortly before its release on x86-64 Windows MSVC with Rust 1.100.1, with Linux and macOS results added where marked. It records what the fixtures exercised. A cross-check covers Rust type checking only.

## Architecture presets

| System | `--arch x86_64` | `--arch arm64` |
| --- | --- | --- |
| Linux GNU | x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu |
| Windows MSVC | x86_64-pc-windows-msvc | aarch64-pc-windows-msvc |
| macOS | x86_64-apple-darwin | aarch64-apple-darwin |

```sh
rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-msvc x86_64-apple-darwin
rustup target add aarch64-unknown-linux-gnu aarch64-pc-windows-msvc aarch64-apple-darwin
cargo offhost --arch x86_64 --arch arm64 --parallel 3 --workspace --all-targets --locked
```

The offhost workspace passed this six-target Rust check from Windows. This is separate from the three native reference hosts below. Without a preset or explicit target, the original defaults still skip the host operating system. A missing standard library leaves that target unchecked.

## Pinned comparison

The fixture now pins ring 0.17.14 and zstd 0.14.6. With Rust 1.101.0, [CI](https://github.com/nixnado/offhost/actions/runs/52121286841) built both natively on x86-64 Linux GNU, x86-64 Windows MSVC and Apple silicon macOS. The checks from the other two hosts agreed with each native result, and the `broken` feature gave E0308 on the same line from every host.

The tables below are earlier snapshots, taken by hand with zstd 0.13.6.

| Fixture | Windows x64 native build | Linux x64 GNU from Windows | Apple silicon macOS from Windows |
| --- | --- | --- | --- |
| ring 0.17.14 | Built and linked | Passed | Passed |
| zstd 0.13.6 | Built and linked | Passed | Passed |
| Both with `broken` enabled | E0308 on line 11 | E0308 on line 9 | E0308 on line 13 |

The last row is a negative control. Each compiler must reject the corresponding assignment in [main.rs](tests/portability/src/main.rs). The [fixture lockfile](tests/portability/Cargo.lock) fixes the dependency graph.

### From Linux

On x86-64 Linux GNU with Rust 1.100.1, `make differential` at revision d926e27 gave the results below.

| Fixture | Linux x64 native build | Windows x64 MSVC from Linux | Apple silicon macOS from Linux |
| --- | --- | --- | --- |
| ring 0.17.14 | Built and linked | Passed | Passed |
| zstd 0.13.6 | Built and linked | Passed | Passed |
| Both with `broken` enabled | E0308 on line 9 | E0308 on line 11 | E0308 on line 13 |

### From macOS

On Apple silicon macOS with Rust 1.100.0, `make differential` gave the results below.

| Fixture | Apple silicon macOS native build | Linux x64 GNU from macOS | Windows x64 MSVC from macOS |
| --- | --- | --- | --- |
| ring 0.17.14 | Built and linked | Passed | Passed |
| zstd 0.13.6 | Built and linked | Passed | Passed |
| Both with `broken` enabled | E0308 on line 13 | E0308 on line 9 | E0308 on line 11 |

The lines match across all three hosts. The macOS run used a different Rust version, so these snapshots do not replace the strict comparison. The [CI comparison](https://github.com/nixnado/offhost/actions/workflows/macos.yml) requires all three hosts, matching fixtures and matching Rust versions.

## Published crate checks

These [smoke tests](tests/cli/real_crates.rs) create temporary projects. The versions below are Cargo requirements, so the resolved versions can change between runs.

| Dependencies and options | Windows to Linux GNU |
| --- | --- |
| `openssl = "0.10"`, default and vendored, also with host preprocessor unavailable | Passed with simulated OpenSSL 3.0 |
| `aws-lc-rs = "1"`, `ring = "0.17"`, `zstd = "0.13"`, `libgit2-sys = "0.18"` together | Passed |
| `libz-sys = "1"`, defaults off, `zlib-ng` enabled | Passed |
| `gtk = "0.18"` | Passed with simulated package discovery |

On x86-64 Linux GNU the same tests target Windows MSVC instead. The OpenSSL, cryptography and compression, CMake and `embed-resource` cases passed there with the host `cc` available.

From Apple silicon macOS, every case in the table passed for both Linux GNU and Windows MSVC, except `gtk`, which is checked for Linux GNU only. The `embed-resource` and `winresource` cases passed for Windows MSVC.

The `embed-resource = "3"` and `winresource = "0.1"` test targets Windows from another system. The test is excluded on Windows, just as the GTK test is excluded on Linux. These smoke tests do not check macOS as a destination.

See [Contributing](CONTRIBUTING.md) to repeat the comparison. Treat an unchecked result as missing evidence. Always build and run on the destination before shipping.
