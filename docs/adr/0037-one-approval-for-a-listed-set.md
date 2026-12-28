# 0037. One approval can cover a set of actions that is listed in full

- Status: proposed
- Changes [ADR 0006](0006-single-use-approvals.md): there is no longer only one request at a time. The rest of it stands.

## Context

Related actions, such as a push and two comments, each asked their own question. A person who gets many questions stops reading them, and then the question protects nothing. A general "yes" for a kind of action or a session is no answer: it covers actions nobody saw.

A command line with several actions had the opposite problem. The question named only the first one, and a push hid that the commit before it changed the rules.

## Decision

- Requests made at the same commit, on the same branch, within ten minutes, wait together. `cz-rs approve` shows each one in full, and one answer covers them all.
- Each is still bound to its exact command, folder, branch and commit, works once, and expires after ten minutes.
- A set holds at most five requests. A sixth drops the oldest.
- A request with the same first line and folder takes the place of the earlier one, so a corrected text is not listed twice.
- The answer closes the set. The next request drops approvals that were not used.
- A command line asks once and the question names every action in it.
- `git push` in one line with `cz-rs pr` or `cz-rs ship` is refused, because those push too and show more. This holds only while approval is on.

## Options rejected

- **Approve a kind of action, or everything for some minutes.** The person would agree to text they never saw.
- **A command that declares a plan.** It is a second way to say what the requests already say, and an agent has to learn it.
- **Choose single items in the list.** No first use for it is known. Saying no and asking again does the same.
- **Let approvals of an old set live on beside new requests.** The person would no longer know what is open.
- **Guess in Claude Code that two dialogs belong together.** Its dialog shows one command. Only a chain or `cz-rs pr` saves a question there.

## Consequences

| Sequence | Questions before | After |
|---|---|---|
| Commit and push in one line | 1, the commit was not named | 1, both named |
| `git push && cz-rs pr` | 2 | 1, after one refusal |
| `git push`, then `cz-rs pr`, as two commands | 2 | 2. `cz-rs pr` alone asks 1 |
| Three comments, agent without a dialog | 3 | 1, when it tries all three first |
| `cz-rs pr` and `cz-rs issue`, any agent | 2 | 1, when it tries both first |
| Three comments as three commands in Claude Code | 3 | 3. In one line: 1 |

- One careless yes now covers up to five actions instead of one. The limit and the full text are what keeps this acceptable.
- `CZ_APPROVAL` is read and written under a file lock. It is still a plain file that a program can forge.

## Sources

- `crates/cz-core/src/approve.rs`, `crates/cz-core/src/hooks.rs`
- `crates/cz-rs/tests/friction.rs`
