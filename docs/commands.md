# Commands

| Command | Purpose |
|---|---|
| [`cz-rs commit`](#cz-rs-commit) | Commit staged changes with a checked message |
| [`cz-rs check`](#cz-rs-check) | Run the content and author checks without a commit |
| [`cz-rs scan`](#cz-rs-scan) | Look for secrets in the files or in the history |
| [`cz-rs setup`](#cz-rs-setup) | Install or remove the hooks in this repo |
| [`cz-rs owners`](#cz-rs-owners) | Show who owns the changed files |
| [`cz-rs protect`](#cz-rs-protect) | Compare the branch rules in `cz-rs.toml` with the server, or apply them |
| [`cz-rs approve`](#cz-rs-approve) | Allow what an agent asked to do, and the jobs of this repo |
| [`cz-rs pause`](#cz-rs-pause) | Let agents work without the guard for a while |
| [`cz-rs run`](#cz-rs-run) | Run the repo's jobs by hand or in CI |
| [`cz-rs import`](#cz-rs-import) | Print the jobs of a lefthook configuration in our format |
| [`cz-rs upgrade`](#cz-rs-upgrade) | Install the newest release of `cz-rs` itself |
| [`cz-rs doctor`](#cz-rs-doctor) | Say what is wrong with the setup and how to fix it |
| [`cz-rs stats`](#cz-rs-stats) | Show how often the rules helped or got in the way |
| [`cz-rs start`](#cz-rs-start) | Start a branch, if you want in its own folder |
| [`cz-rs sync`](#cz-rs-sync) | Merge the base into the current branch |
| [`cz-rs finish`](#cz-rs-finish) | Remove merged branches and their worktrees |
| [`cz-rs trees`](#cz-rs-trees) | List, open and clean up worktrees |
| [`cz-rs undo`](#cz-rs-undo) | Reverse the last commit, start, sync or finish |
| [`cz-rs split`](#cz-rs-split) | Propose how to split a mixed change |
| [`cz-rs changelog`](#cz-rs-changelog) | Draft changelog entries from the commits |
| [`cz-rs release`](#cz-rs-release) | Prepare, tag and push a release |
| [`cz-rs pr`](#cz-rs-pr) | Open or update a pull request |
| [`cz-rs issue`](#cz-rs-issue) | Open an issue |
| [`cz-rs watch`](#cz-rs-watch) | Wait for CI, show failures and comments |
| [`cz-rs ship`](#cz-rs-ship) | `check`, `pr` and `watch` in one |
| [`cz-rs brief`](#cz-rs-brief) | Show a short diff |
| [`cz-rs stack`](#cz-rs-stack) | Work on a chain of branches |
| [`cz-rs queue`](#cz-rs-queue) | Use the merge queue |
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
| 3 | A check failed, or the pull request conflicts with its base. From `watch`, `ship` and `release --push` |
| 4 | Time was up before CI had finished. From the same commands |
| 5 | A person is needed. The command waits for `cz-rs approve`, or the text says what else |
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

It says when `cz-rs.toml` has an edit that is ignored because it is not committed.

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
| `<range>` | Read the messages of these commits and the lines they add, for example `main..HEAD` |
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

Writes the git hooks `commit-msg` and `pre-commit`, `pre-push` when [something needs it](#hook-commands), and one hook for each agent it finds. An agent is found when its program is on the `PATH`, or when the repo has its folder (`.claude`, `.codex`, `.opencode`, `.pi`).

| Option | Meaning |
|---|---|
| `--agent` | Install for this agent: `claude`, `codex`, `opencode` or `pi`. Repeatable. Replaces the search |
| `--undo` | Remove what setup installed. Without `--agent` it covers all four |
| `--global` | Change your own agent settings instead, for all your repos. Prints each file first. With `--undo` it removes only those |

You can run it again at any time. It keeps other settings and hooks, and never edits a hook it did not write. If one is in the way, it prints what to do and exits 1. It says `ok` only when git runs our checks before anything else in each hook. The [pre-commit framework](jobs.md#keep-pre-commit) and [lefthook](jobs.md#keep-lefthook) keep working without a step from you. Setup for each agent is described under [Integrations](integrations/).

A settings file is replaced in one step, so a full disk leaves the old one whole. `--undo` leaves a settings file alone when taking out our entry would drop a repeated key, or when the file is not valid JSON. It still does the rest, then names the file and exits 1.

Setup keeps a copy of your settings from before, readable only by you, and `--undo` brings it back when nothing else changed the file since. If you edited the file, `--undo` removes only our entry. The copy is in `.git` for a repo and in `~/.config/cz-rs` with `--global`, and goes away with `--undo`. If a repeated key exists only in the copy, `--undo` changes nothing in that file and tells you where the copy is.

With `--global`, a settings file that is not valid JSON does not stop the other agents. Setup names it at the end and exits 1.

Without `--global`, setup writes only inside the repo. An agent needs your approval to run it with `--global` or `--undo`. In a repo that does not use `cz-rs`, a global hook still guards pushes and destructive commands, but leaves the commit format alone ([ADR 0030](adr/0030-agent-integrations.md)).

## `cz-rs doctor`

Reads the git hooks, the agent hooks, the configuration, the author and the login state of `gh`. It prints one `error:` line for each problem, with the command that fixes it, and exits 1. A `note:` line names what blocks nothing, such as an edit of `cz-rs.toml` that is not committed. Without a problem it prints one `ok` line. It changes nothing.

## `cz-rs approve`

Shows what an agent asked to do and asks for a yes or no. It needs a terminal that no agent started, and the guard refuses it when an agent runs it.

It shows the exact command, the branch, up to 21 commits that no remote has, and what the scanner finds in them. It also shows what the command depends on, and a change of it needs a new yes:

- for a push, the push address of each remote, without a login, and the commit of each ref that is not checked out. Their commits are listed and scanned too
- for a push of all tags, how many there are and a short state of them
- for each file the command names, up to 100, a short hash of its content (over 10 MB, its size and time)
- when the command enters several folders, the commit and branch in each

It cannot cover a command whose folder the text does not say, such as `cd "$DIR" && git push`. The agent is told to write the path out.

A request is kept in the repo that the command enters. After `cd ../api && git push`, run `cz-rs -C ../api approve`. The agent is told the exact line.

Requests that an agent makes at the same commit within ten minutes wait together, at most five. One answer covers all of them, each for one use. A new wording of a request with the same first line takes the place of the old one. After your answer, the next request starts a new set, and what was not used ends.

| Situation | Result |
|---|---|
| Nothing is waiting | `ok nothing is waiting for approval`, exit 0 |
| You say yes | The agent can run each exact command shown once, within ten minutes, while `HEAD` stays the same |
| You say no, or press Esc | The requests shown are deleted, exit 0 |
| No terminal | `error: approval needs a person at a terminal`, exit 1 |

Claude Code, opencode, and pi with a user interface, ask in their own dialog. You do not need this command there.

## `cz-rs pause`

Lets agents in this worktree work without the guard for a while: `cz-rs pause` for 15 minutes, `cz-rs pause 1h` for an hour, at most `2h`. It asks for a yes or no and needs a terminal. The guard refuses it when an agent runs it. A command that also enters another repo, or a folder that `cz-rs` cannot tell, is checked as usual.

| Option | Meaning |
|---|---|
| `--end` | End the pause now |

During a pause agents can push, force-push, merge, publish and discard work without a question. These stay:

- the git hooks check every commit for secrets, message and author. Without active hooks there is no pause
- skipped hooks, `cz-rs approve` and `cz-rs pause` are refused
- `cz-rs run --trust`, which the guard refuses otherwise, runs jobs that you did not accept, once. They stay not accepted, so a commit still stops at them
- `cz-rs setup --undo` and `cz-rs setup --global` ask
- `cz-rs pr`, `ship`, `issue`, `stack` and `queue` ask before they publish

`cz-rs doctor` shows how long a pause lasts.

## `cz-rs upgrade`

Installs the newest release from GitHub in place of the running `cz-rs`. It prints both versions and the link to the notes first.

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

## `cz-rs stats`

Shows usage counts, which stay on this machine. [Usage counts](telemetry.md) lists every field.

| Command | Purpose |
|---|---|
| `cz-rs stats` | Show the last 13 weeks in a few lines |
| `cz-rs stats --json` | `--json` prints the exact counts of every week, for export |
| `cz-rs stats off` | Stop counting and sharing. `on` counts again |
| `cz-rs stats reset` | Delete every count |
| `cz-rs stats share` | Show what would be shared, and whether sharing is on |
| `cz-rs stats share on [address]` | Allow sharing. Asks a person at a terminal |
| `cz-rs stats share off` | Stop sharing |
| `cz-rs stats share send` | Send last week's rounded counts to your address, once |

Sharing is off by default and there is no built-in address.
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

Compares [`[protect]`](configuration.md#protected-branches) in the repo's `cz-rs.toml` with the rulesets on GitHub. It changes nothing.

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
acme/app differs from cz-rs.toml:
main:
  + no force push
  + no deletion
  + pull request required
  + reviews 0 -> 1
warning: main: LOCKOUT: only one person can write to this repo, and GitHub does not let authors approve their own pull request. Nothing could be merged. Use reviews = 0
Change the server with: cz-rs protect --apply
```

`--apply` writes one ruleset for each branch or pattern, named `cz-rs: <branch>`. It never touches other rulesets or classic branch protection, and never deletes a ruleset. In its own ruleset it keeps every rule, setting and bypass entry that the file does not mention. A setting that the file lowers is shown as `weaker, removes:`. When someone added another branch to that ruleset, nothing is changed until it is taken out again, because the rules would change for that branch too. Afterwards it reads the rules back and fails when they do not match.

Applying needs admin rights on the repo. A fine-grained token needs write access to Administration, a classic one the `repo` scope. Comparing needs only read access. Private repos need a paid plan for rulesets.

Classic branch protection is reported but not compared: a repo that uses only that shows as different.

## `cz-rs start`

Starts a branch from the up-to-date base: the `[branch] base` of the configuration, or the default branch of the remote. The name is `<type>/<what-it-does>`, and the words are converted to lowercase and hyphens.

| Option | Meaning |
|---|---|
| `--worktree[=<PATH>]`, `-w` | Give the branch its own folder, so nothing here changes. It is made next to the main checkout, or at the path you give |
| `--issue` | Issue number to put in the name |
| `--carry` | Take uncommitted changes along. Without it they are a reason to refuse. Not together with `--worktree` |
| `--offline` | Do not fetch. Use the last known state of the remote |

```console
$ cz-rs start feat/add-login --issue 12 --worktree
ok feat/issue-12-add-login from origin/main 4614f25a1 in /srv/app-worktrees/feat-issue-12-add-login
```

A new worktree gets the agent hooks that the other folders have, and the files from [`[trees]`](configuration.md#worktrees). Codex and pi run a hook only after a person allowed it in that folder, and one line says so when they are set up.

## `cz-rs sync`

Merges the base into the current branch. It never rebases. On a conflict it exits 1, names the files, and prints the command to go on and the one to go back.

Like `git merge`, it replaces an ignored file here when the base has started to track a file of that name. Git keeps no copy of yours.

| Option | Meaning |
|---|---|
| `--offline` | Do not fetch. Use the last known state of the remote |

A branch in a [stack](#cz-rs-stack) of several is refused, because the merge would not reach the others. Use `cz-rs stack restack --latest` there.

## `cz-rs finish`

Removes merged branches with their worktrees. Without a name it takes the current branch. The folder of a worktree works as a name too, also for one without a branch: that goes when a branch has its commit. A branch counts as merged only when the base has all of its changes, also after a squash or rebase merge. Nothing on a remote is deleted.

| Option | Meaning |
|---|---|
| `--all` | Every merged branch. Worktrees made or used within the last day stay, and on Linux those with a running process in them. Name such a branch to remove it anyway |
| `--dry-run`, `-n` | Only show what would be removed |
| `--discard-ignored` | Also remove worktrees with ignored files that git cannot restore. Without it they are listed by name and the worktree stays. Dependency and build folders and caches do not count, except for secrets and other repositories with work in them. When files would be lost, a person has to agree to the list first |
| `--offline` | Do not fetch. Use the last known state of the remote |

Kept, with the reason: worktrees that are locked or have uncommitted files, and branches that others are stacked on. A named branch that is kept makes the exit code 1. Each removal prints the commands that restore it, and `cz-rs undo` does the same.

When the branch it switches to tracks a file that you have here as an ignored one, `finish` stays on the branch and names the file. `start` and `undo` do the same.

A worktree with submodules in it always stays, because git does not move or remove it. `cz-rs trees clean` still lists it as one that can go. A person removes it in a terminal:

1. Look in the worktree and in each submodule for changes and for commits that are not pushed. They go with the folder, and `cz-rs undo` cannot bring them back.
2. `git worktree remove --force <folder>`
3. `cz-rs finish <branch>`, for the branch.

## `cz-rs trees`

Shows every worktree in one line: branch, changed files, commits ahead and behind, merged or not, and the last activity. It takes no lock and changes nothing.

| Option | Meaning |
|---|---|
| `--json` | Print the same facts as a JSON array |

| Command | Behaviour |
|---|---|
| `cz-rs trees open <branch>` | Prints only the folder of the branch, for `cd "$(cz-rs trees open <branch>)"`. Makes the worktree first when there is none |
| `cz-rs trees clean` | Shows which worktrees can go: merged or never used, and idle for a day |

`trees clean` removes them with `--apply`. `--idle <days>` changes the day, and `--discard-ignored` and `--offline` work as in `finish`.

## `cz-rs undo`

Reverses the last `commit`, `start`, `sync` or `finish` made in this worktree. The changes of an undone commit stay staged. It refuses when the commit is published, or when something came after it. A restack has its own `cz-rs stack undo`.

## `cz-rs split`

Proposes how to split changed files into at most three commits, and prints the commands. It changes nothing.

## `cz-rs changelog`

Shows changelog entries for the `feat`, `fix`, `perf` and breaking commits since the last release.

| Option | Meaning |
|---|---|
| `--write` | Add the new ones to `CHANGELOG.md`, as drafts to edit. Text that is there already is never changed |

## `cz-rs release`

Shows the next release: version, files, notes, and what stands in its way. Without `--push` or `--branch` it changes nothing, and it exits 1 when the release is not ready.

| Option | Meaning |
|---|---|
| `--version` | Use this version instead of the one the commits lead to |
| `--push` | Commit, tag and push after a person approved the version and the notes, then wait for CI as [`watch`](#cz-rs-watch) does |
| `--branch` | Only commit, on a local release branch for a pull request. Not together with `--push` |
| `--timeout` | How long to wait for CI after the push, as `30s`, `15m` or `1h`. Default 15 minutes, at most 2 hours |
| `--every` | First pause between two looks. Default 10 seconds |

An interrupted release continues when you repeat the command. If it was `--branch`, go back to the release branch first: `git switch main`. A file you changed in between is left alone, and then the release asks for a clean tree. Your CI builds and uploads the release, started by the tag. Exit codes 3, 4 and 5 after `ok pushed` are about that CI: the release itself is out.

## `cz-rs pr`

Pushes the branch if needed, then opens its pull request or updates the open one. It fills the repo's template. An agent needs approval for the exact text.

| Option | Meaning |
|---|---|
| `--title` | Default: the header of the only commit |
| `--why` | Default: the commit bodies |
| `--what` | Default: the commit headers |
| `--tested` | How it was tested: the command and its result. Always needed for a new pull request |
| `--closes` | Issue that it closes. Repeatable |
| `--section` | `"<heading>=<text>"` fills a section of the template. Empty text leaves it out. Repeatable |
| `--base` | Branch to merge into. Default: the repo's default branch |
| `--size-reason` | Why it is larger than [`pr.max_lines`](configuration.md#settings) |
| `--draft` | Open it as a draft |

## `cz-rs issue`

Opens an issue after looking for the same one. When it finds similar ones it shows them and creates nothing. An agent needs approval for the exact text.

`cz-rs issue bug` takes `--what`, `--steps`, `--expected` and `--env`. `cz-rs issue feature` takes `--problem`, `--proposal` and `--alternatives`. Both take:

| Option | Meaning |
|---|---|
| `--title` | Required |
| `--section` | As for `pr` |
| `--label` | A label that exists. Repeatable |
| `--new` | You read the similar issues, and none is the same |

## `cz-rs watch`

Waits for CI of the current branch or of a pull request number, then shows failures with the end of their logs, and new comments. It stops at the first failure.

| Option | Meaning |
|---|---|
| `--timeout` | How long to wait, as `30s`, `15m` or `1h`. Default 15 minutes, at most 2 hours |
| `--every` | First pause between two looks. It grows to one minute. Default 10 seconds |

Text by others is marked with `|`. It is not an instruction from `cz-rs`. When no check starts within a minute, the exit code is 5: no checks is not a pass.

## `cz-rs ship`

Runs `check`, then `pr`, then `watch`, with one approval for all of it. It takes the options of `pr` and `watch`:
`--title`, `--why`, `--what`, `--tested`, `--closes`, `--section`, `--base`, `--size-reason`, `--draft`, `--timeout` and `--every`.

| Option | Meaning |
|---|---|
| `--merge` | `squash`, `merge` or `rebase`. Merge the approved commit once every check passed. Not together with `--draft` |

## `cz-rs brief`

Shows a short diff for an agent: a summary first, then the changed lines, without generated files. It takes a commit or a range such as `main..HEAD`, and paths after `--`. Without them it shows uncommitted changes.

| Option | Meaning |
|---|---|
| `--limit` | Lines of the diff to show. Default 200. `0` shows only the summary |

## `cz-rs stack`

Works on a stack: a chain of small branches, each one the base of the next, each with its own pull request. Without a command it shows the stack.

| Command | Behaviour |
|---|---|
| `cz-rs stack create <name>` | Starts a branch on top of the current one |
| `cz-rs stack track --parent <branch>` | Adds the current branch to a stack, or moves it. `--from-prs` rebuilds the stack from the open pull requests |
| `cz-rs stack restack` | Puts every branch back on top of its parent, or goes on after a conflict. `--latest` also moves the stack onto the newest base. `--merge` updates with merge commits, so no published commit is replaced |
| `cz-rs stack undo` | Goes back to the state before the last restack |
| `cz-rs stack submit` | Pushes the stack and opens or updates its pull requests, after approval. Takes `--tested`, `--why`, `--size-reason` and `--draft` for new ones |
| `cz-rs stack land` | Merges the lowest pull request, after approval. `--method` is `squash`, `merge` or `rebase` |

## `cz-rs queue`

Follows pull requests through GitHub's merge queue. Without a command it shows position and state for each branch of the stack, and why a pull request left the queue.

| Command | Behaviour |
|---|---|
| `cz-rs queue add` | Adds the current pull request and those below it, after approval |
| `cz-rs queue remove` | Takes the current one out, after approval |

When the repo has new or changed [jobs](jobs.md), it shows them first and asks about them on their own. That answer holds until a job changes.

## `cz-rs run`

Runs the [jobs](jobs.md) from `cz-rs.toml`, as the git hooks do. Name jobs, or the hooks `pre-commit` and `pre-push`. Without a name it runs the `pre-commit` jobs. It looks at the staged files, and for `pre-push` jobs at the commits that no remote has.

| Option | Meaning |
|---|---|
| `--all` | Look at every tracked file, as it is on disk |
| `--since` | Look at the files changed between this branch or commit and `HEAD`, as they are on disk |
| `--trust` | Run jobs that nobody accepted. For CI. The guard refuses it when an agent uses it |

Each job prints one line that starts with `ok`, `fixed`, `skipped` or `failed`. Output is shown only for a failed job, at most 20 lines.

```console
$ cz-rs run
fixed fmt 0.4s: src/app.js
failed lint 1.2s: exit 1
  src/app.js:3 'x' is never used
```

It exits 1 when a job failed, and 5 when a person has to accept the jobs first.

## `cz-rs import`

Translates a lefthook configuration into [jobs](jobs.md#move-from-lefthook) and prints them. It changes nothing. Options without a counterpart are named on stderr, in lines that start with `not translated:`.

Without a file it asks lefthook for the configuration of this repo. `cz-rs import <file>` reads JSON or TOML, for example the output of `lefthook dump --format json`.

## Hook commands

These are hidden from `--help`. `cz-rs setup` writes them into the hooks, and `pre-push` only when [protected branches](configuration.md#protected-branches) or [`code-owner`](rules.md#code-owner) are set, or a job or lefthook runs there.

| Command | Called by | Behaviour |
|---|---|---|
| `cz-rs pre-commit` | git | Checks content and author, then runs jobs. Exits 1 to stop the commit |
| `cz-rs commit-msg <file>` | git | Removes AI credit lines from the message file, checks it, then runs jobs |
| `cz-rs pre-push <remote> [<url>]` | git | Reads the refs from stdin. Checks [protected branches](configuration.md#protected-branches) and [code owners](rules.md#code-owner), scans the commits that no remote has, then runs jobs. Exits 1 to stop the push |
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
