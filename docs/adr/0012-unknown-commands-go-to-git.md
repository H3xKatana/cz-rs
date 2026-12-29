# 0012. Hand every unknown command to git

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

People and agents should be able to type `cz-rs` where they type `git`, and the hooks need one stable program name.

## Decision

- Any command that `cz-rs` does not know runs as `git <command>`, with git's output and exit code.
- The only program is `cz-rs`. `cz` belongs to Commitizen: both [the Python tool](https://github.com/commitizen-tools/commitizen/blob/v4.21.2/pyproject.toml) and [the npm one](https://github.com/commitizen/cz-cli/blob/v4.3.1/package.json) install it.
- The guard treats `cz` as another program. It commits [with `git commit`](https://github.com/commitizen-tools/commitizen/blob/v4.21.2/commitizen/git.py#L184-L204) and has no command that pushes, so our git hooks check its commits. The guard refuses only `--no-verify` there, because Commitizen hands it to git.
- New commands must not take a name that git uses. That is why the installer is `setup`: `cz-rs init` stays `git init`.

## Options rejected

- **Install `cz` as a second name.** Dropped before the first release: who has both tools gets the one that comes first on `PATH`.
- **Refuse unknown commands.** Reason not recorded.
- **Call the installer `init`.** Rejected: it would hide `git init`.

## Consequences

- `commit` is the one git command that `cz-rs` replaces.
- A typo gives git's error message, not ours.
- Every new command name takes a name that git or a user's git alias may want later. Removing one changes its meaning instead of giving an error.

## Sources

- [SPEC-stage-1.md](../specs/SPEC-stage-1.md), section Commands
- `crates/cz-core/src/git.rs`, function `passthrough`
