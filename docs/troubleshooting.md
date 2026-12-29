# Troubleshooting

Each entry was reproduced with version 0.1.0 plus the unreleased safety features.

## My change to `cz-rs.toml` has no effect

The committed version applies, and a new file counts only once it is committed. `cz-rs doctor` tells you when an edit is ignored. Commit `cz-rs.toml`, then the change counts. See [which value wins](configuration.md#which-value-wins).

## The agent asks for approval again after I approved

An approval covers the exact commands you were shown, each once. It is lost when:

- the agent changes the command, even by one space
- a new commit moves `HEAD`
- the agent asks for something else after your answer, because that starts a new set
- ten minutes pass

Tell the agent to repeat the exact commands, and nothing else, right after `cz-rs approve`.

## `git push` is rejected after an amend or a rebase

The commits on the remote are no longer part of your branch, so a plain push cannot work. Run `cz-rs pr`: it sees what happened and names the command that keeps your files and the published history. A force-push by an agent is refused. Run it yourself if you want the old commits gone.

## `this repo has new or changed jobs, and a person has to accept them once`

`cz-rs.toml` names commands to run on your machine. Read and accept them with `cz-rs approve`. See [Jobs](jobs.md#accept-jobs).

## `cz bump` of Commitizen is refused with `unknown type "bump"`

Commitizen commits through git, so our hooks check its message `bump: version 0.1.0 → 0.2.0`. Give it one of your types in the Commitizen config: `bump_message = "chore: release $new_version"`.

## A job fails in the hook and passes by hand

You have unstaged edits or a new file that is not staged, so the hook ran in a copy of the staged files. Often a `git add` is missing. See [What a job sees](jobs.md#what-a-job-sees).

## `exec: cz-rs: not found`

Git cannot find `cz-rs`, and refuses the commit. The program that runs git has a different `PATH` from your terminal. Put `cz-rs` in a folder on that `PATH`.

## `cz-rs is not on your PATH, so the hooks could not run it`

`cz-rs setup` stops before it writes anything. Put `cz-rs` in a folder on your `PATH` and run setup again.

## `is not ours to edit, and does not call cz-rs first`

The repo already has a git hook, for example from Husky. Setup never edits it, except that it moves [lefthook's](jobs.md#keep-lefthook) behind ours. Put the printed line where the message says, before all other commands, and run setup again. Further down it may never run: many hooks end with `exec` or `exit`. When the message ends with a command after `Run:`, that command does it all. The agent hooks are already installed at that point.

## `differs from the cz-rs version. Move it away and run setup again`

The opencode or pi plugin was edited, or it comes from a newer `cz-rs`. If you did not edit it, delete it and run setup again. Setup replaces an unedited plugin from version 0.1.0 without asking.

## `Nothing ran: cz-rs took too long`

The check did not finish in 5 seconds, so the command was refused. Usually `git` hangs, for example on a slow network drive. Run `git status` in the same folder to see it.

## `ok hooks active in this repo: git`, and no agent is named

Setup found no agent. Its program is not on the `PATH`, and the repo has no folder for it. Name it: `cz-rs setup --agent claude`.

## `HEAD has moved since that attempt`

You committed something after the failed attempt, so `--retry` refuses. The error prints the old message. Stage the right files and commit again with it.

## A warning appears only after I fix an error

When something blocks, only the blocking findings are printed. Run `cz-rs check` again after the fix.

## The identity entry is ignored

The key must match the URL of the remote `origin` exactly, upper and lower case included. `[identity."acme"]` does not match `github.com/Acme/web`.
