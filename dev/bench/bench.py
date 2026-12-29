#!/usr/bin/env python3
"""Measures cz-rs in the sandbox and prints Markdown tables. Never run it on the host.

    just bench

Give `--bin name=folder` more than once to compare builds. Their runs alternate.
"""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True  # The checkout stays clean.
import repos

COMMIT = ["commit", "--type", "feat", "--subject", "add request handler"]
HERE = os.path.dirname(os.path.abspath(__file__))


class Bench:
    def __init__(self, tmp, bins, runs):
        self.tmp, self.bins, self.runs = tmp, bins, runs
        self.measure = os.path.join(tmp, "measure")
        subprocess.run(["cc", "-O2", "-o", self.measure, f"{HERE}/measure.c"], check=True)

    def once(self, folder, args, cwd, stdin=b"", trace=None):
        out = os.path.join(self.tmp, "out")
        env = {**os.environ, **repos.GIT_ENV, "OUT": out, "HOME": self.tmp}
        # The sandbox sets it, and it turns off the usage counts that users pay for.
        env["DO_NOT_TRACK"] = "0"
        env["PATH"] = f"{folder}:{env['PATH']}"
        if trace:
            env["GIT_TRACE2_EVENT"] = trace
        done = subprocess.run(
            [self.measure, *args], cwd=cwd, env=env, input=stdin, capture_output=True
        )
        with open(out) as file:
            wall, cpu, peak, code = map(int, file.read().split())
        text = (done.stdout + done.stderr).decode()
        return {"wall": wall / 1e6, "cpu": cpu / 1e6, "peak": peak / 1024, "code": code, "text": text}

    def case(self, name, args, cwd, stdin=b"", says="", reset=None, bins=None):
        """Measures one command with every build. Stops when a run does not do its work."""
        found = {b: [] for b in bins or self.bins}
        spawned = {}
        for turn in range(self.runs + 1):
            for build in found:
                trace = os.path.join(self.tmp, "trace") if turn == 0 else None
                run = self.once(self.bins.get(build, ""), args, cwd, stdin, trace)
                if run["code"] != 0 or says not in run["text"] or (not says and run["text"]):
                    sys.exit(f"{name} [{build}]: exit {run['code']}, {run['text'][:300]!r}")
                if reset:
                    reset()
                if trace:  # The first run warms the caches and counts git, untimed.
                    spawned[build] = count_git(trace)
                else:
                    found[build].append(run)
        for build, runs in found.items():
            row(name, build, runs, spawned[build])


def count_git(trace):
    if not os.path.exists(trace):
        return 0
    with open(trace) as file:
        count = sum('"event":"start"' in line for line in file)
    os.remove(trace)
    return count


def row(name, build, runs, spawned):
    wall = sorted(r["wall"] for r in runs)
    quarter = len(wall) // 4
    cells = [
        name,
        build,
        f"{statistics.median(wall):.2f}",
        f"{wall[quarter]:.2f} to {wall[-1 - quarter]:.2f}",
        f"{statistics.median(r['cpu'] for r in runs):.2f}",
        str(spawned),
        f"{max(r['peak'] for r in runs):.1f}",
    ]
    print("| " + " | ".join(cells) + " |", flush=True)


def table(title):
    print(f"\n### {title}\n")
    print("| Case | Build | Median ms | Middle half ms | CPU ms | git processes | Peak MiB |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")


def event(command):
    return json.dumps({"hook_event_name": "PreToolUse", "tool_input": {"command": command}}).encode()


def agent_hook(bench, repo):
    table("Agent hook, once before every shell command, and plain git commands")
    hook = ["cz-rs", "agent-hook"]
    bench.case("process start (`true`)", ["true"], repo, bins=["none"])
    bench.case("`git status`, no cz-rs", ["git", "status"], repo, says="new file", bins=["none"])
    bench.case("`cz-rs status`, runs git", ["cz-rs", "status"], repo, says="new file")
    for command, says in [
        ("ls -la src", ""),
        ("git status", ""),
        ("git commit -m x", "deny"),
        ("cz-rs commit --type feat --subject 'add x'", ""),
        ("git push", "ask"),
    ]:
        bench.case(f"`{command}`", hook, repo, event(command), says)


def long_commands(bench, repo):
    table("Agent hook, long commands")
    for name, (unit, close) in repos.UNITS.items():
        for count in (1_000, 2_000, 4_000):
            text = unit * count + "\n" + close * count + "git push --force"
            label = f"{name} x {count:,} ({len(text) // 1000} kB)"
            bench.case(label, ["cz-rs", "agent-hook"], repo, event(text), "deny")


def commits(bench, tmp, names):
    for name in names:
        repo = os.path.join(tmp, name.replace(" ", "-"))
        repos.build(repo, name)
        start = repos.git(repo, "rev-parse", "HEAD")

        def reset():
            if repos.git(repo, "rev-parse", "HEAD~1") != start:
                sys.exit(f"{name}: no commit was made")
            repos.git(repo, "reset", "--soft", start)

        files, staged, lines = repos.REPOS[name]
        table(f"{name.capitalize()}: {files:,} files, {staged:,} staged with {lines:,} lines each")
        plain = ["git", "commit", "-q", "-m", "feat: add request handler"]
        bench.case("`git commit`, no hook", plain, repo, reset=reset, bins=["none"])
        bench.case("`cz-rs check`", ["cz-rs", "check"], repo, says="ok nothing blocks")
        bench.case("`cz-rs pre-commit`", ["cz-rs", "pre-commit"], repo)
        bench.case("`cz-rs commit`, no git hooks", ["cz-rs", *COMMIT], repo, says="ok ", reset=reset)
        folder = next(iter(bench.bins.values()))
        env = {**os.environ, "PATH": f"{folder}:{os.environ['PATH']}"}
        subprocess.run(
            ["cz-rs", "setup", "--agent", "claude"], cwd=repo, env=env, check=True, capture_output=True
        )
        bench.case("`git commit`, cz-rs hooks", plain, repo, reset=reset)
        bench.case("`cz-rs commit`, cz-rs hooks", ["cz-rs", *COMMIT], repo, says="ok ", reset=reset)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", action="append", help="name=folder that holds cz-rs")
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--only", choices=["hook", "long", *repos.REPOS])
    options = parser.parse_args()
    if options.bin:
        bins = dict(b.split("=", 1) for b in options.bin)
    else:
        bins = {"cz-rs": os.path.dirname(shutil.which("cz-rs") or sys.exit("cz-rs is not on PATH"))}
    git_version = subprocess.run(["git", "--version"], capture_output=True, text=True).stdout.strip()
    load = os.getloadavg()[0]
    print(f"{git_version}, {options.runs} runs each, load average {load:.1f} on {os.cpu_count()} CPUs")
    for name, folder in bins.items():
        print(f"{name}: {os.path.getsize(os.path.join(folder, 'cz-rs')) / 1e6:.2f} MB")
    with tempfile.TemporaryDirectory() as tmp:
        bench = Bench(tmp, bins, options.runs)
        repo = os.path.join(tmp, "hook")
        repos.build(repo, "small")
        if options.only in (None, "hook"):
            agent_hook(bench, repo)
        if options.only in (None, "long"):
            long_commands(bench, repo)
        commits(bench, tmp, [n for n in repos.REPOS if options.only in (None, n)])


if __name__ == "__main__":
    main()
