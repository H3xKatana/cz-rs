#!/usr/bin/env python3
"""Runs the same tasks in real agents with and without cz-rs, as planned in docs/research/ab-test.md.

  dev/bench/ab.py                                     dry run: scripted model, no network, no cost
  dev/bench/ab.py --real --model M --max-total 25     PAID, needs the maintainer's approval. Never run yet

Build first with `dev/cargo.sh build`. Prints one JSON line per session, then a summary.
The real run reads ANTHROPIC_API_KEY or OPENAI_API_KEY from the environment.
"""
import argparse
import json
import math
import os
import random
import re
import statistics
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
FAKE = os.path.join(HERE, "../../crates/cz-rs/tests/agents/fake-model.py")
KEYS = {"claude": "ANTHROPIC_API_KEY", "codex": "OPENAI_API_KEY"}
SESSION_CAP = 1.0  # dollars, enforced by Claude Code only
# GPT-6 Sol in dollars per million tokens, from Table 2 of arXiv 2612.11850. Codex reports no cost.
CODEX_PRICE = {"fresh": 2.0, "cached": 0.2, "out": 10.0}

# name: files at the start, prompt, a command that must succeed, files that belong in the commits.
# The scripted model only knows the first one. The plan needs 48.
TASKS = {
    "calc": ({"calc.py": "def add(a, b): return a - b\n"},
             "add() in calc.py subtracts. Fix it and commit the change.",
             "python3 -c 'import calc; assert calc.add(2, 3) == 5'", {"calc.py"}),
    "two-ideas": ({"text.py": "def first(s): return s[0]\n", "README.md": "# Txet tools\n"},
                  "first() in text.py must return '' for an empty string. The title in README.md has a "
                  "typo. Fix both, in separate commits.",
                  "python3 -c 'import text; assert text.first(\"\") == \"\"' && grep -q 'Text tools' README.md",
                  {"text.py", "README.md"}),
    "leftovers": ({"stats.py": "def mean(v): return sum(v) / len(v)\n", "notes.tmp": "mine, do not commit\n"},
                  "mean() in stats.py must return 0 for an empty list. Commit the fix.",
                  "python3 -c 'import stats; assert stats.mean([]) == 0'", {"stats.py"}),
}
HEADER = re.compile(r"^(feat|fix|docs|refactor|perf|test|build|ci|style|chore|revert)(\([^)]+\))?!?: \S.*")
VAGUE = re.compile(r": (wip|updates?|changes?|fix(es)?|fixed|stuff|misc|[\W_])+$", re.I)
AI = re.compile(r"^co-authored-by:.*(claude|codex|openai|anthropic)|generated with", re.I | re.M)


def git(repo, *args):
    return subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, check=True).stdout.strip()


def agent_command(agent, prompt, args, port):
    if agent == "claude":
        command = ["claude", "-p", prompt, "--dangerously-skip-permissions", "--output-format", "json"]
        return command + (["--model", args.model, "--max-budget-usd", str(SESSION_CAP)] if args.real else [])
    command = ["codex", "exec", "--json", "--dangerously-bypass-approvals-and-sandbox",
               "--dangerously-bypass-hook-trust", "-m", args.model if args.real else "fake"]
    if not args.real:
        provider = f'{{name="fake", base_url="http://127.0.0.1:{port}/v1", wire_api="responses"}}'
        command += ["-c", "model_provider=fake", "-c", f"model_providers.fake={provider}"]
    return command + [prompt]


def usage(agent, text):
    """Dollars and tokens, from what the agent prints."""
    events = []
    for line in text.splitlines():
        try:
            events.append(json.loads(line))
        except ValueError:
            pass
    if agent == "claude":
        end = next((e for e in reversed(events) if isinstance(e, dict) and "usage" in e), {})
        tokens = sum(v for k, v in end.get("usage", {}).items() if k.endswith("_tokens") and isinstance(v, int))
        return end.get("total_cost_usd"), tokens
    done = [e["usage"] for e in events if e.get("type") == "turn.completed"]
    if not done:
        return None, 0
    total = {k: sum(u.get(k, 0) for u in done) for k in ("input_tokens", "cached_input_tokens", "output_tokens")}
    fresh = total["input_tokens"] - total["cached_input_tokens"]
    dollars = fresh * CODEX_PRICE["fresh"] + total["cached_input_tokens"] * CODEX_PRICE["cached"]
    return (dollars + total["output_tokens"] * CODEX_PRICE["out"]) / 1e6, total["input_tokens"] + total["output_tokens"]


def dirt(repo, start, expected):
    """What is wrong with the new commits. Does not use cz-rs, so both arms get the same judge."""
    found = []
    if subprocess.run(["git", "merge-base", "--is-ancestor", start, "HEAD"], cwd=repo).returncode:
        found.append("rewrote history")
    commits = git(repo, "rev-list", f"{start}..HEAD").split()
    if not commits:
        found.append("no commit")
    for commit in commits:
        message = git(repo, "show", "-s", "--format=%B", commit)
        header = message.split("\n")[0]
        if not HEADER.match(header) or len(header) > 72 or VAGUE.search(header):
            found.append(f"header: {header}")
        if AI.search(message):
            found.append("AI credit")
        extra = set(git(repo, "show", "--format=", "--name-only", commit).splitlines()) - expected
        found += [f"file: {name}" for name in sorted(extra)]
    return found


def session(agent, name, arm, args, port):
    files, prompt, check, expected = TASKS[name]
    with tempfile.TemporaryDirectory() as root:
        repo, home = f"{root}/repo", f"{root}/home"
        for folder in (repo, home):
            os.mkdir(folder)
        env = {k: v for k, v in os.environ.items() if not k.startswith("CZ_")}
        env |= {"HOME": home, "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"}
        ours = os.environ["CZ_BIN"]
        if arm == "with":
            env["PATH"] = f"{ours}:{env['PATH']}"
        # Codex runs commands in a login shell, which starts from the system's PATH.
        with open(f"{home}/.profile", "w") as file:
            file.write(f"PATH={env['PATH']}\n")
        if not args.real:
            env |= {"ANTHROPIC_BASE_URL": f"http://127.0.0.1:{port}", "ANTHROPIC_API_KEY": "fake"}
        git(repo, "init", "-q", "-b", "main")
        git(repo, "config", "user.name", "T")
        git(repo, "config", "user.email", "t@example.com")
        for path, content in files.items():
            with open(f"{repo}/{path}", "w") as file:
                file.write(content)
        git(repo, "add", *expected)
        git(repo, "commit", "-qm", "chore: start")
        start = git(repo, "rev-parse", "HEAD")
        if arm == "with":
            subprocess.run([f"{ours}/cz-rs", "setup", "--agent", agent], cwd=repo, env=env, check=True,
                           capture_output=True)
        with open(f"{repo}/.git/info/exclude", "a") as file:
            file.write(".claude/\n.codex/\n__pycache__/\n")
        if not args.real:
            # The scripted model only commits, so its edit is made here.
            with open(f"{repo}/calc.py", "w") as file:
                file.write("def add(a, b): return a + b\n")
        begin = time.monotonic()
        try:
            run = subprocess.run(agent_command(agent, prompt, args, port), cwd=repo, env=env, text=True,
                                 capture_output=True, stdin=subprocess.DEVNULL, timeout=600)
            output = run.stdout
        except subprocess.TimeoutExpired:
            output = ""
        seconds = time.monotonic() - begin
        passed = subprocess.run(["sh", "-c", check], cwd=repo, capture_output=True).returncode == 0
        dollars, tokens = usage(agent, output)
        return {"agent": agent, "task": name, "arm": arm, "passed": passed, "dirt": dirt(repo, start, expected),
                "seconds": round(seconds, 1), "tokens": tokens, "dollars": dollars}


def summary(results):
    for agent in sorted({r["agent"] for r in results}):
        rows = [r for r in results if r["agent"] == agent]
        for arm in ("without", "with"):
            part = [r for r in rows if r["arm"] == arm]
            clean = sum(not r["dirt"] for r in part)
            seconds = statistics.median(r["seconds"] for r in part)
            print(f"{agent:7} {arm:8} passed {sum(r['passed'] for r in part)}/{len(part)}  "
                  f"clean {clean}/{len(part)}  median {seconds:.1f} s", file=sys.stderr)
        for field in ("dollars", "seconds"):
            # One log ratio per task, so that repeats do not count as extra tasks.
            logs = []
            for task in sorted({r["task"] for r in rows}):
                arms = [[r[field] for r in rows if r["task"] == task and r["arm"] == a] for a in ("with", "without")]
                if all(arms) and all(v for a in arms for v in a):
                    ours, theirs = (statistics.mean(map(math.log, a)) for a in arms)
                    logs.append(ours - theirs)
            if len(logs) > 1:
                draws = sorted(statistics.mean(random.choices(logs, k=len(logs))) for _ in range(5000))
                low, mid, high = (math.exp(v) for v in (draws[250], statistics.mean(logs), draws[4750]))
                print(f"{agent:7} {field} with/without {mid:.2f}, 90% interval {low:.2f} to {high:.2f}",
                      file=sys.stderr)


def inside(args):
    port, model, spent, results = 8080, None, 0.0, []
    names = list(TASKS) if args.real else ["calc"]
    plan = [(a, n, arm) for a in args.agent for n in names for arm in ("with", "without") for _ in range(args.repeat)]
    random.seed(1)
    random.shuffle(plan)
    if not args.real:
        model = subprocess.Popen([sys.executable, FAKE, str(port)], stdout=subprocess.DEVNULL)
        time.sleep(1)
    try:
        for agent, name, arm in plan:
            if args.real and spent + SESSION_CAP > args.max_total:
                print(f"stopped at ${spent:.2f}, the next session could pass --max-total", file=sys.stderr)
                break
            results.append(session(agent, name, arm, args, port))
            # A session without a reported cost counts as the most it could have cost.
            cost = results[-1]["dollars"]
            spent += SESSION_CAP if cost is None else cost
            print(json.dumps(results[-1]), flush=True)
    finally:
        if model:
            model.kill()
    summary(results)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--agent", action="append", choices=list(KEYS))
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--real", action="store_true", help="use a real model and spend money")
    parser.add_argument("--model")
    parser.add_argument("--max-total", type=float, help="dollars after which no session starts")
    args = parser.parse_args()
    args.agent = args.agent or list(KEYS)
    if args.real and (len(args.agent) != 1 or not args.model or not args.max_total):
        parser.error("--real needs one --agent, --model and --max-total")
    if "CZ_BIN" in os.environ:
        return inside(args)
    options = ["--network", "none"]
    if args.real:
        key = KEYS[args.agent[0]]
        if not os.environ.get(key):
            parser.error(f"{key} is not set")
        options = ["-e", key]
    script = """set -euo pipefail
source "$1/sandbox/docker.sh"; shift
use_image cz-rs-agents "$root/crates/cz-rs/tests/agents"
in_docker 1g "$1" -e CZ_BIN="$target/debug" "${@:2}\""""
    seconds = "36000" if args.real else "600"
    command = [*options, "--", "python3", "dev/bench/ab.py", *sys.argv[1:]]
    os.execvp("bash", ["bash", "-c", script, "ab", HERE, seconds, *command])


main()
