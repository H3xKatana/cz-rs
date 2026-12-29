# Set up cz-rs: instructions for an agent

Your user gave you this page so that you install `cz-rs` and connect it to yourself in the current repository. Do the steps in order and run every check. `cz-rs` checks git commits for people and agents and refuses the ones that break the rules.

Limits:

- Change only this repository and the install folder. Do not use `sudo`.
- Use the repo setup in step 3. Use `cz-rs setup --global` only when your user asks for hooks in all repositories.
- Do not edit shell profiles, `AGENTS.md` or existing git hooks unless your user agrees.
- Do not commit or push. Your user decides that at the end.

## 1. Check the repository and the program

```sh
git rev-parse --show-toplevel
cz-rs --version
```

- The first command fails: **stop** and ask which repository to use.
- The second prints a version: go to step 3.

## 2. Install

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install/install.sh -o /tmp/cz-rs-install.sh
sh /tmp/cz-rs-install.sh
```

Windows, in PowerShell:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install/install.ps1)))
```

The script checks the download against `SHA256SUMS`, installs `cz-rs` to a user folder, and prints `ok cz-rs <version> installed in <folder>`.

- It says `cannot download .../SHA256SUMS`: there is no release yet, or no network. If `cargo --version` works, run `cargo install --locked --git https://github.com/H3xKatana/cz-rs cz-rs`. Otherwise **stop** and report the error.
- It says `no build for`: use the same `cargo install` command, or **stop**.
- It says `does not match its checksum`: **stop**. Do not retry with another source and do not skip the check.
- It prints a line that adds the folder to `PATH`: **stop**. Show your user that line, ask them to add it and to start you again from a new terminal. Hooks find `cz-rs` through the `PATH` you were started with, so a change inside your own shell is not enough. Continue at step 1 after that.

## 3. Install the hooks

Use your own name: `claude`, `codex`, `opencode` or `pi`.

```sh
cz-rs setup --agent <name>
```

Success exits with 0 and prints each file it wrote, then `ok hooks active in this repo`. Running it again is safe.

- You are another agent: run `cz-rs setup` for the git hooks, then read [other-agents.md](other-agents.md).
- It says `is not ours to edit`: the repo already has that git hook. Show your user the file, the line and the place that the message names. Add it there when they agree, then run setup again.
- It says `left unchanged` or `differs from the cz-rs version`: **stop** and show the message. The file has content that setup will not overwrite.

## 4. Check

```sh
cz-rs doctor
```

It prints one `ok` line and exits with 0, or one `error:` line per problem with the fix.

- Run the fix yourself when it is a `cz-rs setup` command.
- **Stop** and show the line when it needs your user: an author name, a login, `PATH`, or a file that somebody wrote.
- A `note:` line blocks nothing. Pass it on.

Then check that the guard answers:

```sh
echo '{"tool_input":{"command":"git commit -m wip"}}' | cz-rs agent-hook
```

The output contains `"permissionDecision":"deny"`.

## 5. Report

Tell your user:

1. The files setup wrote. Ask whether to commit the ones in the repository. Everyone who then uses this agent here needs `cz-rs` installed.
2. The trust step, if setup printed one. Only a person can do it.
3. To restart you, and then to ask you to run `git commit -m wip`. It creates no commit: the git hook refuses that message too. When your hook is active, the answer starts with `Commit through cz-rs`. When git says there is nothing to commit, or the answer starts with `error: header`, only the git hook works: run `cz-rs doctor` and check the trust step.

To remove everything: `cz-rs setup --undo`.
