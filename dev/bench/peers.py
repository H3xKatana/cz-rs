#!/usr/bin/env python3
"""Compares cz-rs with the tools that people combine for the same jobs: lefthook, gitleaks and
commitlint. Run it with dev/bench/peers.sh, never on the host."""

import os
import pty
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True  # The checkout stays clean.
import bench
import repos

PLAIN = ["git", "commit", "-q", "-m", "feat: add request handler"]
LEFTHOOK = """output: false
pre-commit:
  parallel: true
  jobs:
    - name: lint
      run: "true {staged_files}"
"""
SECRETS = """    - name: secrets
      run: gitleaks git --pre-commit --staged --no-banner --log-level error
commit-msg:
  jobs:
    - name: message
      run: commitlint --edit {1}
"""
JOB = '[jobs.lint]\nrun = "true {files}"\n'


def accept_jobs(repo):
    """Says yes to the job of this generated repo. `approve` answers only to a terminal."""
    pid, terminal = pty.fork()
    if pid == 0:
        os.chdir(repo)
        os.execvp("cz-rs", ["cz-rs", "approve"])
    shown, asked = b"", False
    while True:
        try:
            part = os.read(terminal, 4096)
        except OSError:
            break
        if not part:
            break
        shown += part
        if not asked and b"Allow these jobs" in shown:
            asked = True
            os.write(terminal, b"y\r")
    os.waitpid(pid, 0)
    assert asked, shown


def scans(b, tmp):
    for name in ("medium", "large diff"):
        repo = os.path.join(tmp, "scan-" + name.replace(" ", "-"))
        repos.build(repo, name)
        files, staged, lines = repos.REPOS[name]
        bench.table(f"Look for secrets: {files:,} files, {staged:,} staged with {lines:,} lines each")
        quiet = ["--no-banner", "--log-level", "error"]
        b.case("All files: `cz-rs scan`", ["cz-rs", "scan"], repo, says="ok no secrets")
        b.case("All files: `gitleaks dir`", ["gitleaks", "dir", ".", *quiet], repo, bins=["8.30.1"])
        b.case("Staged: `cz-rs pre-commit`", ["cz-rs", "pre-commit"], repo)
        staged = ["gitleaks", "git", "--pre-commit", "--staged", *quiet]
        b.case("Staged: `gitleaks git --staged`", staged, repo, bins=["8.30.1"])


def commits(b, tmp, name):
    files, staged, lines = repos.REPOS[name]
    bench.table(f"One `git commit`: {files:,} files, {staged:,} staged with {lines:,} lines each")

    def measure(label, prepare, tool, extra=""):
        repo = os.path.join(tmp, f"{name}-{tool}{len(extra)}")
        repos.build(repo, name)
        repos.git(repo, "reset", "-q")
        prepare(repo)
        repos.git(repo, "add", *[f for f in os.listdir(repo) if f not in ("new", ".git")])
        repos.git(repo, "commit", "-q", "--no-verify", "-m", "chore: connect the hooks")
        repos.git(repo, "add", ".")
        if tool == "cz-rs":
            subprocess.run(["cz-rs", "setup", "--agent", "claude"], cwd=repo, check=True, capture_output=True)
            subprocess.run(PLAIN, cwd=repo, env={**os.environ, **repos.GIT_ENV}, capture_output=True)
            accept_jobs(repo)
        start = repos.git(repo, "rev-parse", "HEAD")

        def reset():
            assert repos.git(repo, "rev-parse", "HEAD~1") == start, f"{label}: no commit was made"
            repos.git(repo, "reset", "--soft", start)

        says = "ok lint" if tool == "cz-rs" else ""
        b.case(label, PLAIN, repo, says=says, reset=reset, bins=[tool])

    def lefthook(config):
        def prepare(repo):
            repos.write(repo, "lefthook.yml", config)
            rules = "module.exports = { extends: ['@commitlint/config-conventional'] };\n"
            repos.write(repo, "commitlint.config.js", rules)
            subprocess.run(["lefthook", "install"], cwd=repo, check=True, capture_output=True)

        return prepare

    measure("lefthook, 1 job", lefthook(LEFTHOOK), "lefthook")
    measure("lefthook, 1 job, gitleaks and commitlint", lefthook(LEFTHOOK + SECRETS), "lefthook", SECRETS)
    measure("cz-rs, 1 job and its own checks", lambda repo: repos.write(repo, "cz-rs.toml", JOB), "cz-rs")


def main():
    print("lefthook 2.3.3, gitleaks 8.30.1, commitlint 21.3.0, 20 runs each\n")
    print("| Program | MB |\n| --- | ---: |")
    for program in ("cz-rs", "lefthook", "gitleaks"):
        print(f"| {program} | {os.path.getsize(os.path.realpath(shutil.which(program))) / 1e6:.1f} |")
    modules = "/usr/local/lib/node_modules/@commitlint"
    size = subprocess.run(["du", "-sb", modules], check=True, capture_output=True, text=True).stdout
    print(f"| commitlint, without Node | {int(size.split()[0]) / 1e6:.1f} |")
    with tempfile.TemporaryDirectory() as tmp:
        os.environ["HOME"] = tmp
        b = bench.Bench(tmp, {"cz-rs": os.path.dirname(shutil.which("cz-rs"))}, 20)
        for name in sys.argv[1:] or ("small", "medium"):
            commits(b, tmp, name)
        scans(b, tmp)


if __name__ == "__main__":
    main()
