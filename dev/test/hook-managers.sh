#!/usr/bin/env bash
# Runs setup next to the real pre-commit and husky, fetched from PyPI and npm inside containers.
# Build first with `dev/cargo.sh build`. Example: dev/test/hook-managers.sh pre-commit
set -euo pipefail
if [ "${IN_CONTAINER:-}" = "" ]; then
  source "$(dirname "$0")/../sandbox/docker.sh"
  for tool in ${1:-pre-commit husky}; do
    case $tool in pre-commit) image=python:3.12-bookworm ;; husky) image=node:22-bookworm ;; esac
    (in_docker 1g 300 -e HOME=/tmp -e IN_CONTAINER="$tool" -w /tmp -- bash /w/dev/test/hook-managers.sh)
  done
  exit
fi

export PATH="$CARGO_TARGET_DIR/debug:/tmp/venv/bin:$PATH" DO_NOT_TRACK=1
git config --global user.name T
git config --global user.email t@example.com
say() { echo "== $*"; }
new_repo() { rm -rf /tmp/r; git init -q -b main /tmp/r; cd /tmp/r; }
# Setup, doctor and git agree that a token and a bad message are stopped.
protected() {
  cz-rs setup --agent claude >/dev/null
  cz-rs doctor >/dev/null
  printf 'k=ghp_%s\n' a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN >k.txt
  git add k.txt
  if git commit -qm "fix: add a key file" >out 2>&1; then echo "FAIL: a token was committed"; exit 1; fi
  grep -q "ghp_\|token\|secret" out || { cat out; exit 1; }
  git rm -qf --cached k.txt; rm k.txt
  echo "$RANDOM" >a.txt; git add a.txt
  if git commit -qm "Bad message" >out 2>&1; then echo "FAIL: a bad message was committed"; exit 1; fi
  git commit -qm "fix: show the login page again" >out 2>&1 || { cat out; exit 1; }
  echo "ok $*"
}

if [ "$IN_CONTAINER" = pre-commit ]; then
  python3 -m venv /tmp/venv
  pip install -q --disable-pip-version-check pre-commit
  pre-commit --version
  config() {
    printf 'repos:\n- repo: local\n  hooks:\n  - {id: own, name: own, language: system, entry: sh -c "echo own >> /tmp/own", always_run: true}\n%s' "${1:-}" >.pre-commit-config.yaml
    git add .pre-commit-config.yaml
  }
  say "its hook was there first"
  new_repo; config; pre-commit install; cp .git/hooks/pre-commit /tmp/before; rm -f /tmp/own
  if cz-rs doctor >/dev/null 2>&1; then echo "FAIL: ok before setup"; exit 1; fi
  protected "it runs behind our checks"
  test -s /tmp/own
  say "installed again, and for every hook"
  pre-commit install -t pre-commit -t commit-msg -t pre-push >/dev/null
  protected "our hooks stay after its install"
  say "undo"
  cz-rs setup --undo >/dev/null
  cmp .git/hooks/pre-commit /tmp/before
  test -z "$(find .git/hooks -name '*.legacy')"
  say "installed with -f, which deletes our hook"
  cz-rs setup --agent claude >/dev/null; pre-commit install -f >/dev/null
  if cz-rs doctor >/dev/null 2>&1; then echo "FAIL: ok without our hook"; exit 1; fi
  protected "the next setup repairs it"
  say "uninstalled"
  pre-commit uninstall >/dev/null
  protected "our hook comes back in its place"
  say "the entries from docs/jobs.md, without our own hooks"
  new_repo
  sed -n '/^\x60\{3\}yaml$/,/^\x60\{3\}$/{/^\x60/!p}' /w/docs/jobs.md >.pre-commit-config.yaml
  git add .pre-commit-config.yaml
  pre-commit install -t pre-commit -t commit-msg -t pre-push >/dev/null
  printf 'k=ghp_%s\n' a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN >k.txt; echo b >b.txt; git add .
  if git commit -qm "fix: add a key file" >out 2>&1; then echo "FAIL: a token was committed"; exit 1; fi
  if grep -q "unexpected argument" out; then cat out; exit 1; fi
  git rm -qf --cached k.txt; rm k.txt
  if git commit -qm "Bad message" >out 2>&1; then echo "FAIL: a bad message was committed"; exit 1; fi
  git commit -qm "fix: show the start page again" >out 2>&1 || { cat out; exit 1; }
  git init -q --bare /tmp/remote.git; git remote add origin /tmp/remote.git
  git push -q origin main >out 2>&1 || { cat out; exit 1; }
  echo "ok the entries work"
else
  say "husky"
  new_repo; echo '{"name":"x","version":"1.0.0"}' >package.json; printf 'node_modules\nout\n' >.gitignore
  npm install -s --no-audit --no-fund husky; npx husky init
  echo "exit 0" >.husky/pre-commit
  grep '"version"' node_modules/husky/package.json
  # Each printed step, done as it says, until setup has no more.
  for _ in 1 2 3; do
    if cz-rs setup --agent claude >/dev/null 2>err; then break; fi
    cat err
    while IFS= read -r problem; do
      file="$(sed 's/^error: //; s/ \(is not ours\|does not exist\).*//' <<<"$problem")"
      case $problem in
        *"Run: "*) sh -c "${problem#*Run: }" ;;
        *"as its first line"*) { echo "${problem#*run setup again: }"; cat "$file"; } >new; cat new >"$file"; rm new ;;
      esac
    done <err
  done
  rm err; git add .gitignore package.json .husky
  protected "the printed steps are enough"
  cp .husky/pre-commit /tmp/line
  { grep -v cz-rs /tmp/line; grep cz-rs /tmp/line; } >.husky/pre-commit
  if cz-rs setup --agent claude >/dev/null 2>&1 || cz-rs doctor >/dev/null 2>&1; then echo "FAIL: ok for a line that never runs"; exit 1; fi
  echo "ok a line behind exit 0 does not count"
fi
