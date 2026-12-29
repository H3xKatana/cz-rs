# 0011. The guard prevents mistakes, it is not a security boundary

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

The agent runs with the user's rights. It can write scripts, edit files in `.git` and call programs the guard does not know.

## Decision

The guard stops common mistakes, and says so in public. It does not try to stop an agent that sets out to avoid it. Real limits belong on the server: branch protection, required reviews and scoped tokens.

## Options rejected

- **Full isolation, such as a container or a separate user.** Reason not recorded. It would have to control the agent, not only git.
- **Claim protection and close gaps as they are found.** Reason not recorded. The known gaps below show that the claim would be false.

## Consequences

- Documentation must not call this a security tool.
- A bypass that an honest agent can hit by accident is a bug. A bypass that needs intent is a known limit.
- Git hooks give a second check for commits, but `git commit --no-verify` skips them outside the guard.
- Some destructive commands pass today, for example `git checkout -- .` and `git restore .`. (Corrected on 2026-12-29: `git branch -D` and `git stash drop` are refused now.)
- Known ways past an approval: another default remote (`remote.pushDefault`) after a yes to a plain `git push`, a copy of a repo together with an unused yes, a hook file that is edited to do nothing but still calls `cz-rs`, and a terminal that an agent opens with an empty environment to run `cz-rs approve`. Each needs intent.

## Sources

- [Goal and capability map](../specs/README.md), section Not doing
- `crates/cz-core/src/guard.rs`
