# Commands

`cz` and `cz-rs` are the same program. Hooks and messages use `cz-rs`.

| Command | Purpose |
|---|---|
| [`cz-rs commit`](#cz-rs-commit) | Commit staged changes with a checked message |
| [`cz-rs check`](#cz-rs-check) | Run the content and author checks without a commit |
| [`cz-rs setup`](#cz-rs-setup) | Install or remove the hooks in this repo |
| [`cz-rs owners`](#cz-rs-owners) | Show who owns the changed files |
| [`cz-rs protect`](#cz-rs-protect) | Compare the branch rules in `cz.toml` with the server, or apply them |
| [`cz-rs approve`](#cz-rs-approve) | Allow what an agent asked to do |
| [`cz-rs upgrade`](#cz-rs-upgrade) | Install the newest release of `cz-rs` itself |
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
| `--refs` | Issue that this mentions and leaves open, as `Refs #12`. Repeatable, written like `--closes` |
| `--message`, `-m` | The whole message. Repeat it for more paragraphs. Not together with the options above |
| `--all`, `-a` | Stage every tracked change first |
| `--amend` | Replace the last commit. Without a terminal and without a message, it keeps the old message |
| `--dry-run` | Check and print the message only. It does not scan files or check the author |
| `--retry` | Repeat the last refused commit with its message and options. Only `--type`, `--scope`, `--subject` and `--body` go with it, and each replaces that part |
| `-- <options>` | More options for `git commit`, for example `-- --signoff` |

```console
$ cz-rs commit --type fix --scope calc --subject "change subtraction to addition in add"
ok 4614f25 fix(calc): change subtraction to addition in add
```

The checks run in this order: message, then content and author, then git with the repo's own hooks. Nothing is committed when one of them blocks.

The word `commit` can be left out before any of these options: `cz-rs --amend`, `cz-rs -am "fix: ..."`.

### After a refusal

`--retry` works after `cz-rs`, git or a hook refused the commit. Send only the part that was wrong. The refusal ends with the options to use, and a proposed type is a guess:

```console
$ cz-rs commit --type ui --subject "align the header" --body "It moved on small screens."
error: unknown type "ui". Try: fix(ui): align the header (the type is a guess, use one of: build chore ci docs feat fix perf refactor revert style test)
Send only the correction: cz-rs commit --retry --type fix --scope ui
```

A new `--body` keeps the `BREAKING CHANGE:`, `Closes` and `Refs` lines. `--retry` refuses when `HEAD` has moved since, or when a newer attempt replaced the old one.

### Long lines in the body

A line of prose over 100 characters is broken at 72. Shorter lines stay as you wrote them. So do code blocks, inline code, indented text, lists, tables, quotes, headings, trailers and URLs. This applies to `cz-rs commit`, not to plain `git commit`.

### Messages that git words

`-m` and the `commit-msg` hook accept the same messages. These need no type: `Merge branch ...` and the other forms git and GitHub write, `Merge <x> into <y>`, `Revert "..."`, `Reapply "..."`, `Squashed commit of the following:`, `fixup!`, `squash!` and `amend!`. While a merge, a cherry-pick or a revert is open, any wording passes. "Merge the two parsers" is an ordinary change and needs a type.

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

## `cz-rs scan`

Looks for secrets, and only for those. Without arguments it reads the files here that git does not ignore.

| Option | Meaning |
|---|---|
| `<range>` | Read the lines that these commits add, for example `main..HEAD` |
| `--history` | Read every commit of every branch and tag. Not together with a range |
| `--json` | Print the findings as JSON. The value of a secret is never in it |

```console
$ cz-rs scan --history
error: 418808f1eabb:src/client.py:2: GitHub token, already pushed
1 already pushed: replace those keys at their providers now. Removing the line or the commit does not undo the leak
```

The exit code is 1 when a finding blocks, and 0 when there is none, when all are accepted, or when the rule `secret` is only `warn`. Accepted findings and paths that were not read are listed too. To accept one, see [Accept a finding](configuration.md#accept-a-finding).

In CI, fetch the whole history first. A shallow clone prints a warning, because older commits are missing. "Already pushed" means that a remote branch in this clone holds the commit.

## `cz-rs setup`

Writes the git hooks `commit-msg` and `pre-commit`, and one hook for each agent it finds. An agent is found when its program is on the `PATH`, or when the repo has its folder (`.claude`, `.codex`, `.opencode`, `.pi`).

| Option | Meaning |
|---|---|
| `--agent` | Install for this agent: `claude`, `codex`, `opencode` or `pi`. Repeatable. Replaces the search |
| `--undo` | Remove what setup installed. Without `--agent` it covers all four |
| `--global` | Change your own agent settings instead, for all your repos. Prints each file first. With `--undo` it removes only those |

You can run it again at any time. It keeps other settings and hooks, and never edits a hook it did not write. If one is in the way, it prints the line to add and exits 1. Setup for each agent is described under [Integrations](integrations/).

Without `--global`, setup writes only inside the repo. An agent needs your approval to run it with `--global` or `--undo`. In a repo that does not use `cz-rs`, a global hook still guards pushes and destructive commands, but leaves the commit format alone ([ADR 0030](adr/0030-agent-integrations.md)).

## `cz-rs doctor`

Reads the git hooks, the agent hooks, the configuration, the author and the login state of `gh`. It prints one `error:` line for each problem, with the command that fixes it, and exits 1. Without a problem it prints one `ok` line. It changes nothing.

## `cz-rs approve`

Shows what an agent asked to do and asks for a yes or no. It needs a terminal, and the guard refuses it when an agent runs it.

It shows the exact command, the branch, up to 21 commits that no remote has, and what the scanner finds in them.

Requests that an agent makes at the same commit within ten minutes wait together, at most five. One answer covers all of them, each for one use. A new wording of a request with the same first line takes the place of the old one. After your answer, the next request starts a new set, and what was not used ends.

| Situation | Result |
|---|---|
| Nothing is waiting | `ok nothing is waiting for approval`, exit 0 |
| You say yes | The agent can run each exact command shown once, within ten minutes, while `HEAD` stays the same |
| You say no, or press Esc | The requests shown are deleted, exit 0 |
| No terminal | `error: approval needs a person at a terminal`, exit 1 |

Claude Code, opencode, and pi with a user interface, ask in their own dialog. You do not need this command there.

## `cz-rs upgrade`

Installs the newest release from GitHub in place of the running `cz-rs` and `cz`. It prints both versions and the link to the notes first.

| Option | Meaning |
|---|---|
| `--check` | Only say whether a newer release exists |
| `--version` | Install this release, for example `0.2.0`. It can be older, or a prerelease. Without this option you never get either |
| `--rollback` | Go back to the program from before the last upgrade. A second time goes forward again |

```console
$ cz-rs upgrade
cz-rs 0.1.0 -> 0.2.0 in ~/.local/bin. Notes: https://github.com/H3xKatana/cz-rs/releases/tag/v0.2.0
ok cz-rs 0.2.0 installed in ~/.local/bin. Go back with: cz-rs upgrade --rollback
next: run cz-rs doctor in each repo you set up, it finds hooks older than this cz-rs
```

- It needs `curl` and `tar`. A proxy comes from `HTTPS_PROXY`, and `~/.curlrc` is ignored.
- The archive must match `SHA256SUMS`. If `gh` is installed and logged in, it must also confirm that the release workflow built the archive. The new program must start before it replaces the old one. If any of this fails, nothing changes and the exit code is 1.
- The program from before stays in `.cz-rs-upgrade/old`, beside the installed one. If a new version does not start, run that one: `~/.local/bin/.cz-rs-upgrade/old/cz-rs upgrade --rollback`.
- If `cargo install` or a package manager installed `cz-rs`, or you cannot write to its folder, it changes nothing and prints what to run instead. It never uses `sudo`.
- When an agent runs it, or a script without a terminal, a person must agree with [`cz-rs approve`](#cz-rs-approve). Until then the exit code is 5.

`cz-rs` also tells you about a new release after other commands, and can install it by itself. See [Upgrades](configuration.md#upgrades).

## `cz-rs owners`

Groups the changed files by their owners in `CODEOWNERS`. Without an argument it takes everything this branch changed since it left the default branch, with uncommitted and new files. With a commit it takes the changes since then, and with a range such as `main..HEAD` the changes in it.

```console
$ cz-rs owners
@ann: src/login.rs
@bob @acme/docs: docs/login.md
no owner: notes.txt
ok 3 changed files by .github/CODEOWNERS
```

It reads the first of `.github/CODEOWNERS`, `CODEOWNERS` and `docs/CODEOWNERS`, as GitHub does. Lines that GitHub skips are printed as errors, and the exit code is 1. It does not ask GitHub whether an owner exists.

## `cz-rs protect`

Compares [`[protect]`](configuration.md#protected-branches) in the repo's `cz.toml` with the rulesets on GitHub. It changes nothing.

| Option | Meaning |
|---|---|
| `--apply` | Change the server to match, after a person agrees to the exact list |

| Exit code | Meaning |
|---|---|
| 0 | No difference, or the file protects nothing |
| 1 | Error, or the change did not show afterwards |
| 3 | The server differs. Use this in CI to notice drift |
| 5 | A person has to approve first |

```console
$ cz-rs protect
acme/app differs from cz.toml:
main:
  + no force push
  + no deletion
  + pull request required
  + reviews 0 -> 1
warning: main: LOCKOUT: only one person can write to this repo, and GitHub does not let authors approve their own pull request. Nothing could be merged. Use reviews = 0
Change the server with: cz-rs protect --apply
```

`--apply` writes one ruleset for each branch or pattern, named `cz-rs: <branch>`. It never touches other rulesets or classic branch protection, and never deletes a ruleset. In its own ruleset it keeps every rule, setting and bypass entry that the file does not mention. A setting that the file lowers is shown as `weaker, removes:`. Afterwards it reads the rules back and fails when they do not match.

Applying needs admin rights on the repo. A fine-grained token needs write access to Administration, a classic one the `repo` scope. Comparing needs only read access. Private repos need a paid plan for rulesets.

Classic branch protection is reported but not compared: a repo that uses only that shows as different.

## Hook commands

These are hidden from `--help`. `cz-rs setup` writes them into the hooks, and `pre-push` only when [protected branches](configuration.md#protected-branches) or [`code-owner`](rules.md#code-owner) are set.

| Command | Called by | Behaviour |
|---|---|---|
| `cz-rs pre-commit` | git | Checks content and author, exits 1 to stop the commit |
| `cz-rs commit-msg <file>` | git | Removes AI credit lines from the message file, then checks it |
| `cz-rs pre-push <remote> [<url>]` | git | Reads the refs from stdin, checks [protected branches](configuration.md#protected-branches) and [code owners](rules.md#code-owner), exits 1 to stop the push |
| `cz-rs agent-hook` | agents | Reads one JSON event on stdin and decides about its shell command |

`commit-msg` accepts [messages that git words](#messages-that-git-words).

### Connect another tool to `agent-hook`

Send one JSON object:

| Field | Meaning |
|---|---|
| `tool_input.command` | The shell command. Without it, everything is allowed |
| `cwd` | Folder the command runs in. Default: the current folder |
| `cz_dialog` | `true` when your tool can ask the user itself |
| `agent_id` | Any text when a subagent runs the command. Leave it out for the main agent. See [`subagent-publish`](rules.md#subagent-publish) |

No output means that the command may run. Otherwise the answer is one line of JSON. Read `permissionDecision` in it: `deny`, or `ask` when your tool said that it has a dialog. `permissionDecisionReason` holds the text for the agent or the user.

```console
$ echo '{"tool_input": {"command": "git reset --hard"}}' | cz-rs agent-hook
{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"reset --hard discards work. Run: git stash push -u"}}
```

The exit code is 0 in every case, so do not use it as the answer. Input that is not JSON is denied.
