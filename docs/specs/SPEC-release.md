# Spec: release and changelog

## Objective
One command takes a repository from merged work to a tagged release with a changelog people can read. A person approves it before anything becomes public.

## Standards
- [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/) for messages, and [Semantic Versioning](https://semver.org) for the version they lead to.
- [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/) for `CHANGELOG.md`.
- [Conventional Branch 1.1.0](https://conventionalbranch.org/) for branch names.

## Commands
| Command | Behaviour |
|---|---|
| `cz-rs changelog` | Prints draft entries since the last release. `--write` adds the new ones to `CHANGELOG.md`. |
| `cz-rs release` | Changes nothing. Shows the next version, the changelog, every file, commit, tag and push, and what is not ready. |
| `cz-rs release --push` | Does it after approval: release commit, tag, and one push of both. |
| `cz-rs release --branch` | For a protected release branch: puts the release commit on a local `release/v1.2.3`. Nothing becomes public. After that pull request is merged, `cz-rs release --push` tags the merged commit. |

## Requirements
- **L1** The next version comes from the commits since the last tag: breaking is major, `feat` is minor, `fix` and `perf` are patch. Before 1.0, breaking is minor and the rest is patch. `--version` overrides it. A commit and its revert cancel out when both are unreleased. Without any tag, the version in the version file is the first release.
- **L2** `CHANGELOG.md` has an `Unreleased` section on top, then versions with ISO dates (UTC), newest first, under Added, Changed, Deprecated, Removed, Fixed and Security. `feat` drafts an entry under Added, `fix` under Fixed, `perf` under Changed, and breaking changes are marked. Types such as `chore` and `ci` are left out. Messages that are not Conventional Commits are counted, not guessed.
- **L2a** The standard warns against pasting the commit log, so entries are drafts to edit. Text a person wrote is never changed. A comment in the `Unreleased` section records up to which commit entries were drafted, so an edited or deleted draft does not come back. When that commit no longer exists, for example after a squash merge, all are drafted again. When the section already has text, a release uses exactly that text. When it is empty, the release uses the drafts.
- **L3** It refuses to start with uncommitted changes, off the release branch, behind the remote, with failing or running CI, or when nothing releasable has been merged. CI is read from the host. When the host cannot tell, the plan says so and the person decides.
- **L4** Version files are updated together: `Cargo.toml` with its workspace members and path dependencies, `package.json`, `pyproject.toml`, their lock files (`Cargo.lock`, `package-lock.json`, `uv.lock`), and others listed in `[release] files` of `cz-rs.toml`. A listed file must contain the old version exactly once. Everything else in the files stays as it is.
- **L5** Nothing is pushed or tagged without a person's approval of the exact version and notes, given with `cz-rs approve`. An agent cannot give it. In strict mode an agent also needs approval for `cz-rs release --branch`, as for any commit.
- **L6** A run that stops halfway can be repeated and continues where it stopped. Killed before the commit, the files it wrote are taken back first, except those changed since. It never moves or reuses a published tag. When the remote refuses the push, the local commit and tag are taken back.
- **L7** Building and uploading stay in the project's CI, started by the tag. After the push `cz-rs` waits for the checks of the released commit, as `cz-rs watch` does and with its exit codes, and prints the page of the release. When the host cannot be asked, the push still counts and a warning says that nobody watched.
- **L8** Branch names follow Conventional Branch: a type such as `feat/`, `fix/`, `hotfix/`, `release/` or `chore/`, then lowercase words joined by hyphens, with the issue number when there is one: `feat/issue-12-add-login`. `cz-rs start` creates them. A rule named `branch-name` checks others, as a warning by default. `main`, `master` and `develop` have no prefix. Specified as F1 and F18 in [SPEC-flow.md](SPEC-flow.md).

## Not included
- Pre-releases are made only with `--version 1.2.0-rc.1`, and they do not count as the last release.
- Several packages with separate versions or tags in one repository.
- Creating the GitHub release page and uploading files: the project's CI does that.

## Success criteria
1. L1 to L8 each have a test, against a local bare repository as the remote.
2. The next `cz-rs` release is made with it.
