# Changelog

## 0.1.0

First release.

### Added

* Test the minimum Rust version, native ARM64 Linux and x86-64 musl in CI.
* Track benchmark samples and Linux memory use, monitor dependencies and prepare attested draft releases.
* Check all three operating systems for ARM64 or x86-64 with repeatable `--arch` options.
* Run checks through a repository-local GitHub Action or the VS Code extension.
* Export the three-host comparison as JSON alongside the Markdown table.
* Check Rust across Linux, Windows and macOS with isolated stand-ins for native tools.
* Run Clippy, check multiple targets in parallel, watch workspace edits and report diagnostics in editors.
* Inspect checked targets and simulated dependencies with `--explain` or JSON format 2.
* Compare native and cross results for pinned dependencies with deliberate platform-specific errors.
* Run development tasks with PowerShell and build local archives with SHA-256 checksums.
* Check projects that compile Windows resources with `embed-resource` or `winresource` from Linux and macOS.
* Ship the Linux archive as a static binary that runs on any x86-64 distribution.

### Changed

* Overlap host and workspace discovery, schedule the next target when a worker finishes, and check duplicate triples only once per invocation.

### Fixed

* Name the build script that stopped the check when Cargo's output is colored, as it often is in CI.
* Watch source folders named `target`. Only build output beside a `Cargo.toml` is skipped.
* Keep the stand-in copies on Windows when they are unchanged, instead of rewriting them on every check.
* Keep the start and the end of long Cargo error output, so the first error still names what stopped the build.
* Accept `--arch=<name>` and `--parallel=<n>`, as `--target=<triple>` already was.
* Use the last output option given to the compiler stand-in, as real compilers do.
* Answer a strict `pkg-config` lower bound such as `> 1.0` with a version that meets it.
* Ignore offhost's internal variables when the caller's environment already sets them.
* Pass everything after `--` to the compiler without reading it as offhost or reserved Cargo options, and list `clippy` in the help.
* Report a target whose record of stand-in use is unreadable as unchecked, with the new `unreadable_evidence` reason code, instead of stopping every target.
* Write GitHub Action outputs only when the runner provides an output file, so errors outside a workflow still show their cause.
* Read the command once per target when comparing the stand-in copies on Windows.
* Prevent the Windows compiler stand-in from recursively starting itself during preprocessing.
* Recognize the OpenSSL 3.0 version probe for simulated headers when the host preprocessor is missing.
* Return an error for unsupported preprocessing requests instead of answering with a compiler name.
* Reject redirected directories inside the offhost tool tree and skip Windows directory junctions in watch mode.
* Show compiler diagnostics, unchecked reasons and startup errors in the GitHub Action log.
* Skip a Python command that does not work, such as the Microsoft Store placeholder, in `dev.ps1`.
* Report a failed host linker or a compiler crash as unchecked instead of a project failure.
* Stop counting procedural macros, which Cargo builds for the host, as checked for another platform.
* Check each deliberate fixture error against its platform-specific source line, even when all hosts agree.

### Limitations

* Native compilation, linking and execution still need verification on each destination. See [compatibility](COMPATIBILITY.md).
