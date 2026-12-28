"""Times what a user waits for: each call as a new process, next to plain git. Run it with `just bench`."""
import json
import os
import statistics
import subprocess
import tempfile
import time

RUNS = 50


def hook(command):
    return ["cz-rs", "agent-hook"], json.dumps({"tool_input": {"command": command}})


CASES = {
    "git status": (["git", "status"], ""),
    "cz-rs status": (["cz-rs", "status"], ""),
    "hook, ls": hook("ls -la"),
    "hook, git commit": hook("git add a && git commit -m wip"),
    "hook, long command": hook("echo ok; " * 200 + "git push"),
    "cz-rs check": (["cz-rs", "check"], ""),
}

# `cz-rs check` compares email addresses with the author.
for role in ("AUTHOR", "COMMITTER"):
    os.environ |= {f"GIT_{role}_NAME": "Bench", f"GIT_{role}_EMAIL": "bench@example.com"}

with tempfile.TemporaryDirectory() as repo:
    subprocess.run(["git", "init", "-q", repo], check=True)
    with open(f"{repo}/notes.txt", "w") as file:
        file.write("a line of text\n" * 1000)
    subprocess.run(["git", "add", "."], cwd=repo, check=True)
    for name, (command, text) in CASES.items():
        times = []
        for _ in range(RUNS):
            start = time.perf_counter()
            subprocess.run(command, cwd=repo, input=text, text=True, check=True, capture_output=True)
            times.append((time.perf_counter() - start) * 1000)
        print(f"{name:20} median {statistics.median(times):6.1f} ms   worst {max(times):6.1f} ms")
