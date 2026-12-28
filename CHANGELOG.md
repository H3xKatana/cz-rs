# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.1.0] - 2026-12-28

### Added

- `cz commit`: prompts for people, flags for agents, one line of output, `--retry` after a failure
- `cz setup`: git and agent hooks for Claude Code, Codex, opencode and pi, with `--undo`
- Agent guard: refuses raw `git commit`, skipped hooks, force-push, `reset --hard` and `clean -f`
- `commit-msg` hook: checks every commit and removes AI credit lines
- Rules in `cz.toml`, each set to `block`, `warn` or `off`
- `cz-core`: the same features as a Rust library

[Unreleased]: https://github.com/H3xKatana/cz-rs/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/H3xKatana/cz-rs/releases/tag/v0.1.0
