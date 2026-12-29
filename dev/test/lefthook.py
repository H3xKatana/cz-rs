"""Compares which commands run with lefthook alone, with lefthook behind our hooks, and after
`cz-rs import`. Runs in the sandbox, started by dev/test/lefthook.sh."""

import os, pathlib, pty, subprocess, sys, tempfile, time

# Shaped like public configurations, with the tools replaced by `rec`, which writes down its call.
CONFIGS = {
    "commands": """
pre-commit:
  parallel: true
  commands:
    eslint:
      glob: '*.{js,ts,tsx,mjs}'
      exclude: ['website/**']
      run: rec eslint {staged_files}
      stage_fixed: true
    typecheck:
      run: rec typecheck
    ruby:
      glob: '*.rb'
      run: rec ruby {staged_files}
commit-msg:
  commands:
    commitlint:
      run: rec commitlint {1}
pre-push:
  commands:
    test:
      run: rec test
    pushed:
      glob: '*.js'
      run: rec pushed {push_files}
""",
    "groups": """
pre-commit:
  jobs:
    - name: fix
      group:
        jobs:
          - name: generate
            run: rec generate $USERNAME
            env: {USERNAME: example}
            stage_fixed: true
          - run: rec fmt "$KIND"
            env: {KIND: a b}
    - name: web
      root: website/
      glob: '*.{ts,js}'
      run: rec web && rec "$(basename "$PWD")"
    - name: none
      root: missing/
      glob: '*.js'
      run: rec none
""",
    "scripts": """
source_dir: tools/hooks
pre-commit:
  scripts:
    "check.sh":
      runner: bash
commit-msg:
  scripts:
    "message.sh":
      runner: bash
""",
    "skips": """
pre-commit:
  exclude: ['*.md']
  jobs:
    - {name: off, run: rec off, skip: true}
    - {name: merge, run: rec merge, skip: [merge, rebase], timeout: 1m30s}
    - {name: docs, run: 'rec docs {staged_files}', glob: '*.md'}
    - {name: all, run: 'rec all {staged_files}'}
    - {name: deep, run: 'rec deep {staged_files}', glob: 'src/**/*.js'}
    - {name: braces, run: 'rec braces {staged_files}', glob: '{src,website}/*.{js,ts}'}
""",
    # `import` leaves out the jobs that start with only-lefthook, and says so.
    "quoted": """
pre-commit:
  jobs:
    - {name: script, run: "bash -c 'rec only-lefthook {staged_files}'", glob: '*.js'}
    - {name: double, run: 'rec double "{staged_files}"', glob: '*.js'}
    - {name: single, run: "rec single '{staged_files}'", glob: '*.js'}
    - {name: inner, run: 'test -n "$(rec inner {staged_files}; echo x)"', glob: '*.js'}
""",
    "toml": """
[pre-commit.commands.lint]
run = "rec lint {staged_files}"
glob = ["*.js", "*.rb"]
""",
}

FILES = ["a.js", "with space.ts", "b.md", "src/x.js", "src/deep/y.js", "website/z.ts"]


class World:
    def __init__(self, name, config):
        self.dir = pathlib.Path(tempfile.mkdtemp())
        self.repo = self.dir / "repo"
        self.log = self.dir / "log"
        (self.dir / "bin").mkdir()
        rec = self.dir / "bin/rec"
        rec.write_text(
            "#!/usr/bin/env python3\nimport os, sys\n"
            "names = [a[2:] if a.startswith('./') else a for a in sys.argv[2:]]\n"
            "names = ['MSG' if 'COMMIT_EDITMSG' in n else n for n in names]\n"
            "open(os.environ['LOG'], 'a').write(repr([sys.argv[1]] + sorted(names)) + '\\n')\n"
        )
        rec.chmod(0o755)
        path = f"{self.dir}/bin:/lefthook:{os.environ['PATH']}"
        self.env = {**os.environ, "HOME": str(self.dir), "PATH": path, "LOG": str(self.log)}
        self.repo.mkdir()
        self.run("git init -q -b main .; git config user.name T; git config user.email t@example.com")
        self.run("git init -q --bare ../origin.git; git remote add origin ../origin.git")
        self.write("lefthook." + ("toml" if name == "toml" else "yml"), config)
        self.write("tools/hooks/pre-commit/check.sh", "rec check\n")
        self.write("tools/hooks/commit-msg/message.sh", 'rec message "$1"\n')
        self.run("git add .; git commit -qm 'chore: start'; git push -q origin main")

    def write(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def run(self, line, check=True):
        done = subprocess.run(
            ["sh", "-c", line], cwd=self.repo, env=self.env, capture_output=True, text=True, stdin=subprocess.DEVNULL
        )
        if check and done.returncode:
            sys.exit(f"{line}\n{done.stdout}{done.stderr}")
        return done.stdout + done.stderr

    def approve(self):
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(self.repo)
            os.execvpe("cz-rs", ["cz-rs", "approve"], self.env)
        shown, asked = b"", False
        while True:
            try:
                part = os.read(fd, 4096)
            except OSError:
                break
            if not part:
                break
            shown += part
            if not asked and b"Allow these jobs" in shown:
                asked = True
                os.write(fd, b"y\r")
        os.waitpid(pid, 0)
        assert b"ok accepted" in shown, shown.decode()

    def use(self):
        """A commit and a push, then what ran."""
        for name in FILES:
            self.write(name, "text\n")
        self.run("git add .; git commit -qm 'fix: change the text'; git push -q origin main")
        return sorted(self.log.read_text().splitlines()) if self.log.exists() else []


failed = False
for name, config in CONFIGS.items():
    alone = World(name, config)
    alone.run("lefthook install")
    expected = alone.use()

    behind = World(name, config)
    behind.run("lefthook install; cz-rs setup --agent claude; test -f .git/hooks/pre-commit.lefthook")
    behind.write(".git/info/exclude", ".claude\n")
    chained = behind.use()
    # lefthook writes its hooks again after its configuration changed. Ours must stay in front.
    time.sleep(1.1)
    main = next(behind.repo.glob("lefthook.*"))
    main.write_text(main.read_text().replace("rec ", "rec new-", 1))
    behind.write("a.js", "again\n")
    behind.run("git add .; git commit -qm 'fix: change it once more'")
    front = "installed by cz-rs" in (behind.repo / ".git/hooks/pre-commit").read_text()
    stale = list(behind.repo.glob(".git/hooks/*.old"))
    behind.run("cz-rs setup --undo; grep -q LEFTHOOK .git/hooks/pre-commit")

    moved = World(name, config)
    moved.run("cz-rs import > cz-rs.toml 2> ../left; git rm -q --cached lefthook.*; rm lefthook.*")
    moved.run("git add cz-rs.toml; git commit -qm 'chore: move the jobs'; cz-rs setup --agent claude")
    moved.write(".git/info/exclude", ".claude\n")
    moved.approve()
    imported = moved.use()

    portable = [call for call in expected if "only-lefthook" not in call]
    told = portable == expected or "script: whole job" in (moved.dir / "left").read_text()
    good = expected and expected == chained and portable == imported and told and front and not stale
    failed |= not good
    print("ok" if good else "FAILED", name, f"{len(expected)} calls")
    if not good or "-v" in sys.argv:
        print(" alone   ", *expected, sep="\n   ")
        print(" behind  ", *chained, sep="\n   ")
        print(" imported", *imported, sep="\n   ")
        print(f" ours in front: {front}, left over: {stale}")
        print((moved.repo / "cz-rs.toml").read_text(), (moved.dir / "left").read_text())
sys.exit(failed)
