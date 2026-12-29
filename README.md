<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" alt="cz-rs" width="206">
  </picture>
</h1>

`cz-rs` catches messy commits, leaked secrets and unapproved pushes from coding agents and people. It works through git hooks, and through a hook in Claude Code, Codex, opencode and pi.

An agent tries to commit a key, then a vague message:

```text
agent> git commit -m "feat: read orders from github"
error: src/pay.py:1: GitHub token
error: take the secret out of the file. If it is not one,
end its line with `cz:allow`, which a person has to approve

agent> git commit -m "fixed stuff"
Commit through cz-rs. Run: cz-rs commit --type <type>
--subject "<what changed>"
```

A good commit gets one line:

```text
agent> cz-rs commit --type fix --scope cart \
         --subject "add prices instead of subtracting them"
ok da565f4 fix(cart): add prices instead of subtracting them
```

Copied from a scripted run in our sandbox, with line breaks added.

## Install

**Linux and macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install/install.sh | sh
```

**Windows**, in PowerShell

```powershell
irm https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install/install.ps1 | iex
```

The script verifies the download with its SHA-256 checksum and installs to your user folder, without `sudo`. If that folder is not on your `PATH`, it prints the line to add. The files are also under [Releases](https://github.com/H3xKatana/cz-rs/releases).

To build it with Rust 1.89 or later:

```sh
cargo install --locked --git https://github.com/H3xKatana/cz-rs cz-rs
```

## Set up a repo

```sh
cz-rs setup    # adds git hooks, and a hook for each agent it finds
cz-rs doctor   # says what is wrong and how to fix it
```

Then restart your agent. Git hooks do not come with a clone, so each person runs `cz-rs setup` once. `cz-rs setup --undo` removes everything it added.

Your agent can do all of this with [these instructions](docs/integrations/agent-setup.md).

## What it does by default

You need no config file. `cz-rs`:

- **Checks every commit**, also yours. It stops vague messages and ones that are not [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), secrets, files such as `.env` or `node_modules`, files over 5 MB, and an agent as the author.
- **Removes AI credit lines** from commit messages. To keep them, set `strip_ai_trailers = false`.
- **Refuses agent commands** that lose work or skip checks: force-push, `git reset --hard`, `git clean -f`, `git branch -D`, `git stash drop` and `--no-verify`. The refusal says what to do instead.
- **Asks you before an agent publishes**: a push, a merge, a release, a package or a comment on GitHub.
- **Counts how often its rules act**, on your machine only. `cz-rs stats` shows the counts, and `cz-rs stats off` stops them.
- **Looks for a new release** once a day when you use it in a terminal. It tells you and installs nothing.

A remote named `upstream` turns on [strict mode](docs/configuration.md#strict-mode): warnings block, and an agent asks before each commit.

Other commands [open pull requests](docs/commands.md#cz-rs-pr), [give each agent a worktree](docs/commands.md#cz-rs-start) and [prepare releases](docs/commands.md#cz-rs-release).

## What you can turn on

- [Branch protection](docs/configuration.md#protected-branches), checked before a push and applied to GitHub
- [Code owners](docs/rules.md#code-owner), checked before a push
- [Jobs](docs/jobs.md): your linters, formatters and tests, at git hooks and in CI
- [Hooks for all your repos](docs/commands.md#cz-rs-setup), in your own agent settings
- [Automatic upgrades](docs/configuration.md#upgrades)
- [Sharing usage counts](docs/telemetry.md#sharing), with an address that you choose

Repo settings live in `cz-rs.toml` and apply once the file is committed:

```toml
scopes = ["api", "web"]

[jobs.lint]
run = "npx eslint {files}"
files = ["*.js", "*.ts"]

[protect.main]
pull_request = true
```

Then run `cz-rs setup` again. Accept the jobs with `cz-rs approve`, because commits stop until you do. Your own settings go in `~/.config/cz-rs/config.toml`.

## Agents

| Agent | Connected by | You do once |
|---|---|---|
| [Claude Code](docs/integrations/claude-code.md) | hook | nothing |
| [Codex](docs/integrations/codex.md) | hook | trust the folder, approve with `/hooks` |
| [opencode 2](docs/integrations/opencode.md) | plugin | nothing |
| [pi](docs/integrations/pi.md) | extension | trust the project |
| [Others](docs/integrations/other-agents.md) | git hooks | nothing |

Claude Code, opencode and pi ask you in their own dialog. Codex cannot, so you run `cz-rs approve` in a terminal. With git hooks alone, commits are checked, but nobody is asked before a push.

## With lefthook and gitleaks

**lefthook** keeps working. Leave `lefthook.yml` as it is and run `cz-rs setup`: our checks run first, then lefthook. To move, print your jobs in our format with [`cz-rs import`](docs/jobs.md#move-from-lefthook).

**gitleaks** decisions still count. `cz-rs` reads `.gitleaksignore` and the allowlists in `.gitleaks.toml`, and warns about [what it cannot apply](docs/configuration.md#coming-from-gitleaks), such as custom rules.

## Speed

| Step | Without | With cz-rs |
|---|---:|---:|
| Hook before `ls` | none | 0.8 ms |
| `git commit`, 20 files | 1.1 ms | 23 ms |
| `git commit`, 10,000 files | 5 ms | 31 ms |

Medians of 20 runs at commit `78c2ec7`, on one Linux laptop in Docker. Repeat them with `just bench`. The [benchmark page](docs/benchmarks.md) has the method and more results.

## Limits

- **It is a guardrail, not a security boundary.** An agent that sets out to avoid it can, for example with a script. What must never happen belongs [on the server](docs/adr/0011-guardrail-not-security-boundary.md).
- Some commands that lose work still pass, such as `git checkout -- .`.
- The tests run on Linux. They have not run on macOS. On Windows, only the library tests ran.
- Pull requests, issues, CI and branch protection need GitHub. The commit checks work with any git server.
- We have not measured whether agents work better or cheaper with it.

## Documentation

[Commands](docs/commands.md), [configuration](docs/configuration.md), [rules](docs/rules.md), [troubleshooting](docs/troubleshooting.md), [architecture](docs/architecture.md) and [all other pages](docs/README.md).

## Contributing

Docker is enough to build and test. Start with [CONTRIBUTING.md](.github/CONTRIBUTING.md). Report security problems as [SECURITY.md](.github/SECURITY.md) says.

## License

[MIT](LICENSE). Inspired by [Commitizen](https://github.com/commitizen/cz-cli), [cz-git](https://github.com/Zhengqbbb/cz-git) and [git-cz](https://github.com/streamich/git-cz).
