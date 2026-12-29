# 0001. Put the logic in a library and keep the command thin

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

The same rules must apply when a person types a command, when an agent's hook asks, and when git runs a hook. Other front ends, such as an editor plugin, may follow.

## Decision

`cz-core` holds the rules, the guard, scanning, hooks and setup. It has no terminal code: it returns values and never prints or prompts. `cz-rs` parses options, asks questions, prints results and picks the exit code.

## Options rejected

- **One crate with everything.** Reason not recorded. It would tie every other front end to the command line program.
- **A long-running service.** Not recorded as considered.

## Consequences

- An editor or agent plugin written in Rust can call `cz-core`. Plugins in other languages call `cz-rs agent-hook`.
- `cz-core` has a public interface, so a change to it can break other programs.
- `cz-core` still starts `git` and reads files. "No terminal code" does not mean "no side effects".

## Sources

- [SPEC-stage-1.md](../specs/SPEC-stage-1.md), section Structure
- `crates/cz-core/src/lib.rs`, `crates/cz-rs/src/lib.rs`
