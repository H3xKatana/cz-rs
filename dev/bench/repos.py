"""Builds the repositories and the long commands that bench.py measures. Same input every time."""

import os
import random
import subprocess

GIT_ENV = {
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "Bench",
    "GIT_AUTHOR_EMAIL": "bench@example.com",
    "GIT_COMMITTER_NAME": "Bench",
    "GIT_COMMITTER_EMAIL": "bench@example.com",
}
WORDS = "request handler value index buffer return state parse token queue worker config".split()

# Name: (files already committed, files staged, lines in each staged file)
REPOS = {
    "small": (20, 1, 40),
    "medium": (10_000, 1, 40),
    "many files": (1_000, 1_000, 5),
    "large diff": (1_000, 100, 1_000),
}

# One repeated unit for each part of the guard's parser, and what closes it, repeated as often.
UNITS = {
    "chain": ("echo a && ", ""),
    "quotes": ('echo "a b" ', ""),
    "substitution": ("echo $(ls a) ", ""),
    "heredoc": ("cat <<A\nx\nA\n", ""),
    "same-line heredocs": ("cat <<A; ", "A\n"),
    "nested shell": ("bash -c 'ls'; ", ""),
    "find": ("find . -exec ls \\; ", ""),
}


def git(repo, *args):
    env = {**os.environ, **GIT_ENV}
    return subprocess.run(
        ["git", *args], cwd=repo, env=env, check=True, capture_output=True, text=True
    ).stdout.strip()


def source(rng, lines):
    def line():
        words = " ".join(rng.choices(WORDS, k=6))
        return rng.choice(["    let {} = 42;", "// {}", '    call("{}");']).format(words)

    return "".join(line() + "\n" for _ in range(lines))


def build(path, name):
    """A repository with one commit and the next change staged."""
    committed, staged, lines = REPOS[name]
    rng = random.Random(name)
    os.makedirs(path)
    git(path, "init", "-q", "-b", "main")
    git(path, "config", "user.name", "Bench")
    git(path, "config", "user.email", "bench@example.com")
    # Background work after a commit would land in a later measurement.
    git(path, "config", "maintenance.auto", "false")
    write(path, ".gitignore", "target/\n*.log\n")
    for i in range(committed):
        write(path, f"src/m{i // 100}/f{i}.rs", source(rng, 20))
    git(path, "add", ".")
    git(path, "commit", "-q", "-m", "feat: start")
    for i in range(staged):
        write(path, f"new/m{i // 100}/f{i}.rs", source(rng, lines))
    git(path, "add", ".")


def write(repo, name, text):
    path = os.path.join(repo, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as file:
        file.write(text)
