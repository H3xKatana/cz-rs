# 0008. Run the program only in a limited container during development

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

The guard parses text that an agent controls. During development, one long input used all memory and took the machine down.

## Decision

- `dev/cargo.sh` builds and tests in Docker with 4 GB of memory.
- `dev/run.sh` runs the built program with 1 GB, a 2 minute limit and no network.
- Both use no swap, no extra privileges and a process limit. The built programs stay in a Docker volume, so none of them can run on the host by accident.
- A new parsing path in the guard adds its repeated input to the test `r6_agent_hook_stays_small_on_long_commands`.

## Options rejected

- **Run on the host with `ulimit`.** Not recorded as considered.
- **Rely on care.** Rejected after the crash. The rule is written down for agents in `AGENTS.md`.

## Consequences

- Development needs Docker. Rust is not needed on the host.
- Exit code 137 is a finding about the program, not a reason to raise the limit.
- Interactive prompts are harder to try, because `dev/run.sh` gives no terminal.
- This protects contributors. It does not limit the program on a user's machine.

## Sources

- `AGENTS.md`, `dev/sandbox/docker.sh`, `dev/run.sh`
