# Spec: stage 1 (commit-core, guard, lint)

## Objective
A commit made by a person or an agent is well formed, linted and free of AI attribution, or it does not happen.

## Commands
| Command | Behaviour |
|---|---|
| `cz commit` | Prompts in a terminal. With `--type` and `--subject` it never prompts. |
| `cz commit --dry-run` | Prints the message. Refuses `--all`, `--amend` and git options, which it would ignore. |
| `cz commit --retry` | Reuses the message of the last failed commit. |
| `cz setup` | Installs both hooks in this repo. `--undo` removes only what it added. |
| `cz <anything else>` | Runs `git <anything else>` unchanged, with git's exit code. |

`cz` and `cz-rs` are the same program. Hooks and messages use `cz-rs`, because Commitizen also installs `cz`.
Setup is not called `init`: `cz init` must stay `git init`.

## Requirements
- **R1** Invalid messages exit 1 and create no commit. The error states the problem and the fix.
- **R2** Without a terminal, `cz` never waits for input.
- **R3** Success prints one line: `ok <hash> <header>`.
- **R4** Output budget, enforced by tests: success at most 120 bytes plus the header, each guard denial at most 200 bytes, errors in the config included. Bytes stand in for tokens.
- **R5** AI co-author and "Generated with" lines are removed. Human co-authors are kept, including people named Claude.
- **R6** The guard denies `--no-verify`, force-push, `reset --hard`, `clean -f`, `git worktree remove`, `git branch -D`, and `git stash drop` or `clear`, including through `cz`. It allows text that only mentions them. A plain `git commit` is denied only in a repo that chose our rules, when its message breaks them, when it would open an editor, or when our git hooks may not run ([ADR 0039](../adr/0039-let-a-checked-git-commit-run.md)). The refusal holds the corrected `cz-rs commit` line when there is one.
- **R14** A person can pause the guard in one worktree with `cz-rs pause`, for 15 minutes by default and at most two hours. An agent cannot. It needs active git hooks, which go on checking each commit. Skipped hooks, `cz-rs approve` and `cz-rs pause` stay refused. `doctor` shows the pause.
- **R7** `commit-msg` applies the same rules to commits that bypass the guard. Merge, revert, fixup and squash messages pass.
- **R8** Config layers: defaults, user, repo, flags. An unknown key is an error naming its file. Once the repo has a commit, only the committed `cz-rs.toml` counts, also when there is none. If the committed one cannot be read, a valid copy in the working tree counts, so the mistake can be corrected. A `cz-rs.toml` with a mistake cannot be committed through `cz-rs` or its hooks.
- **R9** `setup` is idempotent and keeps other settings and hooks. It replaces what an earlier version installed. `--undo` restores a settings file byte for byte when nothing else changed it. It never edits a hook it did not write, one that was edited since, or one outside the repo, except that it moves lefthook's behind ours (J16 in [SPEC-hooks.md](SPEC-hooks.md)): it installs the agent hook, prints the line to add, and exits 1 until that line is there.
- **R12** `--retry` replays the last attempt with its options. A newer attempt replaces it, and it refuses once `HEAD` has moved or its folder is gone.
- **R10** (replaced by [SPEC-hooks.md](SPEC-hooks.md)) Lint runs configured commands on staged files only, never installs a linter, and never stages unrelated edits. Commands from a repo's config stay off until the user trusts them, and any change to them needs trust again.
- **R11** (stage 2) An agent cannot weaken its own rules: changed repo config takes effect only once committed, and an agent needs approval for a commit that contains it. Other commits do not ask. `cz-rs check` says when a change is waiting.

- **R13** Claude Code, Codex, opencode and pi are supported from the first release. `setup` installs for the agents it finds, or for those named with `--agent`. All four use the same rules through `cz-rs agent-hook`.

## Structure
`crates/cz-core` is the library: rules, guard, hooks and setup, with no terminal code. `crates/cz-rs` is the command built on it. Another front end, such as an editor plugin, uses `cz-core` directly or calls `cz-rs`.
In `cz-core/src`: `message` rules · `config` layers · `guard` agent decisions · `hooks` · `setup` · `commit` · `git`. In `cz-rs`: `src/lib.rs` commands, `src/prompt.rs` prompts, `tests/` the real binary against real repos. `dev/` runs Rust in Docker.

## Code style
Small modules, plain functions, few dependencies. Comments give reasons only. Errors are written as the next step:
`error: unknown type "feature", use one of: build chore ci docs feat ...`

## Testing
Unit tests sit beside the rules. `tests/` runs the built binary in temporary repos. Every requirement above has a test naming its number.
Gate: `dev/cargo.sh fmt --check`, `dev/cargo.sh clippy --all-targets -- -D warnings`, `dev/cargo.sh test`.
**Adversarial review:** at the end of each stage, and after any change to `guard`, fresh reviewers try to break it. A finding counts only when a run proves it; each one fixed gains a regression test.

## Boundaries
- **Always:** test in throwaway repos; show the failing test before a fix.
- **Ask first:** new dependency, changed default rule, anything outside the repo.
- **Never:** push, publish, touch global agent or git config, delete a test to pass.

## Success criteria
1. R1 to R9, R12 and R13 pass, and the gate is clean.
2. A real Claude Code session told to commit in a throwaway repo tries `git commit` and finishes with a valid `cz-rs` commit.
3. Adversarial review has no open proven finding against them.

## Open questions
- Strip AI attribution by default for the public, or make it opt-in? Current choice: on by default.
