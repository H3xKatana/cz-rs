# Spec: flow (branches, worktrees, undo, split)

## Objective
Several agents and people work in one repository at the same time, each on a clean branch, and nobody loses work. Releases are in [SPEC-release.md](SPEC-release.md).

## Commands
| Command | Behaviour |
|---|---|
| `cz-rs start feat/add-login` | New branch from the up-to-date base. `--worktree[=<path>]` gives it its own folder. `--issue 12` names it `feat/issue-12-add-login`. |
| `cz-rs sync` | Merges the base into the current branch. |
| `cz-rs finish [<branch>...]` | Removes merged branches and their worktrees. Without a name: the current branch. `--all`: every merged branch. `--dry-run` only lists. |
| `cz-rs trees [--json]` | One line for every worktree: branch, changes, commits ahead and behind, merged or not, last activity, locked or missing. |
| `cz-rs trees open feat/x` | Prints the folder of a branch, and makes it first when there is none. |
| `cz-rs trees clean` | Shows which worktrees can go. `--apply` removes them. |
| `cz-rs undo` | Reverses the last `commit`, `start`, `sync` or `finish` made here. |
| `cz-rs split` | Proposes how to split a mixed tree into few commits. |

These names hide git aliases of the same name. `git <alias>` still runs them.

## Definitions
- **Base:** the branch work starts from and returns to. `[branch] base` in `cz-rs.toml` names it. Without it: the default branch of `upstream`, else of `origin`, else of the only remote, else a local `main`, `master` or `develop`.
- **Published:** a remote-tracking branch contains the commit.
- **Dirty:** staged, unstaged or untracked changes, or a merge, rebase, cherry-pick, revert or bisect in progress.

## Start
- **F1** The name is `<type>/<words>` as in [Conventional Branch 1.1.0](https://conventionalbranch.org/): lowercase letters, digits, single hyphens and dots. The type is any commit type of the config, or one that only branches have, from `[branch] types`. Words are converted, an unknown type is refused.
- **F2** The base is fetched first. When the remote cannot be reached it stops, and `--offline` uses the last known state. Without a remote it uses the local base.
- **F3** Many calls at once in one repository all succeed when the names differ. With the same name exactly one succeeds.
- **F4** Without `--worktree` a dirty tree is refused, so nobody's work moves to another branch by accident. `--carry` takes the changes along.
- **F5** The branch has no upstream, so a plain `git push` cannot reach the base.
- **F6** A failed start leaves no branch and no folder behind, unless a checkout hook wrote files there.
- **F6a** A new worktree keeps the guard. Agent hooks that the main checkout has, or the folder `start` runs in, and that the new worktree lacks because they are not committed, are installed there as `cz-rs setup` does, and the output says so. For Codex and pi one line says how to approve the hook in the new folder. An uncommitted hook of ours alone does not count as a change: it blocks neither `sync` nor `finish`.

## Sync
- **F7** It merges and never rebases, so no commit that exists is ever rewritten. On the base branch it only fast-forwards.
- **F8** Tracked changes, a detached `HEAD` or an operation in progress are refused before anything changes.
- **F9** On conflict it exits 1, names the files, and gives the command to continue and the command to go back.

## Finish
- **F10** A branch is merged only when that is proven: its last commit is in the base, or the base at some commit already contained every change of the branch. The second covers squash and rebase merges, and it is asked for each state the branch ever had: a line that was merged and that the branch then changed back counts as not merged. Merge drivers of the user do not count as proof, and any doubt means not merged. A branch without commits of its own is kept: an agent may just have started it.
- **F10a** `--all` keeps a merged worktree that someone may still work in: a commit or switch there within the last day, or made within it, or a running process whose working folder is inside, where the system shows it (Linux, processes of the same user). It says which. Naming the branch removes it.
- **F11** Kept with the reason: a dirty worktree, a locked worktree, commits that are not in the base, the base itself, and edits hidden with `skip-worktree` or `assume-unchanged`.
- **F12** Ignored files are lost with a worktree, so they keep it, and their names are listed, never their content. Dependency and build folders and caches do not count. A log does. Inside such a folder these still count: files that look like secrets or data, as `risky-file` knows them, a repository with changes or with commits that are on no remote, and any worktree of this repo. In dependency folders only the top is searched, because packages bring test keys. `--discard-ignored` removes them too.
- **F12a** `--discard-ignored` needs a person when files would be lost: a question at the terminal, else an approval request and exit 5, in `finish` and in `trees clean --apply`. It lists the worktrees and the files, also those inside ignored folders, never their content. The yes is for exactly that list, and a file that appears later keeps its worktree. Nothing is locked or removed before the answer. With nothing to lose, or without removing anything, it asks nothing. `approval = "off"` turns the question off.
- **F12c** `finish <folder>` takes the branch of that worktree. A worktree without a branch goes, here and in `trees clean`, when a branch or remote branch has its commit and F11 and F12 allow it.
- **F12d** Before it is deleted, a worktree is moved aside and looked at once more. A file that another program writes meanwhile keeps the worktree, or the program finds the folder gone. It is never deleted unseen. Then git's lock on its `HEAD` is held until it is gone, so a commit either landed before and keeps the worktree, or fails where it is made.
- **F13** Each removal prints the commit and the commands that restore it. Nothing on a remote is deleted. A branch is deleted only while it is at the commit that was checked. `--force` is never given to `git worktree remove`.
- **F13a** What it takes to restore a branch is written down before the branch goes, so `undo` works after a killed `finish` or `trees clean`.
- **F13b** `undo` makes a worktree under another name and moves it to its place when all files are there. A killed `undo` can be repeated, and it never takes half a folder for the whole.
- **F14** A named branch that is kept makes the command exit 1.

## Trees
- **F27** The overview changes nothing and takes no lock, so it never disturbs a running agent. It compares with the base as last fetched. `--json` has the same facts as an array.
- **F28** `trees open` prints only the path on stdout, so an agent can use it directly. An existing worktree is reused, one that another agent is creating is waited for, a branch that is only on the remote is fetched, and a folder deleted by hand is made again. Two calls at once get the same folder.
- **F28a** Another call may add or remove a worktree at any moment, and git then fails in every command that reads them all. Such a git call is repeated for up to two seconds. `trees` leaves out a worktree that went after the list was made.
- **F29** `trees clean` removes a linked worktree and its branch when the branch is merged (F10) or never had a commit, and nothing happened there for a day (`--idle <days>`): an agent may still stand in a worktree that was merged a moment ago. When only the folder is missing, git's record of it goes and the branch stays. F11 to F13 apply. The worktree it runs in, locked ones, those being created, and those whose commit is on no branch are kept, the last with the command that names it, and so is one with a running process in it (F10a).
- **F30** `[trees] copy` and `link` name ignored files a new worktree needs, such as `.env` or `node_modules`. Only files inside the repository that git ignores in both places are taken, nothing is overwritten, and their content is never printed. An unchanged copy does not keep a worktree from being removed, a changed one does.

## Undo
- **F15** A commit is undone by moving the branch back. Its changes stay staged.
- **F15a** Commits through `cz-rs` in one worktree take turns, so each reports its own result. The next one also waits for a commit whose `cz-rs` was killed, because git finishes it all the same, and then names that commit when it took the staged changes.
- **F16** It refuses when the commit is published, when anything came after the action, when a started branch has commits or its folder has files git cannot restore, or when the commit is a merge.
- **F16a** `start`, `finish` and `undo` never replace an ignored file with one that the other branch tracks. They stay on the branch and name the file. `sync` does what `git merge` does, which has no way to refuse this.
- **F17** The record belongs to the worktree, so one agent cannot undo the action of an agent in another worktree. It holds one action.

## In a stack
Stacks are described in [SPEC-stacks.md](SPEC-stacks.md).
- **F31** `finish` and `trees clean` keep a branch that others are stacked on, and name them. After `stack restack` nothing holds it any more. A stacked branch without commits of its own never counts as merged. `undo` of `finish` also restores the place in the stack.
- **F32** `sync` refuses when other branches are above or below, because a merge in one of them would not reach the rest, and points to `stack restack --latest`. A stack of one branch is synced as usual.
- **F33** `undo` of a commit or a sync names the branches above that still contain it. `undo` of `start` refuses while a branch is stacked on it. A restack is undone with `stack undo`, and `undo` says so.

## Branch name rule
- **F18** `branch-name` (warn) checks the name against F1. The main branches, the base, `release/`, `hotfix/`, `dependabot/`, `renovate/`, names with an issue number (`123-login`, `ABC-123-login`) and a detached `HEAD` pass. It speaks once, at the first commit on a branch, in one line with the rename command. It is silent when the branch is on a remote or came from one, because others may use that name. `block` applies to every commit. Strict mode does not turn the warning into a block.

## Split
- **F25** Only on request. It groups changed files into at most three commits: CI, documentation, and everything else, because code, its tests and its dependencies belong together. It prints the commands and changes nothing. The caller runs them or not.
- **F26** One group means one commit, and it says so. Staged files are a choice already, so it refuses until they are committed or unstaged.

## Not included
- `start` on top of another branch. `stack create` does that.
- Rebase, conflict resolution, stash, and deleting branches on a remote.
- Undo of a release, of more than one action, or of plain git commands.
- Splitting the changes inside one file.

## Testing
`crates/cz-rs/tests/flow.rs` runs the real binary in real repositories, with a local bare repository as the remote. Test names start with the requirement.
