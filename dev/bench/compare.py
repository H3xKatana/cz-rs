#!/usr/bin/env python3
"""Compares cz-rs with npm commit tools, and counts the text an agent sends and reads.
Run it with dev/bench/compare.sh, never on the host."""

import json
import os
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True  # The checkout stays clean.
import bench
import repos

SUBJECT = "add request handler"
BODY = "The worker dropped requests while the queue was full. They now wait for a free slot."


def commitlint_hook(repo, on):
    path = os.path.join(repo, ".git/hooks/commit-msg")
    if on:
        repos.write(repo, ".git/hooks/commit-msg", '#!/bin/sh\nexec commitlint --edit "$1"\n')
        os.chmod(path, 0o755)
    elif os.path.exists(path):
        os.remove(path)


def speed(b, repo):
    start = repos.git(repo, "rev-parse", "HEAD")

    def reset():
        assert repos.git(repo, "rev-parse", "HEAD~1") == start, "no commit was made"
        repos.git(repo, "reset", "--soft", start)

    plain = ["git", "commit", "-q", "-m", f"feat: {SUBJECT}"]
    cz = ["cz-rs", "commit", "--type", "feat", "--subject", SUBJECT]
    git_cz = ["git-cz", "--non-interactive", "--type=feat", f"--subject={SUBJECT}"]
    message = os.path.join(b.tmp, "message")
    with open(message, "w") as file:
        file.write(f"feat: {SUBJECT}\n")
    bench.table("Check one message")
    b.case("`cz-rs commit-msg FILE`", ["cz-rs", "commit-msg", message], repo)
    b.case("`commitlint --edit FILE`", ["commitlint", "--edit", message], repo, bins=["21.3.0"])
    bench.table("Make one commit")
    b.case("`git commit`, no hook", plain, repo, reset=reset, bins=["none"])
    b.case("`cz-rs commit`, no git hooks", cz, repo, says="ok ", reset=reset)
    b.case("`git-cz`, no git hooks", git_cz, repo, says="add request", reset=reset, bins=["4.9.0"])
    subprocess.run(["cz-rs", "setup", "--agent", "claude"], cwd=repo, check=True, capture_output=True)
    b.case("`git commit`, cz-rs hooks", plain, repo, reset=reset)
    subprocess.run(["cz-rs", "setup", "--undo"], cwd=repo, check=True, capture_output=True)
    commitlint_hook(repo, True)
    b.case("`git commit`, commitlint hook", plain, repo, reset=reset, bins=["21.3.0"])
    commitlint_hook(repo, False)


def shell(repo, command, ok=True):
    """What an agent sends for one command, and what it reads back."""
    env = {**os.environ, **repos.GIT_ENV}
    done = subprocess.run(["sh", "-c", command], cwd=repo, env=env, capture_output=True, text=True)
    assert (done.returncode == 0) == ok, (command, done)
    return len(command), len((done.stdout + done.stderr).strip()), done.stdout + done.stderr


def guard(repo, command):
    event = bench.event(command)
    done = subprocess.run(["cz-rs", "agent-hook"], cwd=repo, input=event, capture_output=True)
    reason = json.loads(done.stdout)["hookSpecificOutput"]["permissionDecisionReason"]
    return len(command), len(reason), reason


def tokens(repo):
    start = repos.git(repo, "rev-parse", "HEAD")
    undo = lambda: repos.git(repo, "reset", "-q", "--soft", start)
    git = f'git commit -m "feat: {SUBJECT}"'
    cz = f'cz-rs commit --type feat --subject "{SUBJECT}"'
    print("\n### Text an agent sends and reads\n")
    print("| Case | Calls | Sent characters | Read characters | Tokens, about |")
    print("| --- | ---: | ---: | ---: | ---: |")
    texts = []

    def show(name, *steps):
        sent, read = sum(s[0] for s in steps), sum(s[1] for s in steps)
        print(f"| {name} | {len(steps)} | {sent} | {read} | {(sent + read + 2) // 4} |")
        texts.append((name, [s[2].strip() for s in steps]))
        undo()

    def project_hook(on):
        path = os.path.join(repo, ".git/hooks/pre-commit")
        if on:
            repos.write(repo, ".git/hooks/pre-commit", "#!/bin/sh\necho 'format check failed'\nexit 1\n")
            os.chmod(path, 0o755)
        else:
            os.remove(path)

    commitlint_hook(repo, True)
    show("Good message, git + commitlint", shell(repo, git))
    bad = shell(repo, 'git commit -m "fixed stuff"', ok=False)
    show("Bad message, then corrected, git + commitlint", bad, shell(repo, git))
    commitlint_hook(repo, False)
    show("Good message, cz-rs", shell(repo, cz))
    bad = shell(repo, 'cz-rs commit --type fix --subject "fixed stuff"', ok=False)
    show("Bad message, then corrected, cz-rs", bad, shell(repo, cz))
    refused = guard(repo, 'git commit -m "fixed stuff"')
    show("`git commit` refused by the guard, then cz-rs", refused, shell(repo, cz))

    git = f'git commit -m "feat: {SUBJECT}" -m "{BODY}"'
    cz = f'cz-rs commit --type feat --subject "{SUBJECT}" --body "{BODY}"'
    for name, command, again in [("git", git, git), ("cz-rs", cz, "cz-rs commit --retry")]:
        project_hook(True)
        failed = shell(repo, command, ok=False)
        project_hook(False)
        show(f"Message with a body, a project hook fails once, {name}", failed, shell(repo, again))
    for name, steps in texts:
        print(f"\n{name}:\n\n```text\n" + "\n---\n".join(steps) + "\n```")


def main():
    git_version = subprocess.run(["git", "--version"], capture_output=True, text=True).stdout.strip()
    node = subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip()
    print(f"{git_version}, node {node}, git-cz 4.9.0, commitlint 21.3.0, 20 runs each")
    with tempfile.TemporaryDirectory() as tmp:
        os.environ["HOME"] = tmp
        b = bench.Bench(tmp, {"cz-rs": os.path.dirname(shutil.which("cz-rs"))}, 20)
        repo = os.path.join(tmp, "repo")
        repos.build(repo, "small")
        config = "module.exports = { extends: ['@commitlint/config-conventional'] };\n"
        repos.write(repo, "commitlint.config.js", config)
        speed(b, repo)
        tokens(repo)


if __name__ == "__main__":
    main()
