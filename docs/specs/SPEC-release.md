# Spec: release and changelog

Not built yet.

## Objective
One command takes a repository from merged work to a tagged release with a changelog people can read. A person approves it before anything becomes public.

## Standards
- [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/) for messages, and [Semantic Versioning](https://semver.org) for the version they lead to.
- [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/) for `CHANGELOG.md`.
- [Conventional Branch](https://conventional-branch.github.io/) for branch names.

## Commands
| Command | Behaviour |
|---|---|
| `cz changelog` | Prints the entries since the last release. `--write` updates `CHANGELOG.md`. |
| `cz release --dry-run` | Shows the next version, the changelog, and every file, tag and push it would make. |
| `cz release` | Does the same after approval. |

## Requirements
- **L1** The next version comes from the commits since the last tag: breaking is major, `feat` is minor, `fix` and `perf` are patch. Before 1.0, breaking is minor and the rest is patch. `--version` overrides it.
- **L2** `CHANGELOG.md` has an `Unreleased` section on top, then versions with ISO dates, newest first, under Added, Changed, Deprecated, Removed, Fixed and Security. `feat` drafts an entry under Added, `fix` under Fixed, `perf` under Changed, and breaking changes are marked. Types such as `chore` and `ci` are left out.
- **L2a** The standard warns against pasting the commit log, so entries are drafts to edit. Text a person wrote is never changed.
- **L3** It refuses to start with uncommitted changes, off the release branch, behind the remote, with failing CI, or when nothing releasable has been merged.
- **L4** Version files are updated together: `Cargo.toml` and its lock file, `package.json`, `pyproject.toml`, and others listed in `cz.toml`.
- **L5** Nothing is pushed, tagged or published without a person's approval of the exact version and notes. An agent cannot give it.
- **L6** A run that stops halfway can be repeated and continues where it stopped. It never moves or reuses a published tag.
- **L7** Building and uploading stay in the project's CI, started by the tag. `cz` watches that run and reports the release link, or the failed step.

- **L8** Branch names follow Conventional Branch: `feat/`, `fix/`, `hotfix/`, `release/` or `chore/`, then lowercase words joined by hyphens, with the issue number when there is one: `feat/issue-12-add-login`. `cz start` creates them. A rule named `branch-name` checks others, as a warning by default. `main`, `master` and `develop` have no prefix.

## Success criteria
1. L1 to L8 each have a test, against a local bare repository as the remote.
2. The next `cz-rs` release is made with it.
