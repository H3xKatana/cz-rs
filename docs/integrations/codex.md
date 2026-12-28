# Codex

A hook checks each shell command before Codex runs it. It refuses a raw `git commit` and names the right command.

## Install

Install `cz-rs`, then run this in your repository:

```sh
cz-rs setup --agent codex
```

Restart Codex if it is running.

## What is written

One `PreToolUse` entry in `.codex/hooks.json`. Your other hooks stay. You can commit the file. Everyone who uses it then needs `cz-rs`.

Setup also adds the git hooks `commit-msg` and `pre-commit`. It writes nothing outside the repo.

## Trust

Codex needs two approvals. Until you give both, the hook stays off and only the git hooks work.

1. Trust the folder when Codex asks at the start.
2. Run `/hooks` in Codex and approve `cz-rs agent-hook`. Do it again when the entry changes.

## Check

```sh
cz-rs doctor
```

It names `codex` when the hook is in place. To see it work, ask Codex to run `git commit -m wip`. The answer says `Commit through cz-rs`.

`doctor` reads the file. It cannot see whether you approved the hook.

## All your repositories

```sh
cz-rs setup --global --agent codex
```

This adds an entry to `~/.codex/hooks.json`. Approve it once with `/hooks`. With both installed and approved, the global hook answers and the repo hook stays silent. In a repo that does not use `cz-rs`, raw `git commit` stays allowed. Destructive commands, `--no-verify` and publishing are still guarded.

## Remove

```sh
cz-rs setup --undo
```

This removes the hooks of every agent and the git hooks from the repo, and keeps your other settings. `cz-rs setup --global --undo` removes the global ones. An agent needs your approval for both.

## Limits

- Codex hooks cannot ask you a question. A push is refused, and the message asks you to run `cz-rs approve` in a terminal. The agent can then repeat that exact command.
- When `cz-rs` is not on the `PATH` or crashes, commands run unchecked. Codex shows a failed hook. The git hooks refuse the commit.
- `codex exec` also needs both approvals. In 0.180.0 it ignored folder trust given with `-c`, so the trust has to be in `config.toml`.
- `--dangerously-bypass-hook-trust` with an unapproved global hook runs both hooks, and both can answer.
- If the `cz-rs` process is killed from outside, Codex runs the command. The git hooks still check the commit.
- The hook sees the command text. It does not look into a script that the agent writes and then runs. The git hooks still check its commits.
- A new version of Codex can change how hooks work. The tested versions and the reasons for this design are in [ADR 0030](../adr/0030-agent-integrations.md).
