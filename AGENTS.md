# AGENTS.md

`cz-rs` checks the git and GitHub work of people and coding agents, and asks a person before anything is published. `crates/cz-core` holds the rules and has no terminal code; `crates/cz-rs` is a thin command over it.

## Sandbox (binding)

One long input once used all memory and took the machine down.

- Build and test with `just` or `dev/cargo.sh`. Run the built program only with `just run` or `dev/run.sh`, never on the host. This covers scripts that call `cz-rs`, and copies of this repo.
- Do not raise the limits in `dev/` or copy a binary out of the sandbox. Exit code 137 or a failed allocation is a finding: report the input.
- Stress sizes grow step by step: 1,000, 2,000, 4,000. If memory or time grows faster than the input, stop and report it.
- A new parsing path in the guard adds its repeated input to `r6_agent_hook_stays_small_on_long_commands`.
- Copy this section into the brief of every reviewer or subagent.

## Commands

`just check` is the CI gate: format, lint, test. CI also runs `cz-rs` with our `cz-rs.toml`: secrets, the title, format and lint. `just run <args>` runs the last `just build`. `just --list` shows the rest. One test: `dev/cargo.sh test --workspace --locked <name>`.

## What to change

Files are in `crates/cz-core/src`, with their unit tests. "CLI" is `crates/cz-rs/src/lib.rs`, tested in `crates/cz-rs/tests`.

| Task | Change | Test |
|---|---|---|
| Commit message rule | `Message::check` in `message.rs` | `each_rule_blocks` |
| Scan: token format | `TOKENS` in `scan/secret.rs` | `l3_finds_every_known_prefix_*` |
| Scan: other kinds | `personal`, `risky_file`, `junk_file` in `scan.rs` | `s3_*`, `s4_*` |
| Rule with its own level | also `Rules` and `DEFAULTS` in `config.rs`, README rules | `r8_*` |
| Guard: git command | `inspect_git` in `guard.rs`, README list | `denies_destructive_*`, `r4_r6_*` |
| Guard: other program | `inspect_program`; `gh`, `glab`, `tea` in `HOST_PROGRAMS`; wrappers in `unwrap` | `a1_*`, `follows_wrappers_*` |
| `commit` option | `CommitArgs` in CLI, and `--retry` below | `retry_*` |
| Something only GitHub does | `Host` in `host.rs`, `gh.rs`, [ADR 0032](docs/adr/0032-remote-hosts.md) | `host/fake.rs`, `tests/github.rs`, `tests/stacks.rs` |
| Job runner | `jobs.rs`; a built-in check before a push goes in `hooks::pre_push` | `j*` in `tests/jobs.rs` |
| New command | `Cmd`, `start` in CLI; logic in `cz-core` | new |
| Agent integration | `Agent` in `setup.rs`, `plugins/`, CLI `--agent` help, README table | `r13_*` |

Scan and guard changes also add near misses to `s2_lets_*`, `s3_lets_*` or `allows_*`.

## Invariants

- The hook runs before every agent shell command: keep it small and linear. No output means allowed; unreadable input is denied.
- `Stop::Deny` is final, `Stop::Ask` lets a person allow it. An agent can never approve or pause.
- `Stop::Raw` is a plain `git commit`. `hooks.rs` lets it run unless a repo that chose our rules would get a bad message, an editor, or no check by our git hooks.
- The guard reads `cz-rs <x>` like `git <x>`. A new command that publishes needs its own `Ask`. In `cz-rs commit` it reads only what follows `--`: no named option may skip hooks.
- Unknown commands go to git: never reuse a git name.
- A repo's config cannot turn off the user's strict mode or approval (`config::load`). A committed `cz-rs.toml` is read from `HEAD`: uncommitted edits do nothing.
- Findings name the place and kind, never the value. Build fake secrets with `fake` or `token` in tests, or the scanner blocks your commit.
- Diffs are streamed, never held whole.
- `--retry` replays the message and `git_args` only, and `--type`, `--scope`, `--subject` or `--body` replace that part. A new `commit` option also goes in `is_commit_option` (`guard.rs`), or `cz-rs --<option> -- --no-verify` passes the guard. Options for git go in `git_args`, before the user's own; options that build the message go in `Answers` (`prompt.rs`) and `conflicts_with_all`.
- `setup` plans everything before writing and never edits a hook it did not write. It refuses installed plugins that differ from `plugins/`. Before you edit one that was released, keep its old text as `plugins/<agent>-<version>` and list it in `setup.rs`, or current users cannot upgrade. Then run `just plugins` and `just agents`.
- Success is one `ok` line. Denials stay under 200 bytes, chain prefix included. Errors say what to run next.

## Done when

1. The new test fails without the change. Its name starts with the [spec](docs/specs/README.md) requirement number, if any.
2. `just check` passes, no test removed or weakened, no lint silenced.
3. A change users see has a line under `Unreleased` in `CHANGELOG.md`.
4. A fresh reviewer failed to break a guard change.

Ask first: new dependency, changed default, writes outside the repo. New command, rule or module: [specs and decisions](.github/CONTRIBUTING.md#specs-and-decisions).

## Commit

`git add` one idea with its test, then `just run commit --type fix --scope guard --subject "<what changed>" --body "<why>"`. The sandbox cannot see global git config: set your user's name and email in this repo, never an agent's. Push only when told to. `main` changes only through a pull request, also for a release: `cz-rs release --branch`, then tag after the merge.
