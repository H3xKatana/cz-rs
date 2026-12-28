# Spec: usage counts

## Objective
`cz-rs stats` answers two questions on the user's own machine: does this tool help me, and which rule gets in the way. Users can choose to share a coarse copy with the project. The reasons are in [ADR 0031](../adr/0031-usage-metrics.md), the user guide is [Usage counts](../telemetry.md).

Each test in `crates/cz-rs/tests/telemetry.rs`, and in `metrics.rs`, starts with the number of its requirement.

## What is kept
- **U1** Names, paths, messages, code, branches, remotes, authors, emails, command lines, secret values and machine ids are never stored or sent.
- **U2** Sharing is off by default. Only a person at a terminal, or the user's own settings file, turns it on. Without a terminal the command refuses and asks nothing. The guard refuses it to agents.
- **U3** Only labels written in the program can be counted. The type has no field for text, so there is no filter that could miss something. A foreign file in the folder is never read. Every label is in the user guide.
- **U4** These are counted: commands; who started them; commits at the first try and after a refusal; refusals and warnings by rule; answers of the agent hook; its time in five steps; answers to `cz-rs approve`. A rule counts once per run, however many findings it has. Git hooks inside `cz-rs commit` are not counted again.
- **U5** The last 13 weeks are kept, as one number per label and week. A label stops at 100,000 a week.

## Who decides
- **U6** `DO_NOT_TRACK` and CI switch off counting and sharing, whatever the settings say. `0`, `false` and an empty value do not count as set.
- **U7** A repo cannot turn on counting or sharing. The settings are not part of `cz.toml`.

## Limits
- **U8** Many processes can count at the same time, also from several worktrees, without losing an event.
- **U9** Shared numbers are rounded down to 5, 10, 20, 50, 100 and so on. Numbers below 5 are left out.
- **U10** Counting never changes the output or exit code of a command, and never waits. A read-only, full or missing home folder means that nothing is counted. A missing home folder is not created.
- **U11** Only `cz-rs stats share send` uses the network. It posts exactly the text that `cz-rs stats share` shows, for the last full week, once, to the address the user set. There is no built-in address. It accepts `https`, or `http` on the same machine, follows no redirect and gives up after five seconds.
- **U12** One command turns counting off, one deletes everything, one exports it. `cz-rs setup` says that usage is counted and how to stop it.
- **U13** Counting adds less than 0.1 ms to the median time of `agent-hook`.

## Not covered
- A server, and automatic sending. Both wait for the maintainer to choose where shared counts go.
- Answers given in an agent's own dialog. The hook does not see them, so `asked` can be higher than the answers counted.
- Agents that may not write to the home folder. Their events are missing from the counts.
- On Windows without a `HOME` variable, nothing is counted. The user's own `config.toml` has the same limit.
