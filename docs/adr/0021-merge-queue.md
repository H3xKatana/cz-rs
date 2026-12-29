# 0021. Use GitHub's merge queue, and land one tested PR at a time without it

- Status: accepted
- Recorded: 2026-12-28

## Context
Two PRs can pass their checks alone and break the trunk together. A merge queue tests each change on top of what lands before it.

What exists:
- GitHub's queue is available for public repos owned by an organisation, and for private repos of organisations on Enterprise Cloud ([source of the docs notice](https://github.com/github/docs/blob/main/data/reusables/gated-features/merge-queue.md)). **This repo belongs to a personal account, so it cannot use it.** The API confirms it: `isInOrganization` is false and `mergeQueue` is empty.
- An admin turns it on in the branch rules. Workflows need the `merge_group` event. A PR leaves the queue after a failed check, a timeout, a request, or a conflict with branch protection ([docs](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)).
- A stack enters the queue together. If one PR is ejected, those above it are too ([docs](https://docs.github.com/en/pull-requests/reference/stacked-pull-requests)). Users have reported stacks of which only the lowest PR landed ([discussion](https://github.com/github/gh-stack/discussions/212)).
- Stacked PRs can only be merged with the asynchronous merge API, which also adds to the queue ([reference](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request-asynchronously)). `gh pr merge` can queue a single PR ([manual](https://cli.github.com/manual/gh_pr_merge)). GraphQL has the position, the state, `dequeuePullRequest` and the removal event with its reason ([reference](https://docs.github.com/en/graphql/reference/objects#mergequeueentry)).
- bors-ng tests a batch on a staging branch, then moves the trunk to exactly that commit, and splits a failed batch. It is deprecated ([README](https://github.com/bors-ng/bors-ng)).
- [Mergify](https://docs.mergify.com/merge-queue/lifecycle/) and [Graphite](https://graphite.com/docs/graphite-merge-queue) are hosted queues with write access to the repo.

## Options
1. **GitHub's queue only.** Nothing to run ourselves, but nothing for personal repos.
2. **GitHub's queue, and a strict `stack land` without it.** `land` accepts a PR only if it contains the newest trunk and its checks passed on that exact commit. This is a queue of one, without a process.
3. **Our own queue**, like bors: a staging branch, a list shared by all clones, and a process that merges. It could batch. It needs a server or a machine that stays on, standing write access to the trunk, and merges without a person agreeing to each one.

## Decision
Option 2. Option 3 breaks our approval rule, and it would be a service, not a tool.

`queue add` uses the merge API for one PR or a whole stack, with the approved commit. It declares the stack to GitHub first, because GitHub queues several PRs only then. `stack land` uses the same API and lets GitHub decide: if the trunk has a queue, the PR is queued.

## Consequences
- Without GitHub's queue, each landing costs one run of the checks, and the PRs above wait. When many agents land at once, those who come second must update and test again. For one maintainer who approves each merge, the person is slower than the checks.
- `land` compares with the trunk just before the merge. A merge by someone else in that moment is not noticed. Turn on "Require branches to be up to date before merging" and GitHub refuses it.
- GitHub only reports the reason of the last removal, in its own words. We add the names of the failed checks.
- The queue commands were tested against a fake `gh`. The queries for reading were also run against GitHub. The calls that write were compared with GitHub's published API description, not sent.
