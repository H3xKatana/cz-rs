# 0030. Native hooks for Claude Code and Codex, TypeScript plugins for opencode and pi

- Status: accepted
- Recorded: 2026-12-28
- Replaces: the opencode rewrite described in [0002](0002-hooks-refuse-instead-of-rewriting.md), and in [0003](0003-native-hooks-for-four-agents.md) the opencode file and the rule against global settings

## Context

`cz-rs` must see a shell command before an agent runs it, refuse it with a reason, or ask a person. All rules stay in the Rust program. An integration only passes the command in and the answer out.

We preferred, in this order: a TypeScript plugin, an official plugin or skill, one line in `AGENTS.md`. A native hook wins when it is faster or more stable.

## Decision

| | Claude Code | Codex | opencode | pi | Any other agent |
|---|---|---|---|---|---|
| Form | JSON hook | JSON hook | TypeScript plugin | TypeScript extension | One line in `AGENTS.md` |
| In the repo | `.claude/settings.json` | `.codex/hooks.json` | `.opencode/plugins/cz-rs.ts` | `.pi/extensions/cz-rs.ts` | |
| With `--global` | `~/.claude/settings.json` | `~/.codex/hooks.json` | `~/.config/opencode/plugins/` | `~/.pi/agent/extensions/` | |
| Can refuse | Yes | Yes | Yes, by an error | Yes | No |
| Can ask a person | Yes | No, `cz-rs` refuses and names `cz-rs approve` | Yes | Yes | No |
| Trust step | None for the hook | Trust the folder, then the hook | None | Trust the project | |
| Text added to every session | 0 | 0 | 0 | 0 | 110 characters |

The line for `AGENTS.md` is a hint. A model can ignore it, and nothing enforces it except the git hooks:

```text
Commit with `cz-rs commit --type <type> --subject "<what changed>"`, never with `git commit` or `--no-verify`.
```

**Why the four agents with a hook get no instruction text.** `cz-rs setup` adds no line and no skill for them. The refusal names the right command at the moment it is needed, and costs nothing in the other sessions. The studies we found support this:

- Context files did not generally improve task success and raised cost by over 20% on average ([arXiv 2602.11988](https://arxiv.org/abs/2602.11988)). A second study found no measurable effect on correctness either ([arXiv 2607.27250](https://arxiv.org/abs/2607.27250)).
- Specific instructions are followed. Agents used repo-specific tools 2.5 times per task when the file named them, and under 0.05 times when it did not ([arXiv 2602.11988](https://arxiv.org/abs/2602.11988)). So the line for agents without a hook is one sentence that names the command.
- The evidence on cost conflicts. On 124 pull requests, `AGENTS.md` came with a 29% lower median runtime and 17% fewer output tokens ([arXiv 2601.20404](https://arxiv.org/abs/2601.20404)).

None of these studies tested `cz-rs`.

**Why Claude Code and Codex get no TypeScript.** Codex has no TypeScript extension system. Claude Code has one, called mods, but its own guide points to a settings hook for blocking a command with an existing program. A mod must be installed as a plugin and an organisation can turn it off. Starting Node for each command would cost more than the check:

| One check, 200 runs, two rounds | Median | 95th percentile |
|---|---|---|
| Native hook: `sh -c "cz-rs agent-hook"` | 2.0 ms | 2.5 ms |
| TypeScript inside the running agent | 1.6 to 1.8 ms | 2.1 to 2.4 ms |
| TypeScript in a new Node process | 26 ms | 30 ms |

Measured with a release build and Node 22 in a Linux container.

**Shared code.** `plugins/core.ts` calls the program and reads the answer. `opencode.ts` and `pi.ts` add only what their agent needs. `cz-rs setup` joins the core and one plugin into one file, so nothing has to be built or downloaded. Both agents load TypeScript directly.

**When something fails:**

| `cz-rs` | What happens, the same in all four agents |
|---|---|
| Is not installed, crashes, or is killed from outside | The command runs, the git hooks still refuse a commit |
| Panics or needs more than 5 seconds for a command it must check | Refused, with the reason |
| Does not answer at all | opencode and pi stop waiting after 10 seconds and run the command. Claude Code and Codex wait up to 600 seconds, their default |

A broken program does not block, because that would stop the agent's other work ([SPEC-velocity](../specs/SPEC-velocity.md), V11). The files can also be committed, and a colleague may not have `cz-rs`. A command that the guard has nothing to say about, such as `ls` or `git status`, is let through before any git process starts, so a git that hangs cannot stop it.

Claude Code has `onFailure: "block"` since 2.1.295. We do not use it, for the same reason.

**Global setup** is off by default. `cz-rs setup` writes only inside the repo, and `cz-rs setup --global` writes only to the user's own agent settings. An agent needs a person's approval for `setup --global` and `setup --undo`.

A repo that never chose `cz-rs` still gets the guard for destructive commands, `--no-verify` and publishing, but its raw `git commit` is allowed. What protects the person follows the person. The commit format belongs to the repo. A repo has chosen `cz-rs` when it has a `cz-rs.toml`, our agent file, or a git hook that calls `cz-rs`.

**Both installed at once.** There is one answer:

| Agent | Which one answers |
|---|---|
| Claude Code | Both files hold the same entry, and Claude Code runs it once |
| Codex | The global hook, once it is trusted. The repo hook starts but stays silent |
| opencode | The first plugin loaded. Both have the same id |
| pi | The first copy that sees the call. The other one skips it |

## Options rejected

- **A Claude Code or Codex marketplace plugin.** The program must be installed anyway, and it already carries the matching files. A plugin is a second thing to update. Both agents would run its copy next to the repo hook.
- **An npm or pi package.** Same reason: two versions that can drift apart.
- **A skill.** Its name and description are in the context of every session. A refusal is under 200 bytes and appears only after a mistake. We would ship a skill only if a measurement shows that it saves more characters than it adds.
- **An MCP server.** The model chooses whether to call it, so it cannot stop a shell command.
- **Codex `.rules` files.** They match command prefixes, so they cannot check a message or read a chain with our rules.
- **Global setup by default.** It changes repos and settings the user did not name.

## Consequences

- Setup replaces an unedited plugin from version 0.1.0. An edited one is left alone and reported.
- `opencode-0.1.0.js` and `pi-0.1.0.ts` stay in the source for that upgrade. When a plugin changes after a release, keep the released text in the same way.
- opencode 1.x has another plugin API. The new file does not work there.
- Each agent changes its hooks on its own schedule, so the test with the real programs has to be repeated.

## Tested

The real programs ran in a container without network, against a scripted model. Each one had a raw `git commit` refused and the corrected commit accepted.

| Agent | Versions run | Approval dialog |
|---|---|---|
| Claude Code | 2.1.358 | Yes and no, in the terminal UI |
| Codex | 0.180.0, 0.145.0 | Not supported by Codex |
| opencode | 2.6.7, 2.4.2 | Yes and no, in the terminal UI of 2.6.7 |
| pi | 1.12.0, 1.6.0 | Yes and no, over RPC with 1.12.0 |

Not run: Windows, macOS, and every other agent. Per their documentation, Cursor and Copilot CLI also read hooks from `.claude/settings.json`.

## Sources

Read on 2026-12-28, for the newest versions in the table above.

- Claude Code: [hooks](https://code.claude.com/docs/en/hooks.md) (decisions, failures, `onFailure`, one run per handler), [mods](https://code.claude.com/docs/en/plugins/mods/overview.md), [marketplaces](https://code.claude.com/docs/en/plugins/create-marketplace.md), [skills](https://code.claude.com/docs/en/skills.md) (listing in the context)
- Codex: [hooks](https://learn.chatgpt.com/docs/hooks.md) (trust, `ask` not supported, failures), [plugins](https://developers.openai.com/plugins/build/plugins.md), source at [rust-v0.180.0](https://github.com/openai/codex/tree/rust-v0.180.0)
- opencode: [plugins](https://opencode.ai/docs/build/plugins.md), [permissions](https://opencode.ai/docs/permissions.md), [migration from 1.x](https://opencode.ai/docs/migrate-v1.md), source at [v2.6.7](https://github.com/anomalyco/opencode/tree/v2.6.7). `required` in a permission request is in the source but not in the documentation
- pi: `docs/extensions.md`, `docs/packages.md` and `docs/security.md` in the package [`@earendil-works/pi-coding-agent` 1.12.0](https://www.npmjs.com/package/@earendil-works/pi-coding-agent/v/1.12.0)
- [AGENTS.md](https://agents.md)
- Tools with the same shape, one program that installs a native hook per agent: [RTK](https://github.com/rtk-ai/rtk), [Entire](https://github.com/entireio/cli), [Beads](https://github.com/gastownhall/beads)
