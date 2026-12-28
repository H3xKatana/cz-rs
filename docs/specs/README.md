# cz-rs: goal and capability map

**Goal:** agents' git and GitHub work is clean enough that nobody has to check it by hand.

**Users:** developers who run coding agents; the agents themselves. Public product; the maintainer is the first tester.

**Done when**
1. An agent that tries a raw `git commit`, `gh pr create` or `gh issue create` ends up with a compliant result through `cz-rs`, without human help beyond required approvals.
2. A person completes a commit from the prompts without reading documentation.
3. Every claim in the README has a script in the repo that reproduces it.

| Module | Responsibility | Depends on | Stage |
|---|---|---|---|
| commit-core | Message rules, layered config, commit, retry, git passthrough | none | 1, released |
| guard | Agent and `commit-msg` hooks, setup and removal | commit-core | 1, released |
| approval | A person approves push, merge, force-push, close, and public text | guard | 2 |
| identity | The right commit author for each owner or repo | commit-core | 2 |
| github | PRs, issues, quality checks, `ship`, `watch`, safe network retries | approval | 2 |
| lint | Run the repo's linters on staged files, as a warning first | commit-core | 2 |
| workspace | `start`, `sync`, `finish`, worktrees, cleanup, `undo` | commit-core | 3 |
| routing | Split a messy tree when asked. The default is few commits | commit-core | 4 |
| release | Next version, changelog, tag, release. See [SPEC-release.md](SPEC-release.md) | approval | 2 |
| evidence | Speed and token benchmarks | all | 4 |

Approval and identity come first in stage 2: publishing without consent and committing as the wrong person cost users more than a badly formatted message.

Stage 1 is specified in [SPEC-stage-1.md](SPEC-stage-1.md). Its lint (R10) and config approval (R11) requirements moved to stage 2. Later stages get a spec before their first line of code.

## Not doing
- Detecting whether text was written by AI. Rules check facts, not style.
- An API key or a built-in model. The agent already writes the message.
- A plugin system. Custom rules will be scripts.
- A security boundary. The guard stops mistakes, not a determined bypass.
