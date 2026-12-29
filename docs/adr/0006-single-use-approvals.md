# 0006. An approval covers one exact command at one commit, once

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

Pushing, merging and posting are visible to other people and hard to undo. An agent must not do them on its own, and a general "yes" would cover actions the person never saw.

## Decision

- Where the agent has its own confirmation dialog, the hook answers `ask` and the dialog is used. This covers Claude Code, and pi when it has a user interface.
- Elsewhere the hook refuses and stores the request in `.git/CZ_APPROVAL`. The person runs `cz-rs approve` in a terminal and sees the command, the branch, the commits that no remote has, and the scan result.
- An approval matches the command text and `HEAD`, works once, and expires after ten minutes.
- `cz-rs approve` needs a terminal, and the guard refuses it when an agent runs it.

## Options rejected

- **Approve a kind of action, or a session.** Reason not recorded. A2 in the spec asks for that exact command at that commit.
- **An environment variable or a flag that means "approved".** Not recorded as considered. An agent could set it.

## Consequences

- Any change to the command, even one space, needs a new approval. So does a new commit.
- There is one slot per worktree. A second request replaces the first, including one that was already approved.
- `CZ_APPROVAL` is a plain file. A program that writes to `.git` can forge an approval, see [ADR 0011](0011-guardrail-not-security-boundary.md).

## Sources

- [SPEC-safety.md](../specs/SPEC-safety.md), A1 to A4
- `crates/cz-core/src/approve.rs`, `crates/cz-core/src/hooks.rs`
