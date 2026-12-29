<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" alt="cz-rs" width="240">
  </picture>
</h1>

<h3 align="center">Let coding agents use git without cleaning up after them.</h3>

<p align="center">
  <a href="https://github.com/H3xKatana/cz-rs/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/H3xKatana/cz-rs?color=0a8f5b&label=release"></a>
  <a href="https://github.com/H3xKatana/cz-rs/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/H3xKatana/cz-rs/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-0a8f5b"></a>
</p>

<p align="center">
  <a href="#try-it-in-one-minute">Install</a> &nbsp;|&nbsp;
  <a href="#one-4-mb-program-instead-of-three-tools">Speed</a> &nbsp;|&nbsp;
  <a href="#branch-rules-and-code-owners-in-one-file">Branch rules</a> &nbsp;|&nbsp;
  <a href="#run-several-agents-without-collisions">Many agents</a> &nbsp;|&nbsp;
  <a href="#add-your-own">Add your own</a>
</p>

`cz-rs` catches messy commits, leaked secrets and unapproved pushes from coding agents and people. It works in Claude Code, Codex, opencode, pi and plain git, and it needs no config file.

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="docs/assets/demo-small.svg">
    <img src="docs/assets/demo.svg" width="800" alt="An agent runs five commands. cz-rs stops a commit with a GitHub token, refuses the message 'fixed stuff', refuses git reset --hard and names git stash instead, accepts a clean commit with one line, and asks a person before git push.">
  </picture>
</p>

<p align="center"><sub>Real output, drawn by <a href="docs/assets/demo.py">a script</a> that runs these commands.</sub></p>

- **It says what to do instead.** An agent reads the reason and the command to run, and goes on without you.
- **You approve what goes out.** When an agent wants to push, merge, release or comment, it waits for your yes. The yes covers that exact command, once.
- **It stays out of the way.** The check before most shell commands of an agent takes 0.8 ms.

## One 4 MB program instead of three tools

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="docs/assets/speed-small.svg">
    <img src="docs/assets/speed.svg" width="800" alt="Bars that compare cz-rs with lefthook, gitleaks and commitlint together. One commit with 20 files: 36 ms and 270 ms. Memory: 5.7 MiB and 91 MiB. Program size: 4.5 MB and 50.1 MB. Searching 10,000 files for secrets: 157 ms, and 1,706 ms for gitleaks.">
  </picture>
</p>

Message, author, file and secret checks, and your own linters, run in one program that starts in milliseconds. In a repo with 10,000 files a commit takes 54 ms, and 297 ms with the three tools.

**Where the others win.** As a plain hook runner without checks, lefthook alone is faster: 14 ms for a commit. gitleaks takes your own regular expressions, and commitlint has more message rules. You can [keep them next to `cz-rs`](#replace-a-tool-or-keep-it).

<details>
<summary>All numbers, and how we measured</summary>

| Job | `cz-rs` | Other tools |
|---|---:|---:|
| `git commit`, 20 files | 36 ms, 5.7 MiB | 270 ms, 91 MiB (lefthook, gitleaks and commitlint) |
| `git commit`, 10,000 files | 54 ms, 6.9 MiB | 297 ms, 90 MiB (the same three) |
| The same, with lefthook alone and no checks | | 14 ms, and 25 ms for 10,000 files |
| Search 10,000 files for secrets | 157 ms, 6.1 MiB | 1,706 ms, 102 MiB (gitleaks) |
| Search a staged change of 100,000 lines | 95 ms, 5.6 MiB | 597 ms, 62 MiB (gitleaks) |
| Search 40 staged lines in 10,000 files | 16 ms, 6.5 MiB | 26 ms, 36 MiB (gitleaks) |
| Program size | 4.5 MB | lefthook 15.1 MB, gitleaks 23.3 MB, commitlint 11.7 MB without Node.js |

Medians of 20 runs on one Linux laptop, in Docker with 4 CPUs and 1 GB. Each commit runs one job, and `cz-rs` also checks files and the author. The work is close, not equal. [The benchmark page](docs/benchmarks.md#the-same-jobs-with-other-tools) has the method, and `dev/bench/peers.sh` repeats it.

Without any hooks, a `git commit` takes 1.3 ms here. With `cz-rs` and no job it takes 18 ms.

The commit times are from the code after 0.2.0, which is not released yet. It asks git fewer questions:

| Command, repo of 20 files | 0.2.0 | Now | git processes |
|---|---:|---:|---:|
| `cz-rs commit` with git hooks | 42.1 ms | 36.3 ms | 52 to 44 |
| `git commit` with git hooks | 21.7 ms | 18.0 ms | 26 to 20 |
| Check before an agent's `cz-rs commit` | 9.2 ms | 4.6 ms | 12 to 5 |
| Check before an agent's `git commit` with a good message | 21.9 ms | 10.7 ms | 32 to 14 |
| Check one message | 6.0 ms | 4.3 ms | 8 to 5 |

A clean commit answers with one `ok` line. With its command, that is about a third less text for an agent than `git commit` with commitlint, estimated from character counts.

</details>

## Try it in one minute

### Let your agent do it

Open your project in Claude Code, Codex, opencode or pi and paste this:

```text
Set up cz-rs in this project. Read this page in full and follow it step by step:
https://raw.githubusercontent.com/H3xKatana/cz-rs/main/docs/integrations/agent-setup.md

Look at the project first, then write only the settings it needs. Try them in a copy.
Show me the settings, explain each one in plain English with the other choice I have,
and wait for my yes before you install hooks or commit. Do not push.
```

It covers this project only. You see [each step](docs/integrations/agent-setup.md) before it counts, and `cz-rs setup --undo` removes the hooks again.

### Or do it yourself

**1. Install** on Linux or macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install/install.ps1 | iex
```

**2. Connect a repo.** This adds the git hooks, and a hook for each agent it finds:

```sh
cz-rs setup
```

**3. Restart your agent** and ask it to run `git commit -m "fixed stuff"`. It is told to say what changed. If something is off, `cz-rs doctor` names the problem and the fix.

`cz-rs setup --undo` removes everything it added. Each person runs `cz-rs setup` once, because git hooks do not come with a clone.

<details>
<summary>Other ways to install, and what the script does</summary>

The script checks the download against its SHA-256 checksum and installs to your user folder, without `sudo`. If that folder is not on your `PATH`, it prints the line to add. The files are also under [Releases](https://github.com/H3xKatana/cz-rs/releases).

To build it with Rust 1.89 or later:

```sh
cargo install --locked --git https://github.com/H3xKatana/cz-rs cz-rs
```

</details>

## What an agent gets back

| The agent runs | `cz-rs` answers |
|---|---|
| `git commit --no-verify` | Hooks cannot be skipped. Commit through cz-rs. |
| `git push --force` | Force-push is blocked, with the commands that replace it |
| `git reset --hard` | reset --hard discards work. Run: `git stash push -u` |
| `gh pr merge 12` | Asks you: this merges a pull request |
| A commit with `Co-Authored-By: Claude` | Commits it without that line |
| A commit with `.env` or `node_modules` | Stops it and names the file |

It also refuses `git clean -f`, `git branch -D` and `git stash drop`, and blocks files over 5 MB and commits with an agent as the author. A plain `git commit` with a good message goes through.

Your own commits get the same checks for secrets, files and [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) messages. You can set most [rules](docs/rules.md) to `block`, `warn` or `off`. The refusals of commands that lose work or skip checks stay on.

Some projects want AI help to be named. There, keep the credit lines with `strip_ai_trailers = false`.

## Works with the agent you already use

| Agent | Connected by | You do once |
|---|---|---|
| [Claude Code](docs/integrations/claude-code.md) | hook | nothing |
| [Codex](docs/integrations/codex.md) | hook | trust the folder, approve with `/hooks` |
| [opencode 2](docs/integrations/opencode.md) | plugin | nothing |
| [pi](docs/integrations/pi.md) | extension | trust the project |
| [Others](docs/integrations/other-agents.md) | git hooks | nothing |

Claude Code, opencode and pi ask you in their own dialog. Codex cannot, so you run `cz-rs approve` in a terminal. With git hooks alone, commits are checked, but nobody is asked before a push.

## Branch rules and code owners in one file

Say in `cz-rs.toml` who may change what. Agents and people get the answer before the push leaves the machine:

```toml
[protect.main]
pull_request = true
code_owners = true
checks = ["test"]

[protect."release/*"]

[rules]
code-owner = "block"
```

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="docs/assets/rules-small.svg">
    <img src="docs/assets/rules.svg" width="800" alt="Real output. A person pushes to main and is told that main changes only through a pull request. An agent pushes a change of src/pay.py to a release branch and is told that the file belongs to ann@example.com. cz-rs owners lists the owner of the changed file.">
  </picture>
</p>

Both are off until you turn them on. After you add them, run `cz-rs setup` again.

| Where | What happens |
|---|---|
| On your machine | Refuses direct pushes, force-pushes and deletions, and pushes to these branches that change someone else's files. Owners come from your `CODEOWNERS` file |
| On GitHub | `cz-rs protect` shows where the server differs. `cz-rs protect --apply` writes the rules after your yes. Then GitHub enforces the pull request, the owner's approval and the checks |

The local check catches mistakes early, and only the server can enforce a rule. Applying needs admin rights, and private repos need a paid GitHub plan. See [protected branches](docs/configuration.md#protected-branches) and the [code owner rule](docs/rules.md#code-owner-rule).

## Run several agents without collisions

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="docs/assets/trees-small.svg">
    <img src="docs/assets/trees.svg" width="800" alt="Three agents, each with a branch in its own folder: Claude Code on feat/login, Codex on fix/cart-total, pi on docs/setup. Each branch needs a yes from a person and passing checks, then lands on main, one after the other.">
  </picture>
</p>

```console
$ cz-rs start fix/cart-total --worktree
ok fix/cart-total from origin/main c8d36ee47 in /srv/shop-worktrees/fix-cart-total
$ cz-rs trees
* main: clean, base branch, just now, /srv/shop
feat/login: 1 changed, no commits yet, just now, /srv/shop-worktrees/feat-login
fix/cart-total: clean, 1 ahead, not merged, just now, /srv/shop-worktrees/fix-cart-total
```

`cz-rs ship --merge squash` opens the pull request, waits for CI and merges, with one yes from you. `cz-rs finish` then removes the merged branch and its folder, and keeps anything with uncommitted work. `cz-rs undo` brings the branch back.

## Check pull requests in one step

```yaml
- uses: actions/checkout@v7
- uses: H3xKatana/cz-rs@v0.2.0
```

This looks for secrets in every commit, checks the title, and runs your jobs on the changed files. It needs no token and no other setup, and one run shows every problem. Copy [the whole workflow](docs/examples/github-actions/cz-rs.yml), or read [the options](docs/jobs.md#in-github-actions).

## Land big changes as small pull requests

A stack is a chain of small branches, each with its own pull request. When a lower one changes, `cz-rs` moves the others:

```console
$ cz-rs stack
  main
> feat/api: 2 commits, not pushed
  feat/ui: 1 commit, not pushed, needs restack
  feat/docs: 1 commit, not pushed
$ cz-rs stack restack
feat/ui rebased onto feat/api
feat/docs rebased onto feat/ui
To go back: cz-rs stack undo
```

- **With GitHub's merge queue**, [`cz-rs queue add`](docs/commands.md#cz-rs-queue) adds your pull request and those below it. `cz-rs queue` shows the position, and why a pull request dropped out.
- **Without it**, [`cz-rs stack land`](docs/commands.md#cz-rs-stack) merges one pull request at a time. Each must contain the newest `main` and have passed its checks on that exact commit.

GitHub offers its queue only for public repos of an organisation, and for private ones on Enterprise Cloud. We chose [a strict `land` over a queue server](docs/adr/0021-merge-queue.md).

## Replace a tool, or keep it

| Job | Often done with | With `cz-rs` |
|---|---|---|
| Check commit messages | commitlint | On by default |
| Write commit messages | Commitizen, git-cz | [`cz-rs commit`](docs/commands.md#cz-rs-commit) |
| Find secrets | gitleaks | On by default, and `cz-rs scan --history` for old commits |
| Run linters and tests at git hooks | lefthook, husky | [Jobs](docs/jobs.md) in `cz-rs.toml` |
| Open a pull request and wait for CI | `gh` | [`cz-rs ship`](docs/commands.md#cz-rs-ship) |
| Write the changelog, tag and release | A release tool | [`cz-rs release`](docs/commands.md#cz-rs-release) |

You do not have to switch. **lefthook** and **pre-commit** keep running after our checks. For **husky**, setup prints [the lines to add](docs/jobs.md#keep-husky). `cz-rs` also reads your **gitleaks** [allowlists](docs/configuration.md#coming-from-gitleaks), and `cz-rs import` [translates your lefthook jobs](docs/jobs.md#move-from-lefthook).

## Add your own

A linter or test in any language is three lines in `cz-rs.toml`:

```toml
[jobs.lint]
run = "npx eslint {files}"
files = ["*.js", "*.ts"]
```

Commit the file, run `cz-rs setup` again, and accept the job with `cz-rs approve`. Commits stop until you do, because a job is code that runs on your machine.

**Start from a ready one.** [The examples](docs/examples/README.md) have configurations and agent instructions to copy.

To extend the program itself, each kind of thing has one place:

| Add | How |
|---|---|
| A secret format | One row in `TOKENS` in [`secret.rs`](crates/cz-core/src/scan/secret.rs): prefix, characters, length, name |
| A message rule | One check in `Message::check` in [`message.rs`](crates/cz-core/src/message.rs) |
| An agent | One `Agent` in [`setup.rs`](crates/cz-core/src/setup.rs), and a hook or a file in [`plugins/`](crates/cz-core/plugins) that passes the command in and the answer out ([design](docs/adr/0030-agent-integrations.md)) |
| A server such as GitLab | The `Host` trait in [`host.rs`](crates/cz-core/src/host.rs), in one new file ([the steps](docs/adr/0032-remote-hosts.md#add-a-host)) |

All rules live in the library `cz-core`, which has no terminal code. The `cz-rs` command is a thin layer over it. [AGENTS.md](AGENTS.md#what-to-change) names the file and the test for each change, so your agent can do it too.

<details>
<summary>More settings, and privacy</summary>

Every setting is optional. The repo's settings go in `cz-rs.toml`, for example `scopes = ["api", "web"]`, and your own in `~/.config/cz-rs/config.toml`.

These are off until you turn them on: [branch protection](docs/configuration.md#protected-branches), [code owners](docs/rules.md#code-owner), [hooks for all your repos](docs/commands.md#cz-rs-setup) and [automatic upgrades](docs/configuration.md#upgrades).

In other people's projects, a remote named `upstream` turns on [strict mode](docs/configuration.md#strict-mode): warnings block, and an agent asks before each commit.

**Privacy.** `cz-rs` counts how often its rules act, on your machine only. `cz-rs stats` shows the counts and `cz-rs stats off` stops them. [Sharing](docs/telemetry.md#sharing) is off. Once a day, in a terminal, it looks for a new release and installs nothing.

</details>

## Roadmap

None of this exists yet:

- **GitLab and Gitea.** Pull requests, issues, checks and branch rules through the same `Host` trait. Today only GitHub has one. [Design](docs/adr/0032-remote-hosts.md)
- **All tests on Windows.** Run the command tests there too. [Issue 4](https://github.com/H3xKatana/cz-rs/issues/4)

## Limits

- **It is a guardrail, not a security boundary.** An agent that sets out to avoid it can, for example with a script. What must never happen belongs [on the server](docs/adr/0011-guardrail-not-security-boundary.md).
- Some commands that lose work still pass, such as `git checkout -- .`.
- All tests run on Linux and macOS. Windows runs only the library tests.
- Pull requests, issues, CI and branch protection need GitHub. The commit checks work with any git server.
- We have not measured whether agents work better or cheaper with it.

## Learn more

[Commands](docs/commands.md), [configuration](docs/configuration.md), [rules](docs/rules.md), [troubleshooting](docs/troubleshooting.md), [architecture](docs/architecture.md) and [all other pages](docs/README.md).

To contribute, start with [CONTRIBUTING.md](.github/CONTRIBUTING.md). Docker is enough to build and test. Report security problems as [SECURITY.md](.github/SECURITY.md) says.

[MIT](LICENSE). Inspired by [Commitizen](https://github.com/commitizen/cz-cli), [cz-git](https://github.com/Zhengqbbb/cz-git) and [git-cz](https://github.com/streamich/git-cz).
