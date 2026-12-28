# Rules for agents working on cz-rs

- Build and test with `dev/cargo.sh`. Run the built program only with `dev/run.sh <command>`, never on the host: one long input once used all memory and took the machine down. This also covers scripts that call `cz-rs`, and copies of this repo.
- Do not raise the limits in `dev/` or copy a binary out of the sandbox to get around them. Exit code 137 or a failed allocation is a finding: report the input.
- Stress sizes grow step by step (1,000, 2,000, 4,000). If memory or time grows faster than the input, stop there and report it.
- A new parsing path in the guard adds its repeated input to `r6_agent_hook_stays_small_on_long_commands`.
- Put these rules in the brief of every reviewer or subagent.
