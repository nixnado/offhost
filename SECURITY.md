# Security

## Reporting a problem

Use [GitHub private vulnerability reporting](https://github.com/nixnado/offhost/security/advisories/new) if available. If you cannot open a private report, open an issue asking the maintainer to arrange a private channel. Leave the details out of the public issue.

Include the offhost revision, host and target triples, Rust version, expected behaviour and observed impact. A small synthetic project helps. Remove credentials, private paths and proprietary source from logs and examples. Wait for a private response before sharing sensitive material.

The project is experimental. Please identify whether the issue affects the current main branch. There is no separate maintenance branch yet.

## Trust boundaries

* Cargo runs build scripts and procedural macros with your permissions. Use an isolated runner without secrets for untrusted projects. Offline mode does not sandbox those programs.
* Use a trusted Rust toolchain, host compiler, executable search path and Cargo cache. Do not share writable build directories between unrelated users or trust levels.
* Keep the offhost output directory separate from production builds. Its native libraries are placeholders. Report any case where a real build uses them, a host tool is unexpectedly replaced, or an incomplete check is reported as passing.
* Treat JSON reports and diagnostic logs as project data. Review them before sharing.

## Dependency maintenance

Workflows pin each action to a commit. Dependabot checks the root crate, portability fixture and GitHub Actions weekly. CI checks both lockfiles against RustSec daily and when lockfiles change. Review failures in the Dependency advisories workflow. To repeat locally with cargo-audit installed, run

```sh
cargo audit
cargo audit --file tests/portability/Cargo.lock
```

Review updates to pinned fixture dependencies against the compatibility matrix and update the documented versions together. Advisory checks cover known reports in the database.
