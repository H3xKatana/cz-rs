#!/usr/bin/env bash
# What action.yml runs: installs cz-rs, fetches the history it needs, and runs every check, so that
# one run shows all problems. The CZ_ variables come from action.yml.
set -euo pipefail

fail() {
  echo "error: $*"
  exit 1
}

# This event runs with the secrets of the repo, and the jobs are code from the pull request.
[ "${GITHUB_EVENT_NAME:-}" != pull_request_target ] ||
  fail "cz-rs does not run on pull_request_target. Use: on: pull_request"
case "$(uname -s)" in
  Linux | Darwin) ;;
  *) fail "this action needs a Linux or macOS runner. Use: runs-on: ubuntu-latest" ;;
esac
git rev-parse --git-dir >/dev/null || fail "git cannot read a repository here. Put actions/checkout before this step"

# A cz-rs that is already there is used, unless the workflow names a version.
if [ -n "$CZ_VERSION" ] || ! command -v cz-rs >/dev/null; then
  # The version of these files, so that a pinned commit also pins the program.
  here="$(cd "$(dirname "$0")" && pwd)"
  [ -n "$CZ_VERSION" ] || CZ_VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/../Cargo.toml")
  to="${RUNNER_TEMP:?}/cz-rs-bin"
  PATH="$to:$PATH" sh "$here/install.sh" --to "$to" --version "$CZ_VERSION" | sed -n 1p
  PATH="$to:$PATH"
  echo "$to" >>"${GITHUB_PATH:-/dev/null}"
fi

if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  git fetch --quiet --no-tags --unshallow origin ||
    fail "could not fetch the history. Set fetch-depth: 0 in actions/checkout"
fi

# For a pull request GitHub checks out a merge with the newest base, its first parent.
if [ "${GITHUB_EVENT_NAME:-}" = pull_request ] && [ "$(git rev-parse HEAD)" = "${GITHUB_SHA:-}" ] &&
  git rev-parse --quiet --verify HEAD^2 >/dev/null; then
  CZ_BASE=$(git rev-parse HEAD^1)
fi

# The first push of a branch, or a replaced history: from where the branch left the default one.
if ! git rev-parse --quiet --verify "$CZ_BASE^{commit}" >/dev/null; then
  CZ_BASE=$(git merge-base "refs/remotes/origin/$CZ_DEFAULT" HEAD 2>/dev/null || true)
  [ "$CZ_BASE" != "$(git rev-parse HEAD)" ] || CZ_BASE=
fi

code=0
check() { # <name> <command>
  echo "== $1"
  shift
  "$@" || code=1
}
title() {
  local file said status=0
  # As a commit message on your machine git treats these as notes to itself.
  case "$CZ_TITLE" in
    \#* | fixup!* | squash!* | amend!*) echo "error: the title starts with # or with fixup!, squash! or amend!" && return 1 ;;
    *[![:space:]]*) ;;
    *) echo "error: the title is empty" && return 1 ;;
  esac
  file=$(mktemp)
  printf '%s\n' "$CZ_TITLE" >"$file"
  said=$(cz-rs commit-msg "$file" 2>&1) || status=$?
  # 5: the title is good, and only the jobs of the repo wait for a person. They run below.
  case "$status" in
    0 | 5) echo "ok title" ;;
    *) echo "$said" && return 1 ;;
  esac
}

if [ -n "$CZ_BASE" ]; then
  changed=(--since "$CZ_BASE")
  check "secrets in each commit" cz-rs scan "$CZ_BASE..HEAD"
else
  changed=(--all)
  check "secrets in the whole history" cz-rs scan --history
fi
if [ -n "$CZ_TITLE" ]; then
  echo "== title"
  title || code=1
fi
[ "$CZ_JOBS" != true ] || check "jobs" cz-rs run pre-commit pre-push "${changed[@]}" --trust
exit "$code"
