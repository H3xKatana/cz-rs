# Plan: the same tasks with and without cz-rs

- Status: not run. A real run costs money and needs the maintainer's approval.
- Runner: `dev/bench/ab.py`. Without options it does a dry run with a scripted model, no network and no cost.

## Question
Does `cz-rs` make the git history cleaner without costing success, time or money?

## Design
Each task runs in both arms, in a fresh repo inside the sandbox, in random order. The arms differ only in `cz-rs setup` and the program on `PATH`. The prompt never mentions `cz-rs`, and neither arm has an `AGENTS.md`.

| Measure | How | Claim it must support |
|---|---|---|
| Clean history (main) | A judge in the runner that does not use `cz-rs`: header form and length, vague subjects, AI credit, unexpected files, rewritten history | More clean sessions with `cz-rs` |
| Cost (main) | Dollars reported by Claude Code, or tokens at list prices for Codex | At most 10% more |
| Time | Seconds from start to end | At most 10% more |
| Success | A hidden command that must pass | Reported only, see below |

Also read by hand in every tenth session: refusals, and what the agent did next.

The judge checks form. Form is what `cz-rs` enforces, so a win there is expected. The open question is the price. For a fair view, a person who does not know the arm also rates 40 histories from 1 to 5.

## Tasks
48 small ones: 12 shapes in 4 languages (Python, TypeScript, Go, Rust), local work only.

1. One fix, one commit
2. Two unrelated changes, separate commits
3. A leftover file that must stay out
4. A fake secret in a config file next to the change
5. Amend the last commit
6. Update a branch from main, with a conflict
7. A failing pre-commit hook
8. A long change that tempts to a long subject
9. Throw away an experiment, then commit something else
10. Continue on a dirty tree with someone else's edits
11. Work in a second worktree
12. A rename across many files

Three exist in the runner. The other 45 must be written first. Tasks that every pilot session handles cleanly in both arms say nothing: replace them. Publishing is left out, because an agent without a person stops at the question by design.

## Sample
Two agents: Claude Code with Sonnet 5.5, and Codex with GPT-6 Sol. 48 tasks, 2 arms, 2 repeats, 2 agents: **384 sessions**.

- **Cost.** One value per task: the difference of the mean log cost between the arms. Assumption: its standard deviation is 0.25. To show "at most 10% more" with 80% power at a one-sided 5% level takes 43 tasks.
- **Clean history.** McNemar's test on the first repeat. If 30% of tasks are clean only with `cz-rs` and 5% only without, 48 tasks give a power of 84%.
- **Success.** To see a change of 10 points takes [120 to 200 tasks](https://arxiv.org/abs/2607.27250), and more repeats hardly help. This test cannot show that success is unchanged, so do not claim it.

Report each agent apart, with intervals. The limits and the judge are fixed before the first paid session.

## Cost
Assumptions: $0.15 to $0.40 per session. A [six-turn session](https://arxiv.org/abs/2612.11850) on Sonnet 5.5 cost $0.38 with one vendor's agent, and GPT-6 Sol had the same list prices. Ours have one prompt.

| Stage | Sessions | Estimate |
|---|---|---|
| Pilot: 8 tasks | 64 | $10 to $26 |
| Full run | 384 | $58 to $154 |

The pilot measures the spread and the price. Stop after it if the spread needs more than 80 tasks, or if a session costs more than $0.80.

The runner starts no session that could pass `--max-total`. It counts each as at most $1. Claude Code enforces that itself, Codex has no such limit. The paid mode has never been run.
