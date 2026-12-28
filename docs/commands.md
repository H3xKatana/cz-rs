# Commands

`cz` and `cz-rs` are the same program. Hooks and messages use `cz-rs`.

| Command | Purpose |
|---|---|
| [`cz-rs commit`](#cz-rs-commit) | Commit staged changes with a checked message |
| [`cz-rs check`](#cz-rs-check) | Run the content and author checks without a commit |
| [`cz-rs setup`](#cz-rs-setup) | Install or remove the hooks in this repo |
| [`cz-rs approve`](#cz-rs-approve) | Allow what an agent asked to do |
| `cz-rs <anything else>` | Runs `git <anything else>` |
| [Hook commands](#hook-commands) | Called by git and by agents, not by people |

`cz-rs` without a command is `cz-rs commit`.

`-C <folder>` before the command runs it in that folder, as in git. With any other option before the command, the whole line goes to git: `cz-rs -c user.name=x commit` is a plain `git commit`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. Warnings do not change this |
| 1 | Refused or failed. The reason is on stderr after `error:` |
| 2 | Wrong options |
| other | From git, when the command was handed to git. For example, `cz-rs status --bogus` exits 129 |

Results go to stdout. Errors and warnings go to stderr.

## `cz-rs commit`

Commits what is staged. In a terminal it asks for whatever the options leave out. Without a terminal it never waits: `--type` and `--subject`, or `-m`, are required.

| Option | Meaning |
|---|---|
| `--type` | Type of change, for example `fix`. See [`types`](configuration.md#types) |
| `--scope` | Part of the project |
| `--subject` | What changed, in one line, without the type |
| `--body` | Why it changed |
| `--breaking` | What breaks for users. Adds `!` to the header and a `BREAKING CHANGE:` footer |
| `--closes` | Issue that this closes. Repeatable. A number becomes `Closes #12`, other text such as `owner/repo#3` or a URL is kept |
| `--message`, `-m` | The whole message. Repeat it for more paragraphs. Not together with the options above |
| `--all`, `-a` | Stage every tracked change first |
| `--amend` | Replace the last commit |
| `--dry-run` | Check and print the message only. It does not scan files or check the author |
| `--retry` | Repeat the last failed commit with its message and options. Not together with other options |
| `-- <options>` | More options for `git commit`, for example `-- --signoff` |

```console
$ cz-rs commit --type fix --scope calc --subject "change subtraction to addition in add"
ok 4614f25 fix(calc): change subtraction to addition in add
```

The checks run in this order: message, then content and author, then git with the repo's own hooks. Nothing is committed when one of them blocks.

`--retry` works after git or a hook refused the commit. It refuses when `HEAD` has moved since, or when a newer attempt replaced the old one.

## `cz-rs check`

Checks the staged changes and the author with the same rules as a commit. It does not check a message.

It also lists untracked files that `.gitignore` misses, as lines you can add to it. That list alone does not change the exit code.

```console
$ cz-rs check
add to .gitignore:
*.log
node_modules/
ok nothing blocks a commit
```

When one finding blocks, only the blocking findings are shown. Fix them and run it again to see the warnings.

## `cz-rs setup`

Writes the git hooks `commit-msg` and `pre-commit`, and one hook for each agent it finds. An agent is found when its program is on the `PATH`, or when the repo has its folder (`.claude`, `.codex`, `.opencode`, `.pi`).

| Option | Meaning |
|---|---|
| `--agent` | Install for this agent: `claude`, `codex`, `opencode` or `pi`. Repeatable. Replaces the search |
| `--undo` | Remove what setup installed. Without `--agent` it covers all four |

You can run it again at any time. It keeps other settings and hooks, and never edits a hook it did not write. If one is in the way, it prints the line to add and exits 1. Setup for each agent is described under [Integrations](integrations/).

## `cz-rs approve`

Shows what an agent asked to do and asks for a yes or no. It needs a terminal, and the guard refuses it when an agent runs it.

It shows the exact command, the branch, up to 21 commits that no remote has, and what the scanner finds in them.

| Situation | Result |
|---|---|
| Nothing is waiting | `ok nothing is waiting for approval`, exit 0 |
| You say yes | The agent can run that exact command once, within ten minutes, while `HEAD` stays the same |
| You say no, or press Esc | The request is deleted, exit 0 |
| No terminal | `error: approval needs a person at a terminal`, exit 1 |

Claude Code, and pi with a user interface, ask in their own dialog. You do not need this command there.

## Hook commands

These are hidden from `--help`. `cz-rs setup` writes them into the hooks.

| Command | Called by | Behaviour |
|---|---|---|
| `cz-rs pre-commit` | git | Checks content and author, exits 1 to stop the commit |
| `cz-rs commit-msg <file>` | git | Removes AI credit lines from the message file, then checks it |
| `cz-rs agent-hook` | agents | Reads one JSON event on stdin and decides about its shell command |

`commit-msg` accepts messages that git wrote: merges, reverts, squashes and `fixup!`.

### Connect another tool to `agent-hook`

Send one JSON object:

| Field | Meaning |
|---|---|
| `tool_input.command` | The shell command. Without it, everything is allowed |
| `cwd` | Folder the command runs in. Default: the current folder |
| `cz_dialog` | `true` when your tool can ask the user itself |

No output means that the command may run. Otherwise the answer is one line of JSON. Read `permissionDecision` in it: `deny`, or `ask` when your tool said that it has a dialog. `permissionDecisionReason` holds the text for the agent or the user.

```console
$ echo '{"tool_input": {"command": "git reset --hard"}}' | cz-rs agent-hook
{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"reset --hard discards work. Run: git stash push -u"}}
```

The exit code is 0 in every case, so do not use it as the answer. Input that is not JSON is denied.
