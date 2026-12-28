# Jobs

A job is a command that your repo runs at a git hook: a linter, a formatter, a test. Jobs live in `cz.toml` next to the other rules, so you do not need lefthook, husky with lint-staged, or pre-commit.

```toml
[jobs.fmt]
run = "npx prettier --write {files}"
files = ["*.js", "*.ts", ":!vendor/"]
fix = true

[jobs.lint]
run = "npx eslint {files}"
files = ["*.js", "*.ts"]

[jobs.test]
run = "npm test"
on = "pre-push"
```

Commit `cz.toml`, then run `cz-rs setup` and `cz-rs approve` once in each clone. Git does not install hooks after a clone. In a Node project, `"prepare": "cz-rs setup || true"` in `package.json` does the first step.

## Settings

| Key | Default | Meaning |
|---|---|---|
| `run` | required | A line for `sh`, started at the top of the repo. It stops at the first command that fails |
| `on` | `"pre-commit"` | `"pre-commit"`, `"commit-msg"` or `"pre-push"` |
| `files` | every file | [Git patterns](https://git-scm.com/docs/gitglossary#Documentation/gitglossary.txt-pathspec). `*.js` matches in every folder, `src/` everything below it, and `:!vendor/` excludes. A job without a matching file is skipped |
| `fix` | `false` | Stage what the job changes. Only on `pre-commit` |
| `skip` | never | A list of `"merge"`, `"rebase"` and `"always"` |
| `timeout` | `300` | Seconds until the job is stopped |

`{files}` in `run` becomes the matching files, with paths from the top of the repo. Write it without quotes, and not inside a quoted script such as `bash -c '...'`. Without `{files}` the job checks the whole project, and runs when any file matches. In a `commit-msg` job, `{message}` is the file with the message.

## What a job sees

A `pre-commit` job sees what you are committing, not newer edits. When the two differ, it runs in a temporary copy of the staged files, with your ignored files such as `node_modules` linked into it. Your unstaged work is not touched, also when you press Ctrl-C.

With `fix`, the fixed text goes into the commit. A file with unstaged edits keeps its text on disk.

A `pre-push` job sees the commits that you push, and its files are those that no remote has yet.

Jobs with `fix` run first, one by one, in the order of their names. The others run side by side.

## Accept jobs

Jobs are code from the repo on your machine, so none runs before you agreed. `cz-rs approve` shows them and asks. After that they run until one is added or changed. An agent cannot answer for you. The question covers the command, not the scripts that it calls.

Jobs in your own `~/.config/cz/config.toml` run in every repo where you ran `cz-rs setup`, without a question.

## Change jobs for yourself

Write to `cz.toml` inside the git folder, usually `.git/cz.toml`. It cannot be committed, applies to all worktrees of this clone, and holds only jobs:

```toml
[jobs.test]
skip = ["always"]
```

Then run `cz-rs approve`.

## By hand and in CI

```sh
cz-rs run                        # pre-commit jobs on staged files
cz-rs run lint --all             # one job on every tracked file
cz-rs run pre-commit pre-push --since origin/main --trust   # in CI
```

With `--all` and `--since`, a job that changes files fails. CI has nobody to ask, so it needs `--trust`. `--since` needs the history: fetch it, for example with `fetch-depth: 0` in `actions/checkout`.

## Keep another hook manager

Setup leaves the hooks of another tool alone and prints the line to add. lefthook and pre-commit write their hook files again, so put the calls in their settings instead:

```yaml
# lefthook.yml
pre-commit:
  jobs:
    - run: cz-rs pre-commit
commit-msg:
  jobs:
    - run: cz-rs commit-msg {1}
pre-push:
  jobs:
    - run: cz-rs pre-push
      use_stdin: true
```

## Move from lefthook

| `lefthook.yml` | `cz.toml` |
|---|---|
| `pre-commit: jobs: - name: lint` or `commands: lint:` | `[jobs.lint]` |
| `pre-push:` | `on = "pre-push"` |
| `run: eslint {staged_files}` or `{push_files}` | `run = "eslint {files}"` |
| `glob: "*.{js,ts}"` | `files = ["*.js", "*.ts"]` |
| `exclude: vendor/*` | add `":!vendor/"` to `files` |
| `stage_fixed: true` | `fix = true` |
| `skip: [merge, rebase]` | `skip = ["merge", "rebase"]` |
| `parallel: true` | nothing, this is the default |
| `{1}` in `commit-msg` | `{message}` |
| `env:` | `run = "NAME=value command"` |
| `root: web/` without file names | `run = "cd web && npm test"` |
| `lefthook-local.yml` | `.git/cz.toml` |
| `lefthook run pre-commit --all-files` | `cz-rs run --all` |

Then run `lefthook uninstall`, delete `lefthook.yml`, and run `cz-rs setup`.

There is no counterpart for `root` with file names, `remotes`, `tags`, `interactive`, and hooks other than these three.
