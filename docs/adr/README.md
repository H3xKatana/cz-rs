# Decision records

Each record holds one decision that is expensive to reverse. Read them before you propose to change one.

Records 0001 to 0012 were written after the code, from the code, the specs and the git history. Where a reason was never written down, the record says "not recorded".

| Number | Decision |
|---|---|
| [0001](0001-library-core-thin-cli.md) | Put the logic in a library and keep the command thin |
| [0002](0002-hooks-refuse-instead-of-rewriting.md) | Refuse a command and name the right one, do not rewrite it |
| [0003](0003-native-hooks-for-four-agents.md) | Support four agents through their own hooks |
| [0004](0004-run-git-as-a-program.md) | Run `git` and `gh` as programs, not through a library |
| [0005](0005-committed-config-wins.md) | Use the committed `cz-rs.toml`, and let nobody turn strict mode off from a repo |
| [0006](0006-single-use-approvals.md) | An approval covers one exact command at one commit, once |
| [0007](0007-findings-never-show-the-value.md) | A finding names the place and the kind, never the value |
| [0008](0008-docker-sandbox-for-development.md) | Run the program only in a limited container during development |
| [0009](0009-binaries-on-github-releases.md) | Ship built programs on GitHub releases, not on crates.io |
| [0010](0010-no-built-in-model.md) | No built-in model and no API key |
| [0011](0011-guardrail-not-security-boundary.md) | The guard prevents mistakes, it is not a security boundary |
| [0012](0012-unknown-commands-go-to-git.md) | Hand every unknown command to git |
| [0030](0030-agent-integrations.md) | Native hooks for Claude Code and Codex, TypeScript plugins for opencode and pi |
| [0031](0031-usage-metrics.md) | Count usage on the user's machine, share only on request |
| [0032](0032-remote-hosts.md) | Keep what is special about a remote host behind one trait |
| [0033](0033-secret-scanning.md) | Scan for secrets with our own rules, and keep the decisions made for gitleaks |
| [0034](0034-hook-runner.md) | Run jobs in a copy when unstaged work is in the way |
| [0035](0035-branch-protection-as-code.md) | Keep branch protection in `cz-rs.toml` and only ever add to the server |
| [0036](0036-upgrades.md) | Upgrade from GitHub releases with `curl` and `tar`, automatically only on request |
| [0037](0037-one-approval-for-a-listed-set.md) | One approval can cover a set of actions that is listed in full |
| [0039](0039-let-a-checked-git-commit-run.md) | Let a plain `git commit` run when the git hooks check it |

## Add a record

1. Copy the headings of an existing record: Context, Decision, Options rejected, Consequences, Sources.
2. Take the next free number.
3. Set the status to `proposed`, `accepted`, or `superseded by <number>`.
4. Add a row to the table.

Never rewrite an accepted record to say something else. Write a new one that replaces it.
