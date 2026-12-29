# Examples

Ready-made files for common situations. Each one sets only what differs from the [defaults](../configuration.md#defaults), except the [full file](full/cz-rs.toml), which shows every setting.

| You are | Copy this | What it does |
|---|---|---|
| Alone, with coding agents | [solo/cz-rs.toml](solo/cz-rs.toml) | Protects `main` from force-push and deletion, blocks personal data, gives each worktree your `.env` and `node_modules` |
| A JavaScript or TypeScript team | [javascript/cz-rs.toml](javascript/cz-rs.toml) | Formats, lints and checks types at a commit, tests before a push |
| A Rust project | [rust/cz-rs.toml](rust/cz-rs.toml) | Formats at a commit, runs clippy and the tests before a push |
| A team with code owners | [team/cz-rs.toml](team/cz-rs.toml), [CODEOWNERS](team/.github/CODEOWNERS) | `main` changes only through a reviewed pull request, and warnings block |
| An open source maintainer | [open-source/cz-rs.toml](open-source/cz-rs.toml) | Strict mode: a person agrees to each commit by an agent, and AI credit lines stay |
| A team with several projects in one repo | [monorepo/cz-rs.toml](monorepo/cz-rs.toml) | One scope for each folder, and jobs only for the folders that changed |
| Coming from lefthook | [lefthook.yml](from-lefthook/lefthook.yml), [cz-rs.toml](from-lefthook/cz-rs.toml) | The same jobs before and after `cz-rs import` |
| Checking pull requests on GitHub | [github-actions/cz-rs.yml](github-actions/cz-rs.yml) | One step: looks for secrets in each commit, checks the title and runs your jobs |
| Looking for a setting | [full/cz-rs.toml](full/cz-rs.toml) | Every setting with its default, the other values and an example. Copy the parts you need |
| Telling agents how to work | [agents/AGENTS.md](agents/AGENTS.md) | A short section for your `AGENTS.md` or `CLAUDE.md` |
| Running several subagents | [agents/AGENTS-subagents.md](agents/AGENTS-subagents.md) | Goes below the section above: who commits, who publishes |

## Use a configuration

1. Copy the file to the top of your repo as `cz-rs.toml` and change the names in it.
2. Commit it. An uncommitted `cz-rs.toml` does nothing.
3. Run `cz-rs setup` in each clone. It installs the git hooks and connects your agents.
4. If the file has jobs, run `cz-rs approve` yourself, because an agent cannot. Commits stop until a person has accepted them.
5. Run `cz-rs doctor`. It prints one `ok` line, or each problem with its fix.

`cz-rs check` reports a misspelled key. [Configuration](../configuration.md) and [jobs](../jobs.md) explain every key.

## Agent instructions

Claude Code, Codex, opencode and pi work without them, because the hook tells the agent what to do when it refuses. The section adds what a refusal cannot say in time: one folder for each task, one idea in each commit, and how to wait for a person. Keep it short, because an agent reads it in every session.

The subagent section matters most with opencode and pi. There `cz-rs` [cannot tell a subagent from the main agent](../rules.md#subagent-publish), so only the text keeps a subagent from publishing.
