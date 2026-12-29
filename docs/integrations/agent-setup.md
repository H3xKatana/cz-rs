# Set up cz-rs: instructions for an agent

Your user wants `cz-rs` in the current project. It checks git commits for people and agents, and asks a person before an agent publishes something. You look at the project, write settings that fit it, try them in a copy, explain them, and set them up after a yes.

Limits:

- Change only this project and the install folder. Do not use `sudo`.
- Until step 6 the project gets one new file, `cz-rs.toml`, and no commit.
- Run `cz-rs setup --global` only when your user asks for hooks in all repositories.
- Do not edit shell profiles, `AGENTS.md`, existing git hooks or your user's own `~/.config/cz-rs` unless they agree.
- Never push, and never run `cz-rs approve` or `cz-rs protect --apply`. Those belong to your user, also when a linked page lists them as a step.

## 1. Look at the project

Only read. Run everything from the top folder, which `git rev-parse --show-toplevel` prints. If that fails, **stop** and ask which repository to use.

| Look at | It decides |
|---|---|
| `cz-rs.toml` | If it is there, the project has settings. Keep them, install the program and the hooks, and skip steps 3 to 5 |
| `git log --format=%s -50` | Commit types and scopes in use, and whether messages already look like `type: subject` |
| `git branch -a`, `git remote -v` | The main branch, how branches are named, and whether this is a fork |
| `package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`, `justfile`, `Makefile` | The real commands for format, lint and test |
| `lefthook.yml`, `.husky/`, `.pre-commit-config.yaml`, `commitlint.config.*`, `.gitleaks.toml` | Checks that exist already, so that none runs twice |
| `.github/workflows/`, `CODEOWNERS`, `CONTRIBUTING.md`, `AGENTS.md` | What the team already requires |
| Folders such as `apps/` or `packages/` | Scopes for a project with several parts |
| `git status --short` | Open work that must stay out of your commit |

In env files, read the names and never the values.

## 2. Install the program

If `cz-rs --version` prints a version, go to step 3.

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

## 3. Write the settings

Most projects need few settings or none. **Add one only when something you saw in step 1 calls for it.** When nothing does, write no file, say so in step 5 and go on.

| You saw | Write |
|---|---|
| The same few scopes in most commits, or one folder for each app | `scopes = [...]`. Any other scope is then refused, and a commit without a scope still passes |
| A type in use that is not a default, such as `ops` | `[types]` with the defaults and that type, because the table replaces the defaults |
| A format or lint command | A job on `pre-commit` with `{files}`, which becomes the changed files. `fix = true` for a formatter |
| A test command that takes less than about a minute | A job with `on = "pre-push"`. Leave slower tests to CI |
| lefthook, husky or pre-commit | No jobs. The old tool can stay. Offer to move the jobs later |
| `.env` or `node_modules`, and work in several worktrees | `[trees]` |
| `CONTRIBUTING.md` or the user says that `main` changes only through pull requests, or nearly all commits on `main` are merged ones | `[protect.main]` with `pull_request = true`. With weaker signs, such as CI on pull requests, ask in step 5 |
| `CONTRIBUTING.md` asks people to disclose AI help | `strip_ai_trailers = false` |

- Use only commands that exist in the project. Do not add a tool. When a package script takes no files, call what it calls: `prettier --write .` becomes `npx prettier --write {files}`.
- Leave the rules as they are. Never loosen one, and never add to `scan.allow_*` or `scan.accept`: if the scan finds something, show the file and line to your user, not the value.
- Branch protection, code owners and strict mode are off by default. Suggest them, and write them only when the project already works that way or your user asks.
- Put a short comment above each setting that says why it is there.

The [examples](https://raw.githubusercontent.com/H3xKatana/cz-rs/main/docs/examples/README.md) show the form for each kind of project. Copy the form, not the commands. Every setting, with its default and other values, is in the [full example](https://raw.githubusercontent.com/H3xKatana/cz-rs/main/docs/examples/full/cz-rs.toml).

## 4. Try it in a copy

`cz-rs` ignores a `cz-rs.toml` that is not committed, so a test in the project itself proves nothing. In a new repository without commits the file counts at once. This makes such a copy of the project:

```sh
try=$(mktemp -d)
git checkout-index --all --prefix="$try/"
[ ! -f cz-rs.toml ] || cp cz-rs.toml "$try/"
git -C "$try" init -q
git -C "$try" config user.name "$(git config user.name)"
git -C "$try" config user.email "$(git config user.email)"
git -C "$try" add --all --force
cz-rs -C "$try" check
cz-rs -C "$try" commit --dry-run --type feat --subject "add login page"
cz-rs -C "$try" commit --dry-run -m "fixed stuff"
echo "$try"
```

- `check` names a mistake in the settings, and the files that the rules would stop today.
- The second to last line has to be refused. The one before it has to print the message.
- With scopes, repeat the `feat` line with `--scope` and one of yours, then with one that is not in the list. The refusal proves that your settings were read.
- `cz-rs run` in the copy stops, because a person has to accept jobs first. Do not use `--trust`. Run the command of each job yourself. One that changes files runs in the copy, or in the project in its checking mode, such as `prettier --check`, when it needs installed packages. Give it all matching files, and note the result and the time.
- A job that fails on some files today stops only the commits that touch them. Without `{files}` it stops every commit. In both cases leave the job out until the project is clean, and name the files in step 5. Do not change the code yourself.

Then look for secrets that are already in the project, with `cz-rs scan`.

Fix `cz-rs.toml` and repeat until the result is what you want. Delete the copy, which is the folder that the last line printed.

## 5. Explain it and ask

Show the whole `cz-rs.toml`. Then walk your user through it in plain English, in the language they write in. Assume that they have never seen the file. For each setting, one or two sentences:

1. what they will notice in daily work
2. what you saw in the project that made you choose it
3. the other choice, and when it is better

For example:

> **Formatting runs at each commit.** Your `package.json` has a `format` script, so files are formatted as you commit them, in about 1 second. If you prefer to format by hand, we can leave this out.

After the settings, say:

- what is on without any setting: commit messages, secrets, risky files, and a question before an agent pushes
- what the dry run showed: one message that passed, one that was refused, each job with its time, and what the scan found
- what you left out on purpose, such as branch protection, in one line each
- what a yes adds: the git hooks in this clone, and the file that connects you, such as `.claude/settings.json`
- with jobs: **all commits here stop until they run `cz-rs approve` once in a terminal**, because jobs are code that runs on their machine

End with your questions, at most three, each with the answer you recommend. The last one is whether to install the hooks and commit the settings, and on which branch: the current one, or a new one called `chore/cz-rs` when `main` changes through pull requests. **Wait for the answer.** When they change something, repeat step 4.

## 6. Set it up

Use your own name: `claude`, `codex`, `opencode` or `pi`.

```sh
cz-rs setup --agent <name>
```

Success exits with 0 and prints each file it wrote, then a line that starts with `ok hooks active in this repo`. Running it again is safe. Ignore its hint about `--global`.

- You are another agent: run `cz-rs setup` for the git hooks, then read the [page for other agents](https://raw.githubusercontent.com/H3xKatana/cz-rs/main/docs/integrations/other-agents.md).
- It says `is not ours to edit`: the repo already has that git hook. Show your user the file, the line and the place that the message names. Add it there when they agree, then run setup again.
- It says `left unchanged` or `differs from the cz-rs version`: **stop** and show the message. The file has content that setup will not overwrite.

The settings count from the commit that contains them. If your user agreed to a commit, make it on the branch they chose. Add only `cz-rs.toml` and the files that setup named, except those under `.git/`:

```sh
git add cz-rs.toml <files>
cz-rs commit --type chore --subject "check commits with cz-rs"
cz-rs setup --agent <name>
```

The second setup adds the hook for pushes when the settings need it. If they did not agree, leave the files and tell them that the settings do nothing yet.

## 7. Check and report

```sh
cz-rs doctor
```

It prints an `ok` line and exits with 0, or one `error:` line per problem with the fix.

- Run the fix yourself when it is a `cz-rs setup` command.
- **Stop** and show the line when it needs your user: an author name, a login, `PATH`, or a file that somebody wrote.
- A `note:` line blocks nothing. Pass it on. One about jobs that wait is normal here.

Then check that the guard answers:

```sh
echo '{"tool_input":{"command":"git commit -m wip"}}' | cz-rs agent-hook
```

The output contains `"permissionDecision":"deny"`.

Tell your user:

1. The files that changed, and whether they are committed. Everyone who uses this agent here then needs `cz-rs` and runs `cz-rs setup` once.
2. With jobs: to run `cz-rs approve` in a terminal here. Commits stop until they do, because jobs are code that runs on their machine.
3. In Codex, to trust the folder and approve the hook with `/hooks`. In pi, to trust the project. Only a person can do it. The other agents have no such step.
4. After that, to restart you and to ask you to run `git commit -m wip`. It creates no commit, because the git hook refuses that message too. When your hook is active, the answer starts with `Commit through cz-rs`. When git says there is nothing to commit, or the answer starts with `error: header`, only the git hook works: run `cz-rs doctor` and check point 3. When it names new or changed jobs, point 2 is still open.
5. How to remove everything: `cz-rs setup --undo`, delete `cz-rs.toml`, and commit both changes.
