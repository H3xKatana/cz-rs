# cz-rs: goal and capability map

**Goal:** agents' git and GitHub work is clean enough that nobody has to check it by hand.

**Users:** developers who run coding agents; the agents themselves. Public product; the maintainer is the first tester.

**Done when**
1. An agent that tries a raw `git commit`, `gh pr create` or `gh issue create` ends up with a compliant result through `cz-rs`, without human help beyond required approvals.
2. A person completes a commit from the prompts without reading documentation.
3. Every claim in the README has a script in the repo that reproduces it.

## Words used here

| Word | Meaning |
|---|---|
| Agent | A coding agent that runs shell commands, such as Claude Code or Codex |
| Person | Someone at a terminal or an agent's dialog. Only a person can approve |
| Guard | The check of an agent's shell command before it runs. It allows, refuses or asks |
| Hook | A program that git or an agent calls at a fixed moment. The guard is reached through one |
| Rule | A named check with a level: `block`, `warn` or `off` |
| Compliant | Breaks no rule at level `block`, and was approved where approval is needed |
| Approval | A person's yes to one exact command at one commit, usable once |
| Strict mode | Warnings block, and each commit by an agent needs approval |

## Capability map

A stage is an order of work, not a version. "Built" means that the code and its tests are on the main branch. The [changelog](../../CHANGELOG.md) says what is in a release.

| Module | Responsibility | Depends on | Stage |
|---|---|---|---|
| commit-core | Message rules, layered config, commit, retry, git passthrough | none | 1, built |
| guard | Agent hooks and git hooks, setup and removal | commit-core | 1, built |
| scan | Secrets, personal data and files that do not belong in a commit | commit-core | 2, built |
| leaks | Secrets in files and past commits, exceptions, gitleaks decisions. See [SPEC-leaks.md](SPEC-leaks.md) | scan, approval | 2, built |
| approval | A person approves push, merge, close, releases, and public text. Force-push stays refused | guard, scan | 2, built |
| identity | The right commit author for each owner or repo | commit-core | 2, built |
| github | PRs, issues, quality checks, `ship`, `watch`, safe network retries. See [SPEC-github.md](SPEC-github.md) | approval | 2, built |
| protect | Code owners, branch protection in `cz-rs.toml`, checked before a push and applied to the server. See [SPEC-protect.md](SPEC-protect.md) | approval, github | 2, built |
| hooks | Run the repo's linters, formatters and tests at git hooks, by hand and in CI. See [SPEC-hooks.md](SPEC-hooks.md) | commit-core, approval | 2, built |
| workspace | `start`, `sync`, `finish`, `trees`, `undo`. See [SPEC-flow.md](SPEC-flow.md) | commit-core | 3, built |
| stacks | Chains of small PRs, and GitHub's merge queue. See [SPEC-stacks.md](SPEC-stacks.md) | approval | 3 |
| routing | `split` proposes few commits for a messy tree, when asked. See [SPEC-flow.md](SPEC-flow.md) | commit-core | 4, built |
| release | Next version, changelog, tag, release. See [SPEC-release.md](SPEC-release.md) | approval, github | 2, built |
| upgrade | New releases of `cz-rs` itself: notice, upgrade, rollback. See [SPEC-upgrade.md](SPEC-upgrade.md) | approval | 2, built |
| evidence | Speed and token benchmarks. Limits in [SPEC-velocity.md](SPEC-velocity.md) | all | 4 |
| metrics | Usage counts on the user's machine, shared only on request. See [SPEC-telemetry.md](SPEC-telemetry.md) | commit-core, guard | 2 |

Approval and identity come first in stage 2: publishing without consent and committing as the wrong person cost users more than a badly formatted message.

Stage 1 is specified in [SPEC-stage-1.md](SPEC-stage-1.md). Its lint requirement (R10) became [SPEC-hooks.md](SPEC-hooks.md), and config approval (R11) moved to stage 2. Scanning, approval, identity and strict mode are specified in [SPEC-safety.md](SPEC-safety.md). Later stages get a spec before their first line of code.

## Not doing
- Detecting whether text was written by AI. Rules check facts, not style.
- An API key or a built-in model. The agent already writes the message.
- A plugin system. Custom rules will be scripts, when they are built.
- A security boundary. The guard stops mistakes, not a determined bypass.

The reasons behind these choices are in the [decision records](../adr/README.md).
