# 0004. Run `git` and `gh` as programs, not through a library

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

The tool reads diffs, configuration, authors and history, and it makes commits. Hooks, signing, worktrees and user configuration must behave as they do with plain git.

## Decision

`cz-core` starts the installed `git`. Large output is streamed. For any command that is not its own, `cz-rs` becomes `git` on Unix, and starts `git` on Windows. GitHub features follow the same rule with `gh`, so they use the login the user already has.

## Options rejected

- **A git library such as `git2` or `gix`.** Reason not recorded. The code comments do record what running git gives: pagers, signals and exit codes behave as without `cz-rs`, and the author is resolved exactly as the commit will resolve it.
- **The GitHub API with a token of our own.** Reason not recorded. It would add a credential to store.

## Consequences

- `git` must be installed. GitHub features also need `gh`.
- Each question to git costs one process. Checking the size of staged files starts one process per file.
- The code reads git's machine formats (`-z`, `rev-parse`), so a change in those formats can break it.
- The `cz-core` dependency list stays at three crates: `serde`, `serde_json` and `toml`.

## Sources

- `crates/cz-core/src/git.rs`, `crates/cz-core/src/identity.rs`, `crates/cz-core/Cargo.toml`
