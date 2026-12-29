# 0003. Support four agents through their own hooks

- Status: accepted, partly replaced by [0030](0030-agent-integrations.md)
- Recorded: 2026-12-28, after the code was written

## Context

Claude Code, Codex, opencode and pi each have a way to run code before a shell command. The four ways differ.

## Decision

`cz-rs setup` installs an entry in the agent's own project settings, or a small plugin file:

| Agent | File | Kind |
|---|---|---|
| Claude Code | `.claude/settings.json` | settings entry |
| Codex | `.codex/hooks.json` | settings entry |
| opencode | `.opencode/plugins/cz-rs.js` | plugin |
| pi | `.pi/extensions/cz-rs.ts` | plugin |

All four send the command to `cz-rs agent-hook`, which decides. The plugins hold no rules.

## Options rejected

- **A `git` wrapper earlier on the `PATH`.** Not recorded as considered.
- **An MCP server, or instructions in `AGENTS.md` alone.** Not recorded as considered. Neither can stop a command.
- **Changing the agent's settings for the whole machine.** Rejected: the spec forbids touching global agent or git config.

## Consequences

- Setup is per repository and `--undo` removes only what it added.
- The files can be committed, so the whole team gets the hooks. Everyone then needs `cz-rs` on their `PATH`.
- Each agent changes its hook format on its own schedule. A new release of an agent can switch the guard off without an error, so each one needs a repeated test.
- The opencode and pi plugins allow the command when `cz-rs` cannot run.
- Codex and pi keep the hook off until the user trusts it once.

## Sources

- [SPEC-stage-1.md](../specs/SPEC-stage-1.md), R9, R13 and Boundaries
- `crates/cz-core/src/setup.rs`, `crates/cz-core/plugins/`
