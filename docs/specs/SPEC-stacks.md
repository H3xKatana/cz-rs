# Spec: stacks and queue

## Objective
A large change lands as several small PRs, in order, while several agents work on it in their own worktrees. No commit is lost, nobody's work is overwritten, and nothing lands that was not tested in the state in which it lands.

Decisions: [ADR 0020](../adr/0020-stacked-branches.md) for stacks, [ADR 0021](../adr/0021-merge-queue.md) for the queue. Sources are linked there.

## Words
| Word | Meaning |
|---|---|
| trunk | The branch the stack lands in, usually `main`. It is not part of the stack. |
| stack | Branches in a chain, each started from the one below. Each has its own PR. Two branches may share a parent. |
| parent | The branch directly below. The parent of the bottom branch is the trunk. The PR targets the parent. |
| base | The commit of the parent on which the branch was last placed. Its own commits are those after the base. |
| restack | Put a branch back on top of its parent after the parent changed. Only its own commits move. |
| land | Merge the bottom PR into the trunk. The branch above becomes the new bottom. |
| queue | PRs waiting to land in order, each tested together with everything ahead of it. |
| batch | Several queued PRs that land together. GitHub calls it a merge group. |
| eviction | A PR leaves the queue without landing, for example because a check failed. The PRs stacked on it leave too. |

## Commands
| Command | Does |
|---|---|
| `cz-rs stack` | Shows the stack, one line per branch |
| `cz-rs stack create <name>` | Starts a branch on the current one |
| `cz-rs stack track --parent <branch>` | Adds the current branch to a stack, or gives it another parent |
| `cz-rs stack track --from-prs` | Rebuilds the stack from the open PRs |
| `cz-rs stack restack [--merge] [--latest]` | Restacks, or goes on after a conflict |
| `cz-rs stack undo` | Goes back to before the last restack |
| `cz-rs stack submit --tested "<command and result>"` | Pushes, opens PRs and corrects their bases. `--tested` is needed only when a PR is new |
| `cz-rs stack land [--method squash]` | Lands the bottom PR |
| `cz-rs queue`, `queue add`, `queue remove` | Follows, adds or removes PRs in GitHub's queue |

## Stacks
Test names in `crates/cz-rs/tests/stacks.rs` start with these numbers.

- **T1** `create` starts a branch on the current one. It refuses a branch that is neither the trunk nor in a stack, and `track` refuses a parent that is above the branch.
- **T2** The stack is shown in one line per branch: its number of commits, whether origin has it, and whether it needs a restack. Renaming or deleting a branch with git keeps this right.
- **T3** Restack moves only the own commits of each branch, from the bottom up, and returns to the branch where it started. Without a reason nothing moves: a newer trunk counts only with `--latest`.
- **T4** A bottom branch that landed by squash, merge or rebase is recognised, also when its text was edited during the merge if `gh` can answer. It leaves the stack, the branch above takes its place, and the local branch is kept. Commits made after the merge are kept.
- **T5** A conflict stops with the files and the next command. After `git add`, the same `restack` command goes on with the options it started with.
- **T6** Before a branch is touched, its commit and record are saved. `undo` restores all of them, during a conflict or afterwards. It refuses when a branch has newer commits, and changes nothing then.
- **T7** A worktree with uncommitted changes, or with an unfinished merge or rebase that is not ours, is refused.
- **T8** A restack that is killed can be continued or undone.
- **T9** A branch checked out in another worktree is not moved or pushed. The output gives the command to run there.
- **T10** Commands of several agents in one clone wait for each other and lose nothing.
- **T11** `submit` sends nothing before a person approves exactly what will happen, and then exits with 5. New PRs follow the rules in [SPEC-github.md](SPEC-github.md): `--tested`, `--why`, `--size-reason` and `--draft` apply to each new PR, and the title is the header of its first commit. A blocking scan result in any branch stops it. If one submit both replaces published commits and opens PRs, these are two approvals.
- **T12** Replacing published commits is called `REWRITES PUBLISHED HISTORY` in the plan. `restack --merge` updates with merge commits, and then nothing is replaced. When published commits are replaced, all changed branches are pushed together or none.
- **T13** A push replaces a remote branch only if its commits were once on the local branch, or the local branch has the same changes. It names the commits it would lose otherwise. A push by someone else between the check and the push makes ours fail.
- **T14** `land` merges the bottom PR on GitHub at the approved commit, then restacks the rest. When the rest was rebased, `submit` moves the next PR to the trunk before it pushes, so that checks run against the right base.
- **T15** `land` refuses a PR that is out of date with the local branch, a draft, a branch without the newest trunk, and failed or unfinished checks. If no checks ran, the plan says so.
- **T16** In a new clone, the stack is rebuilt from the open PRs. Missing local branches are created.

## Queue
- **Q1** `queue add` adds the current PR and all PRs below it to GitHub's queue after one approval, and tells GitHub that they are a stack. Without a queue on the repo, it says why and points to `stack land`.
- **Q2** `queue` shows position, state and expected time for each branch of the stack.
- **Q3** `queue remove` takes the current PR out, after approval.
- **Q4** For an evicted PR it shows when, GitHub's reason, the failed checks and the next commands.

## When things go wrong
| Failure | Result |
|---|---|
| Killed during a restack | Run `restack` or `undo`. The lock ends with the process. |
| Killed between the content and the commit of a `--merge` step | The worktree has staged changes and is refused as dirty. The branch itself has not moved. |
| `undo` file damaged | The error names the file. Old commits are also in the reflog and under `refs/worktree/cz-undo/`. |
| Push of replaced commits is refused | Nothing was pushed. A PR whose base was already changed keeps the new base. Run `submit` again. |
| Pushed, but opening a PR failed | Run `submit` again. It opens what is missing, after a new approval. |
| Landed, but the restack conflicts | The output says that the PR landed, then how to continue. |
| GitHub is unreachable | `submit` and `land` stop before changing anything. `restack` needs `origin` when there is one. |
| The trunk moves between the check and the merge in `land` | The PR lands on a trunk it was not tested with. The window is the time of one request. GitHub closes it if branch protection requires up-to-date branches. |
| A parent was rewritten before a new clone was made | `--from-prs` cannot know the old base. The restack may then show conflicts in commits of the parent. |

## Settings that matter on GitHub
- Checks run on the upper PRs only if the workflow accepts their base. `on: pull_request` without a `branches` filter does.
- A queue needs `on: merge_group` in the workflow. Without it the required checks never report.

## Not included
- Reordering, folding or splitting branches. `track --parent` moves one branch.
- Stacks from a fork. GitHub needs all branches of a stack in one repository.
- A remote with a name other than `origin`.
- GitHub Enterprise Server. `land` and `queue add` need GitHub's asynchronous merge API.
- A queue service of our own, batches without GitHub, and turning a queue on.
