## Git

`cz-rs` checks commits and pushes here. When it refuses, run the command it names.

- Start a task in its own folder: `cz-rs start <type>/<name> --worktree`. Work in the folder it prints.
- `git add` one idea with its test, then `cz-rs commit --type <type> --subject "<what changed>" --body "<why>"`.
- Message refused: send only the wrong part, `cz-rs commit --retry --subject "<corrected>"`. File refused: fix it, `git add` it, then `cz-rs commit --retry`.
- Never work around a refusal: no `--no-verify`, no edit of `cz-rs.toml`, no script that hides the command.
- A person has to agree: show them the exact `cz-rs approve` line and stop. After their yes, repeat the same command before any new commit.
- Publish only when asked: `cz-rs pr --tested "<command and result>"`.
- After the merge: `cz-rs finish <branch>`.
