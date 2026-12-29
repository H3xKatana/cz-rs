# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.2.1] - 2026-12-29

### Added

- A prompt to paste, with which your agent looks at the project, proposes settings, tries them in a copy and explains them before it sets anything up

### Changed

- Commits and the agent hook ask git fewer questions. `cz-rs commit` with hooks starts 44 git processes instead of 52, and the check before an agent's commit takes about half the time

## [0.2.0] - 2026-12-29

The first public release. "Changed" and "Fixed" compare it with 0.1.0, which was never released and could only be built from source.

### Added

- `cz-rs commit` asks people for type, scope, subject and reason, and takes options from agents. After a refusal, `--retry` needs only the corrected part
- Commit rules for the message, the author and the content, each set to `block`, `warn` or `off`
- A scanner for secrets in commits, pushes, files and past commits, with `cz-rs scan`. It reads the decisions in `.gitleaks.toml` and `.gitleaksignore`
- Hooks for Claude Code, Codex, opencode 2 and pi with `cz-rs setup`, and for all your repos with `--global`. `--undo` removes them
- An agent guard that refuses force-push, skipped hooks and commands that delete work, and says what to do instead
- A question to a person before an agent pushes, merges, releases or posts, in the agent's own dialog or with `cz-rs approve`
- `cz-rs pause` lets agents work without the guard for up to two hours
- Strict mode for other people's projects: warnings block, and each commit by an agent needs a yes
- `cz-rs pr`, `issue`, `watch` and `ship` open pull requests and issues on GitHub and wait for CI
- `cz-rs start`, `sync`, `finish`, `trees` and `undo` manage branches and worktrees
- `cz-rs stack` and `queue` handle chains of small pull requests and GitHub's merge queue
- `cz-rs split` proposes how to divide a mixed change, and `cz-rs brief` shows a short diff
- `cz-rs changelog` and `release` draft the notes, then commit, tag and push after a person agrees
- Jobs run your linters, formatters and tests at git hooks and in CI, or by hand with `cz-rs run`
- lefthook keeps running behind our hooks, and `cz-rs import` prints its jobs in our format
- `cz-rs setup` works next to the pre-commit framework and husky, and says ok only when git runs our checks first
- `cz-rs finish` keeps what git cannot restore, such as an ignored `.env`, and asks before it deletes one
- `cz-rs protect` compares the branch rules in `cz-rs.toml` with GitHub and applies them. It does nothing until you add rules
- `cz-rs owners` shows who owns the changed files. The rule `code-owner` is off by default
- `cz-rs doctor` names each problem in the setup and its fix
- Examples to copy for common setups, and one file with every setting
- A GitHub action: `uses: H3xKatana/cz-rs@v0.2.0` checks a pull request in one step
- Installers for Linux, macOS and Windows that verify the download
- `cz-rs upgrade` with `--rollback`, and a notice about new releases. Automatic upgrades are off by default
- `cz-rs stats` shows usage counts that stay on your machine. Sharing them is off by default

### Changed

- The command is only `cz-rs`. The second name `cz` is gone, because Commitizen installs one too
- The config file is `cz-rs.toml` instead of `cz.toml`, and your own settings are in `~/.config/cz-rs/`
- A plain `git commit` by an agent runs when its message passes the rules and the git hooks are active
- opencode refuses a bad command instead of rewriting it, and opencode 1 is not supported
- Building from source needs Rust 1.89

### Fixed

- `cz-rs setup` upgrades the opencode and pi plugins of 0.1.0
- `cz-rs setup --undo` brings back your settings file as it was

### Security

- A changed `cz-rs.toml` applies only after it is committed, and an agent needs a yes for that commit
- A repo can make your own secret rule stricter, never looser
- Findings and config errors do not print the value of a secret
- Installers and `cz-rs upgrade` install nothing when the SHA-256 checksum does not match
- Release archives carry a build attestation for `gh attestation verify`
