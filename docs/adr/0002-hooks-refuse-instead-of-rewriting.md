# 0002. Refuse a command and name the right one, do not rewrite it

- Status: accepted, partly replaced by [0030](0030-agent-integrations.md)
- Recorded: 2026-12-28, after the code was written

## Context

An agent runs `git commit -m "fixed stuff"`. The hook sees the command before it runs. It can refuse it, or replace it with a better one.

## Decision

The hook refuses the command, and the refusal says what to run instead. The agent then writes the type, the subject and the reason itself. The spec limits a refusal to 200 bytes, as a stand-in for tokens.

## Options rejected

- **Rewrite `git commit` to `cz-rs commit`.** Reason not recorded. A rewrite would have to invent the type and the reason, which the original command does not contain.
- **Only check the result in a git hook.** Reason not recorded. A git hook sees commits, but not `reset --hard`, a force-push or `--no-verify`. It stays as the second check.

## Consequences

- A bad attempt costs the agent one extra round trip.
- A refused chain such as `git add . && git commit` runs nothing, so the refusal says that the other steps must be repeated.
- opencode hooks can change a call but cannot refuse it. Its plugin replaces a refused command with one that prints the reason and exits 1. That is the only rewrite.
- The guard has to read shell syntax: chains, quotes, `$(...)`, heredocs and wrappers. That parser is the most complex part of the code, and its memory use needs a test.

## Sources

- Commit `14b59f9`: "cz-rs refuses those commands and says what to run instead"
- [SPEC-stage-1.md](../specs/SPEC-stage-1.md), R4 and R6
- `crates/cz-core/src/guard.rs`, `crates/cz-core/plugins/opencode.js`
