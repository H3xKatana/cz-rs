# Usage counts

`cz-rs` counts how often its commands run and its rules act. The counts stay on your machine. They answer two questions: does this tool help me, and which rule gets in the way.

Sharing them is off. There is no address in the program, so nothing can be sent until you give one.

```console
$ cz-rs stats
since 2026-12-28, on this machine only. Sharing: off
commits: 3, 2 at the first try, 1 after a refusal
refused by: raw-commit 2, unknown-type 1
agent commands: 14, 2 refused, 1 asked
hook time: under 50 ms for 100%
approvals: granted 1
```

| To | Run |
|---|---|
| See the counts | `cz-rs stats` |
| Export the exact counts | `cz-rs stats --json` |
| Turn counting off | `cz-rs stats off` |
| Delete every count | `cz-rs stats reset` |
| See what would be shared | `cz-rs stats share` |

`DO_NOT_TRACK=1` also turns off counting and sharing. In CI both are always off.

## What is counted

Only the labels in this table. Each one has a number per week, and nothing else.

| Group | Labels |
|---|---|
| `command` | `commit`, `check`, `setup`, `approve`, `doctor`, `pr`, `issue`, `watch`, `ship`, `brief`, `stack`, `queue`, `upgrade`, `scan`, `pause`, `run`, `import`, `owners`, `protect`, `start`, `sync`, `finish`, `trees`, `undo`, `split`, `changelog`, `release`, `pre-commit`, `commit-msg`, `pre-push`, `git` (anything handed to git, without saying which command) |
| `caller` | `claude`, `codex`, `opencode`, `pi`, `other-agent`, `no-agent` |
| `commit` | `first-time`, `after-retry` (a commit failed in the same worktree within the hour before). A plain `git commit` counts once its `commit-msg` hook accepts it, and so does a merge |
| `refused`, `warned` | Content and message rules: `message-form` (the header is not `type(scope): subject`), `empty-subject`, `header-length`, `unknown-type`, `unknown-scope`, `vague-subject`, `trailing-period`, `secret`, `personal-data`, `risky-file`, `junk-file`, `large-file`, `ignored-file`, `wrong-author`, `branch-name`, `scanner-mark` (a new mark or a changed gitleaks file that silences the scanner), `not-scanned` (something the scanner did not read or apply) |
| `refused`, `warned` | Pushes: `protected-branch`, `code-owner` |
| `refused` | Refused agent commands: `raw-commit` (a plain `git commit` whose message has to change, or where the hooks may not run), `raw-pr`, `raw-issue`, `skipped-hooks`, `force-push`, `reset-hard`, `clean-force`, `worktree-remove`, `branch-delete`, `stash-drop`, `jobs-trust` (`cz-rs run --trust`), `needs-person` (also anything else that waits for approval), `subagent-publish`, `double-push` (a push next to `cz-rs pr`), `too-nested`, `hook-failed` (the agent hook crashed or took too long) |
| `refused`, `warned` | Pull requests and issues: `pr-text` and `issue-text` (a title or description that lacks something), `uncommitted-changes` |
| `refused` | `nothing-staged`, `git-refused` (git or a hook stopped `cz-rs commit`), `job-failed` (a [job](jobs.md) or lefthook stopped another commit or a push), `other` (any other error) |
| `hook` | Answers to agents: `allowed`, `asked`, `refused` |
| `hook-time` | `under-10ms`, `under-50ms`, `under-200ms`, `under-1s`, `over-1s` |
| `approval` | `granted`, `declined`, at a question from `cz-rs`. Answers in an agent's own dialog are not visible to `cz-rs` |

[Rules](rules.md) explains the refusals. A rule counts once per run, also when it finds twenty things.

**Never counted or stored:** commit messages, code, file names, paths, branches, repo names, remotes, your name or email, command lines, secret values, IP addresses, or an id for you or your machine. The code that counts accepts only the labels above, so there is no place to put anything else.

## Where it is

| File | Content |
|---|---|
| `~/.local/state/cz-rs/metrics/<Monday>/<group>.<label>` | One dot for each event. `XDG_STATE_HOME` moves it |
| `~/.config/cz-rs/metrics.toml` | Your choices. It exists after you change one. `XDG_CONFIG_HOME` moves it |
| `CZ_REFUSED` in the repo's git folder | An empty file after a failed commit, to recognise the retry |

Weeks start on Monday, in UTC. Counts older than 13 weeks are deleted. Your file system also keeps the time of the last event of each label.

When the home folder cannot be written, for example in an agent's sandbox, `cz-rs` works as usual and counts nothing.

```toml
# ~/.config/cz-rs/metrics.toml, with the defaults
record = true
share = false
address = ""
```

A repo cannot change these settings. A mistake in the file turns counting and sharing off, and `cz-rs stats` names the mistake.

## Sharing

The project has no server for this yet. You can send the counts to an address of your own:

1. `cz-rs stats share on https://stats.example.com/cz-rs` shows the data, asks you, and saves the choice. It needs a terminal, and agents may not run it.
2. `cz-rs stats share send` sends the last full week, once. No other command sends counts.
3. `cz-rs stats share off` stops it.

This is a complete payload. `cz-rs stats share` prints yours, byte for byte as it would be sent.

```json
{
  "schema": 1,
  "week": "2026-12-21",
  "version": "0.1.0",
  "os": "linux",
  "counts": {
    "caller": {
      "claude": 200,
      "no-agent": 10
    },
    "command": {
      "commit": 20
    },
    "commit": {
      "after-retry": 5,
      "first-time": 10
    },
    "hook": {
      "allowed": 200,
      "refused": 5
    },
    "hook-time": {
      "under-10ms": 200
    },
    "refused": {
      "raw-commit": 5
    }
  }
}
```

| Field | Meaning |
|---|---|
| `schema` | Version of this format |
| `week` | Monday of the week |
| `version` | Version of `cz-rs` that sends |
| `os` | `linux`, `macos`, `windows` or `other` |
| `counts` | Rounded down to 5, 10, 20, 50, 100, 200 and so on. Smaller numbers are left out |

The request carries no cookie, login or id. The server that receives it sees your IP address, as with any request. Nothing in the data links two weeks to each other, but a server that keeps addresses could.
