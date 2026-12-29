# pi

A small TypeScript extension checks each shell command before pi runs it. It refuses a raw `git commit` and names the right command. Before a push, pi asks you to confirm.

## Install

Install `cz-rs`, then run this in your repository:

```sh
cz-rs setup --agent pi
```

Restart pi if it is running.

## What is written

One file, `.pi/extensions/cz-rs.ts`. pi loads it directly, there is nothing to build or download. You can commit it. Everyone who uses it then needs `cz-rs`.

Setup also adds the git hooks `commit-msg` and `pre-commit`. It writes nothing outside the repo.

## Trust

pi loads extensions from a repo only after you trust the project. Say yes when it asks at the start. Until then only the git hooks work.

## Check

```sh
cz-rs doctor
```

It names `pi` when the hook is in place. To see it work, ask pi to run `git commit -m wip`. The answer says `Commit through cz-rs`.

`doctor` reads the file. It cannot see whether you trusted the project.

## All your repositories

```sh
cz-rs setup --global --agent pi
```

This writes `~/.pi/agent/extensions/cz-rs.ts`, which needs no project trust. With both installed, the first copy answers and the other one skips the command. In a repo that does not use `cz-rs`, raw `git commit` stays allowed. Destructive commands, `--no-verify` and publishing are still guarded.

## Remove

```sh
cz-rs setup --undo
```

This removes the hooks of every agent and the git hooks from the repo, and keeps your other settings. `cz-rs setup --global --undo` removes the global ones. An agent needs your approval for both.

## Limits

- `pi -p` cannot ask you. A push is refused, and the message asks you to run `cz-rs approve` in a terminal. The agent can then repeat that exact command.
- When `cz-rs` is not on the `PATH` or crashes, commands run unchecked. pi says so once. The git hooks refuse the commit.
- The extension checks the tools `bash` and `powershell`. A tool from another extension that runs commands is not checked.
- The hook sees the command text. It does not look into a script that the agent writes and then runs. The git hooks still check its commits.
- A new version of pi can change how hooks work. The tested versions and the reasons for this design are in [ADR 0030](../adr/0030-agent-integrations.md).
