"""Feeds the agent hook growing input and fails when time or memory grows faster than the input.

Run it with `just stress`, or `just stress 'sudo ' 'eval '` to try other repeated text.
"""
import json
import os
import subprocess
import sys
import time

PARTS = ["find -exec ", "sudo ", "bash -c ", "eval ", "$(", "$'", 'echo "a" ', "cat <<A\n", "git -c a=b ", "a; "]
SIZES = [1000, 2000, 4000]
# Memory starts at about 11 MB: a new process first shares the pages of this script.
# Growth below these floors is noise: milliseconds and megabytes.
FLOORS = {"ms": 20, "MB": 8}


def measure(command):
    data = json.dumps({"tool_input": {"command": command}}).encode()
    start = time.perf_counter()
    child = subprocess.Popen(["cz-rs", "agent-hook"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
    child.stdin.write(data)
    child.stdin.close()
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    return child.returncode, {"ms": (time.perf_counter() - start) * 1000, "MB": usage.ru_maxrss / 1024}


failed = 0
for part in sys.argv[1:] or PARTS:
    before, line, problem = None, [], ""
    for size in SIZES:
        code, now = measure(part * size)
        line.append(f"{size}: {now['ms']:.0f} ms {now['MB']:.0f} MB")
        if code != 0:
            problem = f"exit {code}"
        elif before:
            # The input doubled, so anything above three times is worse than linear.
            worse = [k for k in now if now[k] > max(3 * before[k], before[k] + FLOORS[k])]
            problem = f"{' and '.join(worse)} grew faster than the input" if worse else ""
        before = now
        if problem:
            break
    failed += bool(problem)
    print("FAIL" if problem else "ok  ", repr(part), ", ".join(line), problem)
sys.exit(1 if failed else 0)
