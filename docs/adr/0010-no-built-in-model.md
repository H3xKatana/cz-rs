# 0010. No built-in model and no API key

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

A commit tool can send the diff to a model and let it write the message. The users of this tool already run an agent that made the change.

## Decision

`cz-rs` never calls a model. The agent, or the person, writes the message. `cz-rs` checks it.

## Options rejected

- **Generate messages with a configured model.** Rejected: the agent already writes the message.
- **Detect text written by AI.** Rejected: rules check facts, not style.

## Consequences

- No key to store, no cost per commit, and no source code sent anywhere by `cz-rs`.
- Checks give the same answer each time, so they can block a commit.
- A subject that passes the rules can still be a poor one. `vague-subject` catches only subjects made of filler words.

## Sources

- [Goal and capability map](../specs/README.md), section Not doing
