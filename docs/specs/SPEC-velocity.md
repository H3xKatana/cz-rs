# Spec: cz-rs never slows an agent down

## Objective
An agent with `cz-rs` works as fast and as well as one without it, and its git work is cleaner. The limits below make the first half testable. The evidence is in [agent-performance.md](../research/agent-performance.md).

"Good work" is a command that breaks no rule. "Target" is what we aim for in a release build. "Test" is what fails the build: it is looser, because tests run a debug build on busy machines.

## Limits

| # | Limit | Target | Test | Why this number |
|---|---|---|---|---|
| **V1** | Time added to an allowed command | 10 ms | 250 ms | An agent makes 49 to 72 model calls in a [twelve-turn session](https://arxiv.org/abs/2612.11850). At 10 ms each that is under a second |
| **V2** | Time added to a commit, both git hooks included | 100 ms | 2 s | Below what a person notices, and far below one model call |
| **V3** | Characters in a refusal | 200 | 200 | R4 in [SPEC-stage-1](SPEC-stage-1.md), about 100 tokens. If the working command does not fit, raise the limit, do not cut the command: a second try costs more |
| **V4** | Characters on success | one line, 120 plus the header | same | R4 |
| **V5** | Characters in one piece of good work, refusals included | 400 | 1,000 | 1,000 characters are at most 500 tokens, 3% of the 16,100 that Claude Code [sends first](https://arxiv.org/abs/2612.11850) |
| **V6** | Refusals before a correct commit | 0 for good work, 1 otherwise | same | After one failed edit, the chance of a good one [fell from 90.5% to 57.2%](https://arxiv.org/abs/2405.15793) |
| **V7** | Questions in one piece of work | 1 | 1 | People [accept 93%](https://www.anthropic.com/research/claude-code-auto-mode), so each extra question makes the others worth less |
| **V8** | Questions about work that stays on this machine, in normal mode | 0 | 0 | Git can undo it. One exception: a commit while `cz.toml` differs from `HEAD`, because an agent must not loosen its own rules |

Rules without a number:

- **V9** A refusal names a command that works once its `<...>` parts are filled in, or the part of the agent's own command to remove. It asks for a person only where a person must decide.
- **V10** When nothing is wrong, the hook prints nothing. `cz-rs` adds no text at the start of a session.
- **V11** When `cz-rs` is missing, crashes or hangs, other work goes on. See below.
- **V12** A person can pause the guard for a limited time with one command, and an agent cannot. The pause ends by itself, `cz-rs doctor` shows it, and approval for publishing stays on.

## When the program fails

| Failure | What goes on | What is lost |
|---|---|---|
| Missing, or crashes | Every command except commits | The guard: `reset --hard` and force-push pass, and nobody is asked before a push. The git hooks fail, so git makes no commit until `cz-rs` is back or `setup --undo` ran |
| Hangs | Should be: the agent waits at most 5 seconds, then goes on | The guard for that command |
| The configuration is broken | Everything that needs no rules, such as `ls` or `git status` | Commits and publishing, until the named file is fixed |

This fits [ADR 0011](../adr/0011-guardrail-not-security-boundary.md): the guard prevents mistakes. What must never happen belongs on the server.

## Not met today

| Limit | What happens | Where |
|---|---|---|
| V6 | `git commit -m "fix: ..."` is refused even when its message passes every rule. The git hooks would check it anyway | `inspect_git` in `guard.rs` |
| V7 | `git push`, then `cz-rs pr`: two questions for one PR | `inspect_git` in `guard.rs`, `require` in `approve.rs` |
| V7 | Each commit asks while `cz.toml` has an uncommitted edit, also when the commit leaves it out | `agent_event` in `hooks.rs` |
| V9 | After an amend or a rebase of published work, the refusal of a force-push has no command that works | `inspect_git` in `guard.rs` |
| V11 | No hook has a time limit. Claude Code waits [600 seconds](https://code.claude.com/docs/en/hooks) by default. The opencode and pi plugins wait without end | `edit_settings` in `setup.rs`, `plugins/` |
| V12 | Not built. `setup --undo` is the only way, and nothing turns it on again | none |

## Tests
`crates/cz-rs/tests/velocity.rs` replays invented sessions (ordinary, messy and bad work) through the real program against a local remote and a fake `gh`. It counts refusals, questions and characters, and runs the command that each refusal names. Violations known today are listed in `OPEN` there: a new one fails the build, and a fixed one is reported. `just velocity` prints the report for a release build.

The corpus shows what the program does. It cannot show what a model does with it. That needs the [A/B test](../research/ab-test.md).

A new refusal, question or message adds a session to the corpus.
