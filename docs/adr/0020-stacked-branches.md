# 0020. Keep stacks in git config and rebase with plain git

- Status: accepted
- Recorded: 2026-12-28

## Context
Several agents work in one clone, each in its own worktree. They need chains of small branches with one PR each. After a lower branch changes or is squash-merged, the branches above must move without losing or repeating commits. Published branches are not force-pushed without consent.

What exists:
- GitHub supports stacked PRs on its side since 6 October 2026, on every github.com plan ([changelog](https://github.blog/changelog/2026-10-06-stacked-pull-requests-generally-available/)). All branches must be in one repository ([reference](https://docs.github.com/en/pull-requests/reference/stacked-pull-requests)). This repo belongs to a personal account, and its [stacks endpoint](https://github.github.com/gh-stack/reference/rest-api/) answers.
- GitHub's `gh stack` extension stores a file in the shared git directory, locks it, and works across worktrees by rebasing in the worktree that has the branch ([CLI reference](https://github.github.com/gh-stack/reference/cli/)). It pushes with `--force-with-lease`.
- git-spice stores JSON in a git ref, `refs/spice/data` ([internals](https://abhinav.github.io/git-spice/guide/internals/)). It also uses the words base and restack ([concepts](https://abhinav.github.io/git-spice/guide/concepts/)).
- ghstack makes one PR per commit. Its base branches are never force-pushed; it adds merge commits instead ([README](https://github.com/ezyang/ghstack)).
- Both projects named spr also start from commits, not branches ([ejoffe](https://github.com/ejoffe/spr), [spacedentist](https://github.com/spacedentist/spr)).
- jj rebases everything above a changed commit by itself ([README](https://github.com/jj-vcs/jj)), but replaces git as the local tool.
- Graphite calls the same step [restack](https://graphite.com/docs/restack-branches) and is a hosted service with its own CLI.

## Options
1. **Wrap `gh stack`.** Least code. But it has no update by merge, its pushes would bypass our approval text, and every user needs one more extension.
2. **Small engine on plain git, PRs through `gh`.** We decide what is refused, shown and undone. We must maintain the restack.
3. **One PR per commit**, as in ghstack and spr. Easy to move, but agents make several commits per branch, and it needs an identifier in each commit message.

## Decision
Option 2. The branches and PRs are normal ones, so `gh stack link` and GitHub's website still work with them.

**Data.** One value per branch in the clone's git config: `branch.<name>.cz-stack = <base commit> <parent>`.
- All worktrees of a clone read the same config.
- `git branch -m` and `git branch -d` move and delete it with the branch.
- One value per branch, written at once, cannot be half updated. Two agents on different branches do not touch the same value.
- The base is always an ancestor of the branch, so git never cleans it up. If it is no longer an ancestor, the merge base is used.
- A new clone has no records. The base branches of the PRs hold the same chain, so `track --from-prs` rebuilds it.

A file in the repo would conflict in every branch. A ref with JSON survives a push, but then two agents write one object.

**Races.** One lock file in the shared git directory, held by the operating system, so a killed process cannot leave it locked. This needs `File::try_lock`, stable in Rust 1.89, so the minimum version rises from 1.85.

**Moving.** `git rebase --onto <parent> <base> <branch>`: only commits after the base move, which is also what GitHub does after a squash merge ([FAQ](https://github.github.com/gh-stack/faq/)). With `--merge`, the same three commits go to `git merge-recursive`, and the result is committed as a merge. Git's normal merge would choose an older base after a squash merge and conflict with the branch's own parent.

**Undo.** Each worktree keeps the state before its last restack in its own git directory, and `refs/worktree/` refs keep the old commits.

**Other worktrees.** Unlike `gh stack`, we never touch a branch that another worktree has checked out, even when it is clean: an agent may be about to write there.

**PRs.** `pr::publish` opens them and makes every push that replaces nothing, with the same checks and texts as `cz-rs pr`. It refuses to replace commits, so the stack does that itself, first and with its own approval.

**Replacing published commits.** One atomic push with `--force-with-lease=<branch>:<commit>` ([git push](https://git-scm.com/docs/git-push)) for every branch. Before that, a remote commit that the local branch never contained and whose change it does not have stops the push.

## Consequences
- The stack is not declared to GitHub until `queue add` needs it. Until then each PR is an ordinary PR.
- If someone links the PRs on GitHub, GitHub rebases the upper ones after a merge. `submit` recognises these as the same changes.
- Merge commits keep reviews stable but make the history of a branch longer. GitHub requires a linear history between the branches of a declared stack. We have not tested if a stack updated by merge is accepted there.
- `git merge-recursive` is old plumbing. It exists in git 2.39 and 2.53. When git 2.40 can be required, `git merge-tree --merge-base` replaces it.
