# 0012. Hand every unknown command to git

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

People and agents should be able to type `cz` where they type `git`, and the hooks need one stable program name.

## Decision

- Any command that `cz-rs` does not know runs as `git <command>`, with git's output and exit code.
- `cz` and `cz-rs` are the same program. Hooks and messages use `cz-rs`, because Commitizen also installs a `cz`.
- New commands must not take a name that git uses. That is why the installer is `setup`: `cz init` stays `git init`.

## Options rejected

- **Refuse unknown commands.** Reason not recorded.
- **Call the installer `init`.** Rejected: it would hide `git init`.

## Consequences

- `commit` is the one git command that `cz-rs` replaces.
- A typo gives git's error message, not ours.
- Every new command name takes a name that git or a user's git alias may want later. Removing one changes its meaning instead of giving an error.

## Sources

- [SPEC-stage-1.md](../specs/SPEC-stage-1.md), section Commands
- `crates/cz-core/src/git.rs`, function `passthrough`
