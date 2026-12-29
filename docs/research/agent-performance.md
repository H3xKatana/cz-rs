# What helps coding agents, and what it means for cz-rs

Read on 2026-12-28. Most are preprints. The limits that follow are in [SPEC-velocity](../specs/SPEC-velocity.md).

## Known

| Finding | Evidence | For cz-rs |
|---|---|---|
| A rule works best at the moment it applies | gpt-oss-120b broke rules in 38% of 118 runs with them in `AGENTS.md`, in 1.7% of 180 runs with them right before the task ([source](https://arxiv.org/abs/2612.09551)) | Supports the guard |
| The next step must be one the agent can take | Five OpenAI models, 15,120 trials. A step they could not take cut recovery from 82% to 45%. Naming the call to repeat raised it from 6% to 88%. For mistakes in the agent's own call, wording did not matter ([source](https://arxiv.org/abs/2609.35381)) | Supports commands in refusals. Argues against "ask the user" for local work |
| Early, specific feedback helps | Rejecting edits with syntax errors: 18% of 300 tasks solved, 15% without. After one failed edit, the chance of a good one fell from 90.5% to 57.2% (GPT-4 Turbo) ([source](https://arxiv.org/abs/2405.15793)) | Supports checks before the commit, and at most one refusal |
| People stop reading questions | Claude Code users accept 93% ([source](https://www.anthropic.com/research/claude-code-auto-mode)) | Argues against questions that are not about publishing |
| Extra calls can cost more than extra characters | One vendor's agent, Opus 5.5 and Sonnet 5.5, 2 to 3 sessions per cell. A character of tool output costs 0.39 to 0.49 tokens, read again on each call. Cutting grep output by 28% led to more calls and 17% more cost ([source](https://arxiv.org/abs/2612.11850)) | Supports one-line success. Argues against refusals too short to act on |

## Pull requests: correlation only

Five agents, public repos with over 100 or 500 stars, 2025. Few PRs are from Claude Code.

- Of 33,596 PRs, 71% were merged. Each failed CI check went with 15% lower odds. Of 600 rejected ones, 38% got no review, 23% were duplicates, 17% failed CI. Size had a small effect ([source](https://arxiv.org/abs/2601.15195)). Supports the duplicate search, `watch`, `ship` and the size limit.
- Of 353 rejected PRs, 36% were agent failures, 31% came from workflow, 33% gave no reason ([source](https://arxiv.org/abs/2605.22534)). A tool can reach part of that 31%.
- PRs whose text did not match the code were accepted in 28% of cases, others in 80% (23,247 PRs) ([source](https://arxiv.org/abs/2601.04886)). Supports `--tested`.
- 6,774 merged agent PRs needed a fix at 1.62 times the odds of human ones. Ten times the commits went with 6.1 times the odds ([source](https://arxiv.org/abs/2609.26847)). Supports small PRs. It does not show that fewer commits prevent bugs.
- 28% of 107,000 agent PRs had a merge conflict ([source](https://arxiv.org/abs/2604.03551)). Supports short-lived branches.

## Contested: context files

| Study | Agents and size | Result |
|---|---|---|
| [2602.11988](https://arxiv.org/abs/2602.11988) | Sonnet 4.5, GPT-5.2, GPT-5.1 mini, Qwen3-30B. 438 tasks | No significant change in success. Generated files cost 20 to 23% more, human ones up to 19% |
| [2607.27250](https://arxiv.org/abs/2607.27250) | Sonnet 4.6, GPT-5.5. 17 tasks, 288 runs | No change in success, but too small to detect 10 points |
| [2601.20404](https://arxiv.org/abs/2601.20404) | GPT-5.2-Codex. 124 small PRs | 29% less median time, 17% fewer output tokens. Correctness not measured |
| [2606.20512](https://arxiv.org/abs/2606.20512) | Qwen3.5-35B. 500 tasks, four runs | 25.5% solved without a file, 28.3% with a plain one, 33.0% with a tuned one |
| [2604.11088](https://arxiv.org/abs/2604.11088) | Opus 4.6. 58 tasks | Any file added 7 to 14 points, even random rules. "Do not" rules helped, "do" rules hurt. Weak statistics |

Why they conflict, in our reading:

- **Measure:** time, dollars and solved tasks are different things.
- **Model:** the clearest gain is from a small model that often produced no usable patch.
- **Content:** a generated overview repeats what the agent finds. A tuned file holds what earlier attempts got wrong.
- **Tasks:** most are always or never solved. Which ones can show an effect depends on the agent.

2602.11988 also found that agents follow these files, and that overviews do not help them reach the right file sooner. So a file should hold commands, limits and facts that the code does not show.

**For cz-rs:** add no text to an agent's context when nothing is wrong.

## Also contested

- **Explaining a refusal:** agents complied with 98% of the blocks that gave a reason and 31% without one (114 bad traces, Codex SDK, judged by a model) ([source](https://arxiv.org/abs/2606.25189)). Qwen models of 0.8B to 27B recovered from only 9% and 5.5% ([source](https://arxiv.org/abs/2611.02332)).
- **Parallel agents:** 1 to 5 points more tests passed, at up to 3.8 times the cost (mostly GPT-5.6 to 6.1) ([source](https://arxiv.org/abs/2611.33893)).

## Unknown

We found no study of whether clean git history helps an agent, whether worktrees beat clones, or what a commit guard does to success and cost. The [A/B plan](ab-test.md) would.

## What the evidence speaks against in cz-rs

1. **Refusing `git commit` when its message is already good.** The git hooks apply the same rules, so the refusal costs a call. [ADR 0002](../adr/0002-hooks-refuse-instead-of-rewriting.md) does not weigh this.
2. **A question for each commit** while `cz-rs.toml` has an edit, and in strict mode. Both concern local work.
3. **Two questions for one PR:** `git push`, then `cz-rs pr`.
4. **`cz-rs brief` as a token saver.** Cut output can cause more calls. Measure whole sessions first.
5. **The task-to-file map in our `AGENTS.md`**, a kind of overview.
