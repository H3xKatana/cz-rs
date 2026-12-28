# cz-rs

Clean git commits, enforced for people and coding agents.

An agent runs a sloppy `git commit`. `cz-rs` refuses it and says what to run instead:

```text
agent:   git add calc.py && git commit -m 'fixed stuff'
refused: Nothing ran, redo the other steps. Commit through cz-rs. Run: cz-rs commit
         --type <type> [--scope <scope>] --subject "<what changed>" [--body "<why>"]

agent:   git add calc.py && cz-rs commit --type fix --subject "fixed stuff"
refused: error: subject "fixed stuff" does not say what changed

agent:   cz-rs commit --type fix --scope calc --subject "change subtraction to addition in add"
         ok 4614f25 fix(calc): change subtraction to addition in add
```

That is a real session: opencode with a free DeepSeek model.

## Install

Download the file for your system from [Releases](https://github.com/H3xKatana/cz-rs/releases) and put `cz-rs` and `cz` on your `PATH`. On Linux x86-64:

```sh
curl -sSfL https://github.com/H3xKatana/cz-rs/releases/latest/download/cz-rs-x86_64-unknown-linux-musl.tar.gz | tar -xz -C ~/.local/bin
```

Then, in a repository:

```sh
cz-rs setup          # finds your agents and installs their hooks in this repo
cz-rs setup --undo   # removes them
```

`cz` and `cz-rs` are the same program. Hooks call `cz-rs`, because Commitizen also installs a `cz`.

## Agents

| Agent | Hook file | One-time step | Tested with |
|---|---|---|---|
| Claude Code | `.claude/settings.json` | none | 2.1.358, live model |
| Codex | `.codex/hooks.json` | approve with `/hooks` | 0.145.0, live model |
| opencode 2 | `.opencode/plugins/cz-rs.js` | none | 2.4.2, live model |
| pi | `.pi/extensions/cz-rs.ts` | trust the project | 1.6.0, scripted model |

The scripted model is [`dev/fake-model.py`](dev/fake-model.py): the real agent and hook, with fixed replies.

The guard refuses `git commit`, skipped hooks, force-push, `reset --hard` and `clean -f`. It looks through chains, `bash -c`, `$(...)`, heredocs and wrappers such as `timeout`. A git `commit-msg` hook checks whatever gets past it.

**This is a guardrail, not a security boundary.** An agent that sets out to avoid it can.

## For people

`cz` alone asks for type, scope, subject and reason. Any other command goes to git unchanged, so `cz status` is `git status`.

```sh
cz commit -m "fix(api): close the socket on timeout"
cz commit --type feat --subject "add login" --closes 12
cz commit --retry    # after a hook failed, with the same message and options
```

## Rules

Everything works without a config file. To change something, add `cz.toml` to the repo, or `~/.config/cz/config.toml` for yourself. The repo's file wins.

```toml
scopes = ["api", "web"]      # default: any scope
max_header = 72
strip_ai_trailers = true     # remove AI co-author and "Generated with" lines

[rules]                      # block, warn or off
header-length = "block"
unknown-type = "block"
unknown-scope = "block"
vague-subject = "block"      # "fixed stuff", "wip", "update files"
trailing-period = "warn"
```

A `[types]` table replaces the default types: `ops = "Operations"`.

Some projects require AI disclosure. Set `strip_ai_trailers = false` there.

## As a library

The command is a thin layer over `cz-core`, which has no terminal code:

```toml
cz-core = { git = "https://github.com/H3xKatana/cz-rs", tag = "v0.1.0" }
```

```rust
use cz_core::{commit, config, guard, Message, Repo};

assert!(guard::inspect("git commit -m wip").is_some());

let repo = Repo::at(".");
let rules = config::load(&repo)?;
let message = Message::parse("fix(api): close the socket on timeout")?;
let (message, warnings) = commit::prepare(&rules, &message)?;
```

Plugins in other languages can send `{"tool_input": {"command": "..."}}` to `cz-rs agent-hook`. No output means allowed.

## Status

Early. Tests run on Linux and macOS. The Windows build runs only the library tests.

Not built yet: approval before push, merge and PRs; a commit author check; running linters; PR and issue drafts; watching CI; releases with a generated changelog. Until config changes need approval, an agent can edit `cz.toml` to loosen its own rules. The plan is in [docs/specs](docs/specs/README.md).

## Develop

`dev/cargo.sh test --workspace` runs everything in Docker, without Rust on your machine.

`dev/run.sh <command>` runs the built `cz-rs` in a sandbox with 1 GB of memory, a 2 minute limit and no network. Use it for stress and attack scripts.

MIT licensed. Inspired by [Commitizen](https://github.com/commitizen/cz-cli), [cz-git](https://github.com/Zhengqbbb/cz-git) and [git-cz](https://github.com/streamich/git-cz).
