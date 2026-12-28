# opencode

A small TypeScript plugin checks each shell command before opencode runs it. It refuses a raw `git commit` and names the right command. Before a push, opencode shows you its own permission dialog. It needs opencode 2.x.

## Install

Install `cz-rs`, then run this in your repository:

```sh
cz-rs setup --agent opencode
```

Restart opencode if it is running.

## What is written

One file, `.opencode/plugins/cz-rs.ts`. opencode loads it directly, there is nothing to build or download. You can commit it. Everyone who uses it then needs `cz-rs`.

Setup also adds the git hooks `commit-msg` and `pre-commit`. It writes nothing outside the repo.

## Trust

None. opencode loads plugins in the repo without asking.

## Check

```sh
cz-rs doctor
```

It names `opencode` when the hook is in place. To see it work, ask opencode to run `git commit -m wip`. The answer says `Commit through cz-rs`.

## All your repositories

```sh
cz-rs setup --global --agent opencode
```

This writes `~/.config/opencode/plugins/cz-rs.ts`. With both installed, opencode loads one of them and reports the other as `Duplicate plugin ID`. That is expected. In a repo that does not use `cz-rs`, raw `git commit` stays allowed. Destructive commands, `--no-verify` and publishing are still guarded.

## Remove

```sh
cz-rs setup --undo
```

This removes the hooks of every agent and the git hooks from the repo, and keeps your other settings. `cz-rs setup --global --undo` removes the global ones. An agent needs your approval for both.

## Limits

- `opencode run` cannot show a dialog, so a push is refused there. `--auto` does not approve it either. Push yourself.
- When `cz-rs` is not on the `PATH` or crashes, commands run unchecked. opencode shows no message about it. The git hooks refuse the commit.
- opencode 1.x has another plugin API and is not supported.
- The hook sees the command text. It does not look into a script that the agent writes and then runs. The git hooks still check its commits.
- A new version of opencode can change how hooks work. The tested versions and the reasons for this design are in [ADR 0030](../adr/0030-agent-integrations.md).
