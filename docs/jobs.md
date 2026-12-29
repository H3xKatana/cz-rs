# Jobs

A job is a command that your repo runs at a git hook: a linter, a formatter, a test. Jobs live in `cz-rs.toml` next to the other rules, so you do not need lefthook, husky with lint-staged, or pre-commit.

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

Commit `cz-rs.toml`, then run `cz-rs setup` and `cz-rs approve` once in each clone. Git does not install hooks after a clone. In a Node project, `"prepare": "cz-rs setup || true"` in `package.json` does the first step.

## Settings

| Key | Default | Meaning |
|---|---|---|
| `run` | required | A line for `sh`, started at the top of the repo. It stops at the first command that fails |
| `on` | `"pre-commit"` | `"pre-commit"`, `"commit-msg"` or `"pre-push"` |
| `files` | every file | [Git patterns](https://git-scm.com/docs/gitglossary#Documentation/gitglossary.txt-pathspec). `*.js` matches in every folder, `src/` everything below it, and `:!vendor/` excludes. A job without a matching file is skipped |
| `fix` | `false` | Stage what the job changes. Only on `pre-commit` |
| `skip` | never | A list of `"merge"`, `"rebase"` and `"always"` |
| `timeout` | `300` | Seconds until the job is stopped |

`{files}` in `run` becomes the matching files, with paths from the top of the repo. Write it without quotes. Inside a quoted script the names would not arrive, so that is refused: write `sh -c 'grep x "$@"' sh {files}`. Without `{files}` the job checks the whole project, and runs when any file matches. In a `commit-msg` job, `{message}` is the file with the message.

## What a job sees

A `pre-commit` job sees what you are committing, not newer edits. When the two differ, it runs in a temporary copy of the staged files, with your ignored files such as `node_modules` linked into it. Your unstaged work is not touched, also when you press Ctrl-C.

With `fix`, the fixed text goes into the commit. A file with unstaged edits keeps its text on disk.

A `pre-push` job sees the commits that you push, and its files are those that no remote has yet. After you add the first one, run `cz-rs setup` again: it installs that hook only when something needs it. The same hook then looks for secrets in those commits.

Jobs with `fix` run first, one by one, in the order of their names. The others run side by side.

## Accept jobs

Jobs are code from the repo on your machine, so none runs before you agreed. `cz-rs approve` shows them and asks. After that they run until one is added or changed. An agent cannot answer for you. The question covers the command, not the scripts that it calls.

Jobs in your own `~/.config/cz-rs/config.toml` run in every repo where you ran `cz-rs setup`, without a question.

## Change jobs for yourself

Write to `cz-rs.toml` inside the git folder, usually `.git/cz-rs.toml`. It cannot be committed, applies to all worktrees of this clone, and holds only jobs:

```toml
[jobs.test]
skip = ["always"]
```

Then run `cz-rs approve`.

## In GitHub Actions

One step checks a pull request. It installs `cz-rs`, fetches the history it needs, looks for secrets in every commit, checks the title, and runs the jobs on the changed files:

```yaml
- uses: actions/checkout@v7
- uses: H3xKatana/cz-rs@v0.2.1
```

If your jobs call other tools, install those before this step. All checks run even when one fails, so one run shows every problem.

| Input | Default | Meaning |
|---|---|---|
| `jobs` | `true` | Run the jobs in `cz-rs.toml` |
| `title` | `true` | Check the title, because a squash merge uses it as the commit message. Titles by bots are never checked |
| `version` | that of the action | Use another version. If you pin the action to a commit, the program is pinned too. A `cz-rs` that is already on the runner is used when this is empty |

It runs on Linux and macOS runners, for the events `pull_request`, `merge_group` and `push`.
**What a pull request can change.** The workflow, `cz-rs.toml` with its jobs, `.gitleaks.toml` and a `cz:allow` mark all come from the pull request, and here no person is asked about them. Put `cz-rs.toml`, `.gitleaks*` and `.github/` in `CODEOWNERS` and require the owner's review, or read changes to them yourself.

It refuses `pull_request_target`, because that event would run code from a pull request with the secrets of your repo. The [example workflow](examples/github-actions/cz-rs.yml) is complete, and also runs again when somebody corrects the title.

## By hand and in other CI

```sh
cz-rs run                        # pre-commit jobs on staged files
cz-rs run lint --all             # one job on every tracked file
cz-rs run pre-commit pre-push --since origin/main --trust   # in CI
```

With `--all` and `--since`, a job that changes files fails. CI has nobody to ask, so it needs `--trust`. `--since` needs the history: fetch it, for example with `fetch-depth: 0` in `actions/checkout`.

## Keep lefthook

Run `cz-rs setup`. You do not have to edit `lefthook.yml`. At each commit and push our checks and jobs run first, then lefthook runs its own configuration. Hooks other than these three stay with lefthook alone.

- When you ran `lefthook install` before `cz-rs setup`, lefthook goes on without a question.
- Otherwise `cz-rs approve` asks once, and again after a lefthook file in the repo changed. Files that `extends`, `remotes` and scripts bring in are not part of the question.
- Without the lefthook program, the hook prints one line that names what was skipped, and the commit goes on.
- When lefthook writes its hooks again during a commit, ours is put back in front. After `npm install` or `lefthook install`, run `cz-rs setup` again.
- `LEFTHOOK=0` turns off lefthook and keeps our checks. `cz-rs run` does not run lefthook's jobs.
- `cz-rs setup --undo` puts lefthook's hooks back.

If `lefthook.yml` calls `cz-rs pre-commit`, `cz-rs commit-msg {1}` or `cz-rs pre-push` itself, setup leaves that hook to lefthook.

## Move from lefthook

```sh
cz-rs import > jobs.toml
```

This prints the jobs of your lefthook configuration in our format, and one `not translated:` line for each option that has no counterpart. It changes nothing. Put the jobs that you want in `cz-rs.toml` and commit it. Delete the lefthook files, then run `lefthook uninstall`, `cz-rs setup` and `cz-rs approve`.

lefthook itself reads the configuration, with `lefthook dump`. It comes from your `PATH` or `LEFTHOOK_BIN`. The one in the repo's `node_modules` is used only after you accepted lefthook with `cz-rs approve`. Without lefthook, `cz-rs import` can read only a single TOML or JSON file. For YAML, save the output of `lefthook dump --format json` to a file and name it: `cz-rs import <file>`.

| lefthook | Here |
|---|---|
| `jobs`, `commands` | `[jobs.<name>]` |
| `scripts`, `runner`, `args`, `source_dir` | the call in `run` |
| `group` | its jobs, with the group's settings |
| `run` | `run`. Here a line stops at the first command that fails |
| `{staged_files}`, `{push_files}` | `{files}` |
| `{1}` in `commit-msg` | `{message}` |
| `{staged_files}` inside a quoted script | not supported, the job is left out |
| `{files}`, `{all_files}`, `{0}`, `{lefthook_job_name}` | not supported, the job is left out |
| `glob` | `files`. Capital letters matter here. Not supported for `commit-msg` |
| `exclude` | a pattern in `files` that starts with `:!` |
| `glob_matcher: doublestar` | patterns that start with `:(glob)` |
| `root` | `cd <folder> &&` in `run`. Not supported together with file names |
| `env` | `export` lines in `run` |
| `stage_fixed` | `fix` |
| `timeout` | `timeout` |
| `skip: true`, `merge`, `rebase` | `skip` |
| `skip` with `ref` or `run`, `only` | not supported |
| `parallel` | always, except for jobs with `fix` |
| `piped`, `priority` | not supported. Jobs with `fix` run first, in the order of their names |
| `tags`, `exclude_tags`, `files`, `file_types`, `templates` | not supported |
| `interactive`, `use_stdin`, `follow`, `fail_text`, `output`, `colors`, `rc` | not supported |
| `fail_on_changes` | not a setting. A job without `fix` always fails when it changes files being committed |
| `extends`, `remotes` | their jobs, from `lefthook dump`. Not supported for a file |
| `lefthook-local.yml` | `.git/cz-rs.toml`. `import` prints both files as one |
| every other hook | not supported |
| every other option | not supported, `import` names it |

## Keep pre-commit

`cz-rs setup` keeps the hooks of the [pre-commit](https://pre-commit.com) framework as they are. It adds its own beside them, as `.git/hooks/pre-commit.legacy`. The framework runs that file first and stops the commit when it fails. `pre-commit install` keeps it. `pre-commit install -f` deletes it, then run `cz-rs setup` again. `cz-rs setup --undo` removes only our file.

To give `cz-rs` to everyone who uses the framework, without `cz-rs setup`, add this to `.pre-commit-config.yaml` and run `pre-commit install -t pre-commit -t commit-msg -t pre-push`:

```yaml
repos:
- repo: local
  hooks:
  - {id: cz-rs-pre-commit, name: cz-rs, language: system, entry: cz-rs pre-commit, stages: [pre-commit], pass_filenames: false, always_run: true}
  - {id: cz-rs-commit-msg, name: cz-rs message, language: system, entry: cz-rs commit-msg, stages: [commit-msg]}
```

`pass_filenames: false` is needed, because `cz-rs pre-commit` finds the staged files itself. Checks before a push need `cz-rs setup`: the framework does not hand on what git says about the push. `cz-rs doctor` and the agent guard do not count these entries, because they cannot see whether the framework runs them. With `cz-rs setup` as well, the checks run twice.

## Keep husky

Setup does not edit your files in `.husky`. It prints one line for each and where it goes: before all other commands, because a line further down may never run. After that, run `cz-rs setup` again. It says `ok` only when the line is in place and git runs the file.
