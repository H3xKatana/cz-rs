# 0009. Ship built programs on GitHub releases, not on crates.io

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

The hooks call `cz-rs`, so every machine that uses them needs the program on its `PATH`, with or without Rust.

## Decision

A `v*` tag starts a workflow that builds for Linux (x86-64 and Arm, static), macOS (Apple and Intel) and Windows (x86-64). It publishes the archives and a `SHA256SUMS` file on GitHub releases. Both crates have `publish = false`.

## Options rejected

- **crates.io.** Reason not recorded. Publishing there cannot be undone, only yanked.
- **Homebrew, npm, winget and similar.** Not recorded as considered.

## Consequences

- Users need no Rust toolchain, but they update by hand.
- `cargo install cz-rs` does not work. Rust programs use `cz-core` through a git dependency.
- The archives have checksums and no signature.
- A tag that does not match the version in `Cargo.toml`, or a version without entries in `CHANGELOG.md`, fails the workflow.

## Sources

- `.github/workflows/release.yml`, `Cargo.toml`
