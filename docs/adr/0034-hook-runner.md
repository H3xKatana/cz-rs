# 0034. Run jobs in a copy when unstaged work is in the way

- Status: accepted
- Recorded: 2026-12-28, together with the code

## Context

A hook has to judge what is being committed, but tools read files from disk, and the disk often holds newer edits. lefthook, lint-staged and pre-commit solve this in the same way: save the unstaged edits as a patch, remove them, run, apply the patch. The open and closed reports in [SPEC-hooks.md](../specs/SPEC-hooks.md#what-goes-wrong-elsewhere) show the two ways this fails: the patch no longer applies after a formatter ran, or the process dies in between. Agents make both more likely, because they commit parts of a tree while they keep editing.

Jobs also bring a second problem: they are code from the repo that runs on the user's machine.

## Decision

- Files on disk that hold unstaged edits are never written. When they are in the way, jobs run in a temporary copy of the staged tree. Otherwise they run in place, which costs nothing.
- The copy is a small worktree with its own index and `HEAD`, which the repo does not list. Ignored files are linked into it, so installed packages work.
- A fix goes into the commit. The user's edited file keeps its text, and the next commit fixes it again.
- Hooks refuse while jobs are not accepted. A person accepts exact texts with `cz-rs approve`. They stay in `CZ_JOBS_TRUST` in the shared git folder until a job changes.
- Jobs are named tables under `[jobs]`, so the layers of the configuration merge them. The personal layer is `.git/cz-rs.toml`.
- A small `sh` process waits for the end of `cz-rs` and then stops the jobs, because the standard library cannot handle signals.

- An existing lefthook runs behind our hook, from its own hook file. So its own program decides what runs, and we do not copy its rules.
- `cz-rs import` helps to leave lefthook. It reads `lefthook dump --format json`, which merges all files and formats.

## Options rejected

- **Hide the unstaged edits with a patch or a stash.** Fails as described above.
- **Always use the copy.** Simpler, but a build tool would start cold for every commit.
- **Merge the fix into the user's edited file.** Writes to a file with unstaged work, and can conflict.
- **Skip jobs that nobody accepted, with a warning.** An agent could then turn checks off by editing `.git/cz-rs.toml`.
- **A list of arguments instead of a line for `sh`.** Safer to read, but most existing commands are shell lines. File names stay safe because they are passed as arguments.
- **`cz-rs.local.toml` next to `cz-rs.toml`.** Every repo would have to ignore it.
- **Read `lefthook.yml` and run its jobs ourselves.** Needs a YAML crate, and every difference from lefthook would be a bug.
- **Ask people to call `cz-rs` from `lefthook.yml`.** Still works, but the repo has to change before one person can use `cz-rs`.
- **A key for the number of parallel jobs, an order, an environment, a working directory.** Few people use them, see the table in the spec.

## Consequences

- In a dirty tree, a job for the whole project costs one checkout. In the sandbox `run` took about 90 ms with 1,000 small files and 260 ms with 4,000, against 60 and 115 ms in place. Build tools that key their cache by path rebuild there.
- A job cannot depend on an untracked file. That is intended: CI does not have it either.
- After a teammate changes a job, everyone accepts it once before the next commit. Unattended agents stop there.
- A program that can write to `.git` can forge the acceptance, see [ADR 0011](0011-guardrail-not-security-boundary.md).
- Behind our hook, lefthook still hides unstaged edits with a patch. Only our own jobs avoid that.
- `lefthook install` replaces our hook until the next `cz-rs setup`.
- `git commit --no-verify` skips jobs, so CI has to run them too.

## Sources

- [SPEC-hooks.md](../specs/SPEC-hooks.md)
- lint-staged [gitWorkflow.js](https://github.com/lint-staged/lint-staged/blob/ef74d6e77fb09ddc3cd7f85e0bdddb90002108b4/lib/gitWorkflow.js), lefthook [guard.go](https://github.com/evilmartians/lefthook/blob/a45e9fa8e8e6543fb14a4654bca62f09b3f4e3d7/internal/run/controller/guard.go), pre-commit [staged_files_only.py](https://github.com/pre-commit/pre-commit/blob/e2d26b6868e6eeb7cced42d72e49efb5530876d4/pre_commit/staged_files_only.py)
- `crates/cz-core/src/jobs.rs`
