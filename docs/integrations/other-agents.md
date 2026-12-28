# Other agents

`cz-rs setup` knows Claude Code, Codex, opencode and pi. This page connects any other agent. Use as many of the three levels as your agent supports.

| Your agent has | What you get |
|---|---|
| Nothing special | Git hooks check every commit |
| An instruction file | The same, and the agent uses the right command the first time |
| A hook before shell commands | The agent is also stopped before a force-push, `reset --hard`, or a push nobody approved |

## Git hooks

```sh
cz-rs setup
```

The `commit-msg` and `pre-commit` hooks run for every commit in this repo, and `pre-push` for every push where [it is needed](../commands.md#hook-commands), whichever program makes it. `--no-verify` skips them, and nobody is asked before a push.

## An instruction file

Add a line to the file your agent reads, often `AGENTS.md`:

```text
Commit with `cz-rs commit --type <type> --subject "<what changed>"`, never with `git commit` or `--no-verify`.
```

This is a request to the model. Nothing enforces it. Claude Code, Codex, opencode and pi do not need the line, because their hook says the same when it is needed.

## A hook before shell commands

Have the hook run `cz-rs agent-hook` and send this JSON on stdin:

```json
{"tool_input": {"command": "git push"}, "cwd": "/path/to/repo", "cz_dialog": false}
```

| Field | Meaning |
|---|---|
| `tool_input.command` | The shell command the agent wants to run |
| `cwd` | Where it runs. Without it, the folder of the hook process |
| `cz_dialog` | `true` when your hook can ask the user a yes or no question |
| `agent_id` | Any text when a subagent runs the command. It may then not publish, see [`subagent-publish`](../rules.md#subagent-publish) |

The exit code is 0 in every case below. Read the output:

- **No output:** let the command run. `cz-rs` answers within 5 seconds, with `deny` if it could not finish.
- **`permissionDecision` is `deny`:** block it and give `permissionDecisionReason` to the model. The reason names the command to use instead.
- **`permissionDecision` is `ask`:** ask the user. It is sent only when `cz_dialog` is `true`. Otherwise the answer is `deny`, and the reason says that the user can run `cz-rs approve`.

Input that is not JSON is denied. A command that `cz-rs` has no opinion about gives no output.

For an agent that passes JSON in this shape and blocks when the hook exits with 2, this script is enough:

```sh
#!/bin/sh
answer=$(cz-rs agent-hook)
[ -z "$answer" ] && exit 0
echo "$answer" >&2
exit 2
```

## Check

`cz-rs doctor` checks the git hooks, the author and the configuration. It cannot see a hook you connected yourself. Ask the agent to run `git commit -m wip`. It creates no commit: the git hook refuses that message too. The answer starts with `Commit through cz-rs` when your own hook is active.

## Remove

`cz-rs setup --undo` removes the git hooks. Remove your own hook and line by hand.

## Limits

- The hook sees the command text. A script that the agent writes and then runs is not looked into. The git hooks still check its commits.
- Programs started from a desktop icon can have a shorter `PATH` than your terminal, and then the hooks do not find `cz-rs`.
