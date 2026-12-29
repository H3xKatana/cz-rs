# Spec: hooks (the repo's own jobs)

## Objective
A repo runs its linters, formatters and tests at git hooks, by hand and in CI from `cz-rs.toml`, without lefthook, husky, lint-staged or pre-commit. The user page is [jobs.md](../jobs.md), the reasons are in [ADR 0034](../adr/0034-hook-runner.md).

## What people use
Public `lefthook.yml` files on GitHub that contain a word, from code search on 2026-12-28. The numbers are GitHub's estimates and count any mention.

| Word | Files | Here |
|---|---|---|
| `pre-commit` | 20,992 | yes |
| `parallel` | 15,168 | always |
| `staged_files` | 14,608 | `{files}` |
| `pre-push` | 9,184 | yes |
| `stage_fixed` | 9,168 | `fix` |
| `commit-msg` | 8,032 | yes |
| `skip` | 3,916 | `skip` |
| `exclude` | 3,172 | a pattern that starts with `:!` |
| `root` | 1,544 | no, use `cd` in `run` |
| `tags` | 1,436 | no, name the jobs |
| `scripts` | 696 | no, call the script in `run` |
| `priority` | 659 | no, jobs that fix run first |
| `env` | 605 | no, set it in `run` |
| `post-checkout` | 402 | no |
| `remotes` | 322 | no |
| `interactive` | 289 | no |

## What goes wrong elsewhere

| Complaint | Where | Here |
|---|---|---|
| Unstaged work is hidden, then restored with a patch. The restore fails after a formatter changed the same lines | [lefthook 1369](https://github.com/evilmartians/lefthook/issues/1369), [lint-staged 550](https://github.com/lint-staged/lint-staged/issues/550), [pre-commit 3245](https://github.com/pre-commit/pre-commit/issues/3245) | J3: nothing is hidden, so nothing is restored |
| A killed hook leaves the work hidden | [lint-staged 583](https://github.com/lint-staged/lint-staged/issues/583), [lefthook 1400](https://github.com/evilmartians/lefthook/issues/1400) | J4 |
| A fixer changes files and the commit goes through without the fix | [lefthook 58](https://github.com/evilmartians/lefthook/issues/58) | J5 |
| The command line is too long | [lint-staged 147](https://github.com/lint-staged/lint-staged/issues/147) | J6 |
| Names outside ASCII are escaped twice | [lefthook 786](https://github.com/evilmartians/lefthook/issues/786) | J6 |
| Too much output | [pre-commit 823](https://github.com/pre-commit/pre-commit/issues/823), [lefthook 473](https://github.com/evilmartians/lefthook/issues/473) | J1, J10 |
| After a merge, `pre-push` checks files of other people | [pre-commit 860](https://github.com/pre-commit/pre-commit/issues/860) | J12 |

## Requirements
- **J1** A failed job stops the commit or the push. Each job prints one line, and output only when it failed. `cz-rs commit` prints nothing about jobs that passed.
- **J2** Jobs with `fix` run first, one by one, in the order of their names. The others run side by side, at most four at once. All of them run, also after one failed.
- **J3** A `pre-commit` job sees what is being committed. When the files on disk differ, jobs run in a copy of the staged tree in a private temporary folder. For a job with `{files}`, only its own files count. For any other job every tracked and untracked file counts. Ignored files and submodules are linked into the copy, because jobs need installed packages. The copy has its own index and a detached `HEAD`: git commands of a job cannot reach the user's.
- **J4** Unstaged work is never moved or written, so an interrupted or killed run cannot lose it. When `cz-rs` dies, its jobs are stopped and the copy is deleted.
- **J5** With `fix = true`, changes to files being committed are staged. A file on disk is updated too, unless it has unstaged edits: then its text stays. Without `fix`, a job that changes such a file fails. Fixes that undo the whole commit stop it.
- **J6** File names are passed as arguments and never as shell text, with a `./` before a leading dash. Long lists are split into several calls. `{files}` inside a quoted script is refused, because the names would not arrive there.
- **J7** Nothing runs until a person accepted the exact jobs with `cz-rs approve`. Until then the hook refuses, also after any job was added or changed. Jobs from the user's own file need no question. The guard refuses `approve` and `run --trust` from an agent. Acceptance holds in every worktree of a clone.
- **J8** `.git/cz-rs.toml` changes jobs for one clone and holds nothing else. Such a change needs acceptance too, because an agent can write that file.
- **J9** `skip` takes `merge`, `rebase` and `always`.
- **J10** A job is stopped with everything it started after `timeout` seconds, or after 10 MB of output. At most 20 lines are shown, the first and last ten. The full output stays in the git folder.
- **J11** `cz-rs run` runs the same jobs by hand, `--all` over all tracked files, `--since <rev>` over the files changed since then. There a job that changes files fails, with `fix` too, so CI notices.
- **J12** The `pre-push` hook first runs the built-in checks, `hooks::pre_push`, then jobs. The hook is installed only when `[protect]`, `code-owner`, a job or lefthook needs it. The scan and the jobs look at commits that no remote has, as they are pushed and not as they are on disk. Files that only a merge brought in do not count.
- **J13** A `commit-msg` job gets the message file as `{message}`. When it changed the message, the built-in rules check it again.
- **J14** `setup` never edits the hook of another manager, except lefthook's (J16). A call to `cz-rs` in `lefthook.yml` or `.pre-commit-config.yaml` counts as installed when that manager owns the hook. The guard does not take that as proof that our checks run, so an agent has to use `cz-rs commit` there ([ADR 0039](../adr/0039-let-a-checked-git-commit-run.md)). The printed line for `pre-push` leaves standard input to the other hook, Git LFS included.
- **J15** A job that could never work is a configuration error that names the file.
- **J16** An existing lefthook configuration keeps working after `setup`, without an edit. `setup` moves lefthook's hook to `<hook>.lefthook`, and our hook calls it after our checks and jobs, with the arguments and the input from git. Without such a file it calls `lefthook run <hook>`. Its hooks count as the user's choice only when they were there before ours. Otherwise J7 applies to its configuration files. A missing lefthook prints one line and does not stop the commit. When lefthook writes its hooks again, ours is put back in front. Without jobs and without lefthook, a hook prints nothing.
- **J17** `import` prints the jobs of a lefthook configuration and changes nothing. It never runs a lefthook that is a file of the repo before a person accepted it. It names each option that it cannot translate, and leaves out a job whose command it cannot translate.

## Not included
- A YAML reader. `lefthook dump` turns YAML into JSON.
- An importer for husky, lint-staged and pre-commit.
- Installing tools, remote job lists, and hooks other than these three.
- A working directory per job. `{files}` are relative to the top of the repo.

## Limits
- A job in a copy reads linked packages. In a workspace, a link inside `node_modules` leads back to the files on disk.
- Acceptance covers the text of a job, not the scripts it calls.
- On Windows, a stopped job may leave programs it started, a killed run may leave its copy, and ignored files are linked only where the user may create links.

## Tests
`crates/cz-rs/tests/jobs.rs`, through real git hooks. Test names start with the requirement. `dev/test-lefthook.sh` compares six configurations with the real lefthook: alone, behind our hooks, and imported. All three have to run the same commands, except for jobs that `import` names as not translated.
