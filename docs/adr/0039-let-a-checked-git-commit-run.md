# 0039. Let a plain `git commit` run when the git hooks check it

- Status: accepted
- Recorded: 2026-12-29
- Narrows [0002](0002-hooks-refuse-instead-of-rewriting.md) for `git commit`. The rest of 0002 stays

## Context

The guard refused every `git commit -m`, also one whose message passed all rules. The agent then ran `cz-rs commit` with the same text. That is one lost step for a commit that was already good, and in a chain the other steps had to be repeated too.

After `cz-rs setup` the git hooks check the message, the content and the author of every commit. The refusal added nothing for a good one.

## Decision

The guard lets a plain `git commit` run and leaves the check to the git hooks. It refuses one only in a repo that chose our rules, and only when:

1. the text holds a message that breaks the rules there. The refusal then holds the whole corrected `cz-rs commit` line when there is one.
2. it would open an editor.
3. the `pre-commit` and `commit-msg` hooks of `cz-rs` are not active there, or a step in the command line can switch them off.

A repo chose our rules when it has a `cz-rs.toml`, our agent file or our git hooks. The repo that the agent works in also counts when only a hook of its own brought us there. In every other repo, such as a test fixture, any message is fine.

The guard follows `cd`, `pushd` and `git -C` with a fixed path, or with a variable that the same line sets to one. When it cannot tell the folder, the commit runs, because the hooks there check it. Strict mode asks a person, as it does for `cz-rs commit`.

## Options rejected

- **Keep the refusal.** It teaches one command, at the price of one step per commit.
- **Let every `git commit` run and leave it to the hooks.** A bad message that the guard can read would then fail inside git, after the earlier steps of the chain. Without hooks nothing would check it.
- **Rewrite the command to `cz-rs commit`.** Already rejected in 0002.

## Consequences

- The guard starts git for a readable `git commit`, to find the hooks and the rules. Commands without a commit still start none.
- A message in a file or a variable is only checked by the `commit-msg` hook. A bad one fails inside git, after the earlier steps of the chain. (Changed on 2026-12-29: the first version refused these, and also good commits behind `timeout`, `env` or `bash -c`.)
- The message is not tidied: `cz-rs commit` wraps a long body, a plain `git commit` does not.
- The guard decides before the command runs. A step in the same line that removes the hooks in a way it does not know gets past it. [ADR 0011](0011-guardrail-not-security-boundary.md) covers this.

## Sources

- `plan` in `crates/cz-core/src/guard.rs`, `hooked` in `crates/cz-core/src/hooks.rs`
- `crates/cz-rs/tests/friction.rs`
- V6 in [SPEC-velocity.md](../specs/SPEC-velocity.md)
