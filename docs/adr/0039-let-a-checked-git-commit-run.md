# 0039. Let a plain `git commit` run when the git hooks check it

- Status: accepted
- Recorded: 2026-12-29
- Narrows [0002](0002-hooks-refuse-instead-of-rewriting.md) for `git commit`. The rest of 0002 stays

## Context

The guard refused every `git commit -m`, also one whose message passed all rules. The agent then ran `cz-rs commit` with the same text. That is one lost step for a commit that was already good, and in a chain the other steps had to be repeated too.

After `cz-rs setup` the git hooks check the message, the content and the author of every commit. The refusal added nothing for a good one.

## Decision

The guard lets a plain `git commit` run when all of this is true:

1. The message is in the command: `-m`, or a heredoc inside `-m "$(cat <<'EOF' ...)"`.
2. The message passes the rules of the repo in which the command runs. The guard follows `cd` and `git -C` with a fixed path, to at most four folders in one command line.
3. The `pre-commit` and `commit-msg` hooks of `cz-rs` are active there, and nothing in the command line can switch them off.

Everything else is refused as before. When the message is bad and can be corrected, the refusal holds the whole corrected `cz-rs commit` line. Strict mode asks a person, as it does for `cz-rs commit`. Where only `setup --global` applies, the repo never chose our rules, so a plain `git commit` runs unchecked as before.

## Options rejected

- **Keep the refusal.** It teaches one command, at the price of one step per commit.
- **Let every `git commit` run and leave it to the hooks.** A bad message would then fail inside git, after the earlier steps of the chain. Without hooks nothing would check it.
- **Rewrite the command to `cz-rs commit`.** Already rejected in 0002.

## Consequences

- The guard starts git for a readable `git commit`, to find the hooks and the rules. Commands without a commit still start none.
- `git commit -F <file>`, an editor and a message built from a variable stay refused, because the guard cannot read them.
- The message is not tidied: `cz-rs commit` wraps a long body, a plain `git commit` does not.
- The guard decides before the command runs. A step in the same line that removes the hooks in a way it does not know gets past it. [ADR 0011](0011-guardrail-not-security-boundary.md) covers this.

## Sources

- `plan` in `crates/cz-core/src/guard.rs`, `hooked` in `crates/cz-core/src/hooks.rs`
- `crates/cz-rs/tests/friction.rs`
- V6 in [SPEC-velocity.md](../specs/SPEC-velocity.md)
