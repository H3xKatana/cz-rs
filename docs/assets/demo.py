"""Rebuild the pictures of the README, each one wide and for a phone.

    dev/cargo.sh build && dev/run.sh python3 docs/assets/demo.py

demo.svg and rules.svg show real output: the commands run in new repos, those of an agent first
through the hook that Claude Code calls. The script stops when a result is not the expected one.
speed.svg has the numbers of docs/benchmarks.md. trees.svg is a drawing.
"""

import json
import os
import re
import subprocess
import tempfile
import textwrap
from html import escape
from pathlib import Path

NIGHT, BAR, EDGE = "#0d1117", "#161b22", "#30363d"
PAPER, GREY = "#e6edf3", "#9aa4b2"
MINT, RED, AMBER = "#2bd48a", "#ff7b72", "#f2b84b"
MONO = "ui-monospace,SFMono-Regular,Menlo,Consolas,'DejaVu Sans Mono',monospace"
SANS = "system-ui,-apple-system,'Segoe UI',Helvetica,Arial,sans-serif"
WIDE, SMALL = 800, 400

COMMIT = 'cz-rs commit --type fix --scope cart --subject "correct the cart total"'
# What the agent runs, how it ends, and the label for it.
SCENES = [
    ('git commit -m "feat: read orders from github"', "deny", "secret stopped"),
    ('git commit -m "fixed stuff"', "deny", "vague message refused"),
    ("git reset --hard", "deny", "work kept"),
    (COMMIT, "ok", "committed"),
    ("git push -u origin HEAD", "ask", "waits for your yes"),
]
# The tables that the README shows above rules.svg.
RULES = """[protect.main]
pull_request = true
code_owners = true
checks = ["test"]

[protect."release/*"]

[rules]
code-owner = "block"
"""

out = Path(__file__).resolve().parent
home = Path(tempfile.mkdtemp())
shop = home / "shop"
env = dict(os.environ, HOME=str(home))


def sh(command, cwd=None, check=True):
    return subprocess.run(
        ["bash", "-c", command], cwd=cwd or shop, env=env, check=check, capture_output=True, text=True
    )


def agent(command):
    """The result and the text an agent gets for a command."""
    call = {"session_id": "demo", "cwd": str(shop), "hook_event_name": "PreToolUse", "tool_name": "Bash"}
    call = json.dumps(call | {"tool_input": {"command": command}})
    hook = subprocess.run(
        ["cz-rs", "agent-hook"], input=call, cwd=shop, env=env, check=True, capture_output=True, text=True
    )
    if hook.stdout:
        answer = json.loads(hook.stdout)["hookSpecificOutput"]
        return answer["permissionDecision"], answer["permissionDecisionReason"]
    run = sh(command, check=False)
    return ("deny" if run.returncode else "ok"), (run.stdout + run.stderr).strip()


def record():
    sh("git init -q --bare -b main origin.git && git clone -q origin.git shop", cwd=home)
    sh("git config --global user.name Sam && git config --global user.email sam@example.com")
    sh("git switch -qc main && mkdir src && echo 'total = a - b' > src/cart.py && git add .")
    sh("git commit -qm 'feat: add the cart' && cz-rs setup --agent claude && git add .")
    sh("git commit -qm 'chore: connect cz-rs' && git push -qu origin main")
    sh("git switch -qc fix/cart-total")
    # Built here, so that no scanner takes this file for a leak.
    token = "ghp_" + "".join(chr(97 + i * 7 % 26) + str(i * 3 % 10) for i in range(18))
    (shop / "src/pay.py").write_text(f'key = "{token}"\n')
    sh("git add .")
    scenes = []
    for i, (command, expected, label) in enumerate(SCENES):
        if i == 1:
            sh("git rm -qf src/pay.py && mkdir -p src && echo 'total = a + b' > src/cart.py && git add .")
        result, text = agent(command)
        assert result == expected, (command, result, text)
        assert token not in text
        scenes.append(("agent", command, result, label, text))
    return scenes


def record_rules():
    """Pushes to protected branches, in a repo where Ann owns the payment code."""
    global shop
    shop = home / "store"
    assert RULES in (out.parents[1] / "README.md").read_text()
    sh("git init -q --bare -b main store.git && git clone -q store.git store", cwd=home)
    sh("git switch -qc main && mkdir -p src .github && echo 1 > src/pay.py")
    (shop / ".github/CODEOWNERS").write_text("src/pay.py ann@example.com\n")
    (shop / "cz-rs.toml").write_text(RULES)
    sh("git add . && git commit -qm 'feat: add the store' && cz-rs setup --agent claude")
    sh("git add . && git commit -qm 'chore: connect cz-rs' && git push -qu origin main")
    sh("git remote set-head origin main && git push -q origin main:release/1")
    sh("echo 2 > src/pay.py && git commit -qam 'fix(pay): refund the full amount'")
    push = "git push origin main"
    run = sh(push, check=False)
    # Git adds a line of its own about the refused push.
    said = [line for line in run.stderr.splitlines() if not line.startswith("error: failed to push")]
    assert run.returncode == 1 and len(said) == 1, run
    scenes = [("you", push, "deny", "pull request only", said[0])]
    push = "git push origin HEAD:release/1"
    result, text = agent(push)
    assert result == "deny" and "belongs to ann@example.com" in text, text
    scenes.append(("agent", push, result, "Ann decides", text))
    owners = "cz-rs owners HEAD~1"
    result, text = agent(owners)
    assert result == "ok", text
    scenes.append(("agent", owners, result, "owner found", text))
    return scenes


def svg(name, width, height, title, body, style=""):
    (out / name).write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height:.0f}" role="img">\n'
        f"<title>{escape(title)}</title>\n<style>{style}</style>\n"
        f'<rect x=".5" y=".5" width="{width - 1}" height="{height - 1:.0f}" rx="10" fill="{NIGHT}" stroke="{EDGE}"/>\n'
        f"{body}</svg>\n"
    )


def file(name, width):
    return f"{name}.svg" if width == WIDE else f"{name}-small.svg"


def text(x, y, words, fill=PAPER, size=15, more=""):
    return f'<text x="{x:.0f}" y="{y:.0f}" fill="{fill}" font-size="{size}" {more}>{escape(words)}</text>\n'


def terminal(name, heading, scenes, width, moves=False):
    """Commands and their answers. With `moves` it opens on the full result, then types it again."""
    looks = {"deny": ("✗", RED), "ok": ("✓", MINT), "ask": ("?", AMBER)}
    small = width == SMALL
    left, size, line = (34, 13, 20) if small else (76, 15, 23)
    columns = int((width - left - 14) / (size * 0.605))
    typing, pause, hold = 1.1, 1.5, 6
    total = len(scenes) * (typing + pause) + hold
    css, body, y = [f"text{{font-family:{MONO};white-space:pre}}.s{{font-family:{SANS}}}"], "", 74
    moving = []
    for i, (who, command, result, label, answer) in enumerate(scenes):
        start = i * (typing + pause)
        a, b = 100 * start / total, 100 * (start + typing) / total
        mark, colour = looks[result]
        rows = textwrap.wrap(command, columns, subsequent_indent="    ")
        body += f'<g class="c{i}">\n' + text(14 if small else 24, y, who, GREY, 12.5, 'class="s"')
        y += line if small else 0
        for row in rows:
            body += text(left, y, row, PAPER, size)
            y += line
        top = y - line * len(rows) - 17
        if moves:
            body += f'<rect class="t{i}" x="{left - 2}" y="{top}" width="{width - left - 2}" height="{line * len(rows)}" fill="{NIGHT}" opacity="0"/>\n'
        body += f'</g>\n<g class="r{i}">\n' + text(left - 20, y, mark, colour, size, 'font-weight="700"')
        for part in answer.splitlines():
            for row in textwrap.wrap(re.sub("^error: ", "", part), columns, break_on_hyphens=False):
                body += text(left, y, row, colour, size)
                y += line
        # The label goes at the end of the last line, or below it when there is no room.
        wide = 22 + 7.1 * len(label)
        if left + len(row) * size * 0.605 + 12 < width - 14 - wide:
            y -= line
        else:
            y += 3
        good = AMBER if result == "ask" else MINT
        body += f'<rect x="{width - 14 - wide:.0f}" y="{y - 16}" width="{wide:.0f}" height="22" rx="11" fill="{good}"/>\n'
        body += text(width - 14 - wide / 2, y - 1, label, NIGHT, 12.5, 'class="s" font-weight="600" text-anchor="middle"')
        body += "</g>\n"
        y += line + 16
        css.append(f"@keyframes c{i}{{0%,{a:.2f}%{{opacity:0}}{a + 0.01:.2f}%,to{{opacity:1}}}}")
        css.append(
            f"@keyframes t{i}{{0%,{a:.2f}%{{opacity:1;transform:none}}"
            f"{b:.2f}%{{opacity:1;transform:translateX({width}px)}}{b + 0.01:.2f}%,to{{opacity:0;transform:translateX({width}px)}}}}"
        )
        css.append(f"@keyframes r{i}{{0%,{b + 1:.2f}%{{opacity:0}}{b + 2:.2f}%,to{{opacity:1}}}}")
        moving += [f".{k}{i}{{animation:{k}{i} {total:.1f}s linear {hold - 1 - total:.1f}s infinite}}" for k in "ctr"]
    css.append("@media (prefers-reduced-motion:no-preference){" + "".join(moving) + "}")
    bar = f'<path d="M1 40V11A10 10 0 0 1 11 1H{width - 11}a10 10 0 0 1 10 10V40z" fill="{BAR}"/>\n'
    bar += text(14 if small else 24, 26, heading, GREY, 13, 'class="s"')
    told = "; ".join(f"{command}: {label}" for _, command, _, label, _ in scenes)
    clip = f'<clipPath id="p"><rect width="{width - 1}" height="{y}"/></clipPath>\n'
    body = clip + bar + f'<g clip-path="url(#p)">\n{body}</g>\n'
    svg(file(name, width), width, y - 12, told, body, "".join(css if moves else css[:1]))


def speed(width):
    """The numbers are from docs/benchmarks.md, "The same jobs with other tools"."""
    cells = [
        ("One commit, 20 files", "faster", " ms", 40, 256, "3 tools"),
        ("Memory for that commit", "less memory", " MiB", 5.7, 90, "3 tools"),
        ("Size of the programs", "smaller", " MB", 4.4, 50.1, "3 tools"),
        ("Secret search, 10,000 files", "faster", " ms", 157, 1706, "gitleaks"),
    ]
    columns = 2 if width == WIDE else 1
    wide, tall = width / columns, 138
    body, facts = "", []
    for i, (name, gain, unit, ours, theirs, who) in enumerate(cells):
        x, y = 24 + i % columns * wide, 36 + i // columns * tall
        times = f"{theirs / ours:.1f}x"
        body += text(x, y, name, GREY, 15)
        body += text(x, y + 40, times, MINT, 36, 'font-weight="700"')
        body += text(x + 21 * len(times) + 4, y + 40, gain, PAPER, 18, 'font-weight="600"')
        for row, (tool, value, colour) in enumerate((("cz-rs", ours, MINT), (who, theirs, "#6e7681"))):
            at = y + 68 + row * 24
            long = max(4, (wide - 190) * value / theirs)
            ink = PAPER if tool == "cz-rs" else GREY
            body += text(x, at, tool, ink, 14)
            body += f'<rect x="{x + 66:.0f}" y="{at - 13:.0f}" width="{long:.0f}" height="16" rx="3" fill="{colour}"/>\n'
            body += text(x + 74 + long, at, f"{value:,}{unit}", ink, 14)
        facts.append(f"{name}: cz-rs {ours}{unit}, {who} {theirs}{unit}")
    y = 30 + tall * len(cells) / columns
    body += text(24, y, "3 tools: lefthook, gitleaks and commitlint", GREY, 14)
    svg(file("speed", width), width, y + 22, "; ".join(facts), body, f"text{{font-family:{SANS}}}")


def trees(width):
    """Each agent in its own folder, and the branches landing on main one by one."""
    small = width == SMALL
    lanes = [("feat/login", "Claude Code"), ("fix/cart-total", "Codex"), ("docs/setup", "pi")]
    card, main, tall = (200, 356, 88) if small else (270, 720, 84)
    body = text(24, 34, "One folder per agent", GREY, 15) + text(main + 20, 34, "main", MINT, 16, 'font-weight="700" text-anchor="end"')
    bottom = 52 + tall * len(lanes)
    body += f'<path d="M{main} 48V{bottom}" stroke="{MINT}" stroke-width="5" stroke-linecap="round"/>\n'
    for i, (branch, who) in enumerate(lanes):
        y = 54 + i * tall
        mid = y + 32
        body += f'<rect x="24" y="{y}" width="{card}" height="64" rx="8" fill="{BAR}" stroke="{EDGE}"/>\n'
        body += text(40, y + 28, branch, PAPER, 16, 'class="m"')
        body += text(40, y + 50, who, GREY, 14)
        body += f'<path d="M{24 + card} {mid}H{main}" stroke="{GREY}" stroke-width="2"/>\n'
        steps = ["your yes"] if small else ["your yes", "checks pass"]
        space = (main - 24 - card) / len(steps)
        for n, step in enumerate(steps):
            long = 22 + 7.6 * len(step)
            x = 24 + card + space * (n + 0.5) - (6 if small else 0)
            fill = AMBER if step == "your yes" else MINT
            body += f'<rect x="{x - long / 2:.0f}" y="{mid - 13}" width="{long:.0f}" height="26" rx="13" fill="{fill}"/>\n'
            body += text(x, mid + 5, step, NIGHT, 14, 'font-weight="600" text-anchor="middle"')
        body += f'<circle cx="{main}" cy="{mid}" r="12" fill="{NIGHT}" stroke="{MINT}" stroke-width="3"/>\n'
        body += text(main, mid + 5, str(i + 1), PAPER, 14, 'font-weight="700" text-anchor="middle"')
    title = "Three agents work in three folders. Their branches land on main one by one."
    svg(file("trees", width), width, bottom + 20, title, body, f"text{{font-family:{SANS}}}.m{{font-family:{MONO}}}")


demo, rules = record(), record_rules()
for width in (WIDE, SMALL):
    terminal("demo", "A coding agent in a repo with cz-rs", demo, width, moves=True)
    terminal("rules", "Pushes in a repo with these rules", rules, width)
    speed(width)
    trees(width)
