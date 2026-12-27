---
name: Bug or incorrect result
about: Report a crash, unexpected pass, failure or unchecked result
title: "[Bug] "
---

For sensitive reports, follow SECURITY.md. Remove private paths, tokens and proprietary source from examples.

## Reproduction

Include a minimal Cargo project, the command, requested features and expected result.

## What happened

Include the exit code, relevant diagnostics and sanitized output from `--explain`. If available, include the result of a native build on the destination.

## Environment

Include `cargo offhost --version`, `rustc -vV`, host OS, target triple and relevant dependency versions.
