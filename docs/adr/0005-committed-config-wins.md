# 0005. Use the committed `cz-rs.toml`, and let nobody turn strict mode off from a repo

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

An agent can edit any file in the working tree, including the file with its own rules. A repo can also belong to someone else, whose settings should not lower the user's care.

## Decision

- Settings are layered: built-in defaults, then the user's file, then the repo's `cz-rs.toml`.
- The version in `HEAD` applies. Edits count only after they are committed, and an agent needs approval for a commit while `cz-rs.toml` differs from `HEAD`.
- Strict mode is on when the user's file asks for it, when the repo asks for it, or when a remote named `upstream` exists. The repo cannot turn it off.
- Only the user's file can turn `approval` off, and not in strict mode.

## Options rejected

- **Read `cz-rs.toml` from the working tree.** Rejected: an agent could loosen the rules it works under.
- **Forbid agents to edit `cz-rs.toml`.** Not recorded as considered.
- **A trust list outside the repo.** Planned for linter commands (R10), not used here.

## Consequences

- A person who edits `cz-rs.toml` sees no effect until the commit. This surprises people, so `doctor`, `check` and `commit` say it. See [Troubleshooting](../troubleshooting.md).
- A new `cz-rs.toml` is ignored until it is committed too. Only before the first commit of a repo, or when the committed file has a mistake, does the one in the working tree count.
- The hook for agents says nothing about an ignored edit: it runs before every command.
- **Known gap:** strict mode turns `warn` into `block`, but a rule that the repo sets to `off` stays off. The repo's rule levels also win over the user's.
- The user's own file is not protected. An agent that can write to the home folder can change it.

## Sources

- [SPEC-safety.md](../specs/SPEC-safety.md), M1 to M3, and [SPEC-stage-1.md](../specs/SPEC-stage-1.md), R8 and R11
- `crates/cz-core/src/config.rs`, function `load`
