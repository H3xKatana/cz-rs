# Claude Code

A hook checks each shell command before Claude Code runs it. It refuses a raw `git commit` and names the right command. Before a push, Claude Code shows you its own yes or no dialog.

## Install

Install `cz-rs`, then run this in your repository:

```sh
cz-rs setup --agent claude
```

Restart Claude Code if it is running.

## What is written

One `PreToolUse` entry in `.claude/settings.json`, for the tools `Bash` and `PowerShell`. Your other settings stay. You can commit the file. Everyone who uses it then needs `cz-rs`.

Setup also adds the git hooks `commit-msg` and `pre-commit`. It writes nothing outside the repo.

## Trust

The hook itself has no trust step.

## Check

```sh
cz-rs doctor
```

It names `claude` when the hook is in place. To see it work, ask Claude Code to run `git commit -m wip`. The answer says `Commit through cz-rs`.

## All your repositories

```sh
cz-rs setup --global --agent claude
```

This adds the same entry to `~/.claude/settings.json`. With both installed, Claude Code runs the check once. In a repo that does not use `cz-rs`, raw `git commit` stays allowed. Destructive commands, `--no-verify` and publishing are still guarded.

## Remove

```sh
cz-rs setup --undo
```

This removes the hooks of every agent and the git hooks from the repo, and keeps your other settings. `cz-rs setup --global --undo` removes the global ones. An agent needs your approval for both.

## Limits

- `claude -p` cannot show a dialog, so a push is refused there. Push yourself.
- When `cz-rs` is not on the `PATH` or crashes, commands run unchecked. Claude Code shows a hook error. The git hooks refuse the commit.
- The hook does not run with `disableAllHooks`, or when `--setting-sources` leaves the file out.
- If the `cz-rs` process is killed from outside, Claude Code runs the command. The git hooks still check the commit.
- The hook sees the command text. It does not look into a script that the agent writes and then runs. The git hooks still check its commits.
- A new version of Claude Code can change how hooks work. The tested versions and the reasons for this design are in [ADR 0030](../adr/0030-agent-integrations.md).
