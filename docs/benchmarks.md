# Benchmarks

`cz-rs agent-hook` runs before every shell command of an agent. For a command that is not a commit
or a publish it takes about 0.8 ms. Starting any program on the same machine takes about 0.3 ms.

Measured on 2026-12-29 at commit `22e72ff`, the code of 0.2.1: Intel Core Ultra 9 275HX, WSL2 (Linux 6.18), Docker 29.10
limited to 4 CPUs and 1 GB, git 2.39.5, rustc 1.100.1, release build.

## Results

Times are medians of 20 runs in milliseconds, with the middle half of the runs in brackets.

### Agent hook

| Command the agent runs | Time | git processes |
| --- | ---: | ---: |
| `ls -la src` | 0.81 (0.75 to 0.82) | 0 |
| `git status` | 0.82 (0.78 to 0.86) | 0 |
| `git commit -m x`, refused | 0.84 (0.82 to 0.88) | 0 |
| `cz-rs commit ...` | 5.10 (4.86 to 5.30) | 5 |
| `git push`, needs a person | 5.92 (5.80 to 6.18) | 7 |

Passing `git status` through `cz-rs status` takes 1.57 ms, plain `git status` 1.02 ms.

Long commands: 4,000 repeated units (40 to 76 kB) take 3.1 to 4.9 ms and at most 7.1 MiB. From
1,000 to 2,000 to 4,000 units the time never grows faster than the input.

### Checks and commits

"Hooks" means that `cz-rs setup` installed the git hooks. The last column counts git processes.

| Repo and command | Time | git processes |
| --- | ---: | ---: |
| **Small**: 20 files, 1 staged | | |
| `git commit`, no hooks | 1.25 (1.18 to 1.31) | 1 |
| `cz-rs check` | 12.60 (12.27 to 13.20) | 16 |
| `cz-rs pre-commit` | 12.23 (11.28 to 12.48) | 14 |
| `git commit`, hooks | 17.88 (16.95 to 18.22) | 20 |
| `cz-rs commit`, hooks | 39.64 (37.11 to 42.22) | 44 |
| **Medium**: 10,000 files, 1 staged | | |
| `git commit`, no hooks | 5.14 (4.92 to 5.36) | 1 |
| `cz-rs check` | 19.24 (18.82 to 19.87) | 16 |
| `cz-rs pre-commit` | 13.07 (12.84 to 13.32) | 14 |
| `git commit`, hooks | 25.92 (25.02 to 27.12) | 20 |
| `cz-rs commit`, hooks | 53.93 (52.89 to 58.09) | 44 |
| **Many files**: 1,000 files, 1,000 staged | | |
| `git commit`, no hooks | 10.20 (9.75 to 11.18) | 1 |
| `cz-rs check` | 41.76 (40.49 to 43.66) | 16 |
| `cz-rs pre-commit` | 38.17 (36.64 to 39.30) | 14 |
| `git commit`, hooks | 45.84 (44.35 to 47.30) | 20 |
| `cz-rs commit`, hooks | 90.11 (88.14 to 93.48) | 44 |
| **Large diff**: 100 files staged, 100,000 added lines | | |
| `git commit`, no hooks | 7.95 (7.59 to 8.15) | 1 |
| `cz-rs check` | 101.91 (99.38 to 104.94) | 16 |
| `cz-rs pre-commit` | 96.74 (93.70 to 100.74) | 14 |
| `git commit`, hooks | 105.87 (104.15 to 108.09) | 20 |
| `cz-rs commit`, hooks | 229.18 (209.76 to 261.33) | 44 |

cz-rs is not free. In a small repo the git hooks add about 17 ms to a `git commit`. `cz-rs commit`
with those hooks takes about 38 ms more than a `git commit` without them.

It was faster on 2026-12-28 at `1657e6c`, before later features: `cz-rs commit` with hooks took
27.5 ms and 32 git processes in the small repo.

### Compared with 0.2.0

Medians of 30 runs that alternate between `36fc2a9`, the code of 0.2.0, and `22e72ff`, the code of 0.2.1. `git commit` without
hooks, the control, took 1.10 and 1.12 ms. A second round gave the same result.

| Command, repo of 20 files | 0.2.0 | 0.2.1 | git processes |
| --- | ---: | ---: | ---: |
| `cz-rs commit` with git hooks | 42.1 ms | 36.3 ms | 52 to 44 |
| `git commit` with git hooks | 21.7 ms | 18.0 ms | 26 to 20 |
| Check before an agent's `cz-rs commit` | 9.2 ms | 4.6 ms | 12 to 5 |
| Check before an agent's `git commit` with a good message | 21.9 ms | 10.7 ms | 32 to 14 |
| Check one message | 6.0 ms | 4.3 ms | 8 to 5 |

With 10,000 files `cz-rs commit` took 6 to 10% less time. A refused command outside a normal repo starts
2 git processes instead of 1, about 1 ms more. In a repo with a line break in its path `pre-commit` starts 4 more.
The rows for `git commit` before an agent and for one message come from a script that is not in the repo.

Peak memory of any process in a run is 5.1 MiB for the agent hook when it starts no git, and up to
7.1 MiB for the rest. The binary has 4.47 MB.

### npm tools, small repo, 20 runs

Node 22.24.0, git-cz 4.9.0, commitlint 21.3.0 with `config-conventional`.

| Job | Median | Peak MiB |
| --- | ---: | ---: |
| Check one message: `cz-rs commit-msg` | 5.02 (4.75 to 5.24) | 5.6 |
| Check one message: `commitlint --edit` | 209.15 (202.71 to 214.26) | 89.4 |
| Commit without git hooks: `cz-rs commit` | 20.90 (20.31 to 21.61) | 5.6 |
| Commit without git hooks: `git-cz --non-interactive` | 62.58 (61.86 to 64.15) | 56.4 |

The jobs are close, not equal. commitlint has more message rules and loads its config as
JavaScript. git-cz only builds the message, while `cz-rs commit` also scans the change. Both npm
tools start Node each time, and they are called directly here, without `npx` or Husky.
`commitizen` is left out: its prompt needs a person.

### The same jobs with other tools

Measured on 2026-12-29 with `dev/bench/peers.sh`: lefthook 2.3.3, gitleaks 8.30.1 and commitlint 21.3.0
with `config-conventional`, medians of 20 runs. lefthook runs one job that does nothing. In the second
row it also runs gitleaks on the staged files and commitlint on the message. `cz-rs` runs the same
job and checks the message, the author, the files and secrets. The commits were measured again at `22e72ff`.
The search for secrets was not: other work on the machine disturbed those rows, so they are from `78c2ec7`.

| One `git commit`, 1 file of 40 lines | 20 files | Peak MiB | 10,000 files | Peak MiB |
| --- | ---: | ---: | ---: | ---: |
| lefthook, 1 job, no checks | 14 ms | | 25 ms | |
| lefthook, 1 job, gitleaks and commitlint | 270 ms | 91 | 297 ms | 90 |
| `cz-rs`, 1 job and its own checks | 36 ms | 5.7 | 54 ms | 6.9 |

| Look for secrets | `cz-rs` | Peak MiB | gitleaks | Peak MiB |
| --- | ---: | ---: | ---: | ---: |
| All of 10,000 files: `scan`, `gitleaks dir` | 157 ms | 6.1 | 1,706 ms | 102 |
| 40 staged lines in 10,000 files: `pre-commit`, `gitleaks git --staged` | 16 ms | 6.5 | 26 ms | 36 |
| 100,000 staged lines | 95 ms | 5.6 | 597 ms | 62 |

| Program | MB |
| --- | ---: |
| `cz-rs` | 4.5 |
| lefthook | 15.1 |
| gitleaks | 23.3 |
| commitlint, without Node.js | 11.7 |

The work is close, not equal. lefthook alone is the faster hook runner. gitleaks has 222 rules and
takes your own regular expressions, commitlint has more message rules, and `cz-rs` checks files and
the author, which the others do not. What each scanner finds is in
[SPEC-leaks](specs/SPEC-leaks.md#measured). The `cz-rs` commit is slower than in the table
"Checks and commits" because it also runs a job.

### Text an agent sends and reads

Tokens are estimated as characters divided by 4, for the command sent plus the output read. No
tokenizer was used. The frame around a tool call is not counted, so each extra call costs more
than shown.

| Case | Calls | Sent | Read | Tokens, about |
| --- | ---: | ---: | ---: | ---: |
| Good message, `git commit` + commitlint | 1 | 41 | 107 | 37 |
| Good message, `cz-rs commit` | 1 | 56 | 36 | 23 |
| Bad message, then corrected, `git commit` + commitlint | 2 | 68 | 341 | 102 |
| Bad message, then corrected, `cz-rs commit` | 2 | 103 | 164 | 67 |
| `git commit` refused by the guard, then `cz-rs commit` | 2 | 83 | 116 | 50 |
| Message with a body, a project hook fails once, `git commit` | 2 | 262 | 126 | 97 |
| Message with a body, a project hook fails once, `cz-rs commit --retry` | 2 | 170 | 125 | 74 |

These are short messages and one file. `git commit -q` prints nothing on success, which is less
than `cz-rs` prints. The project hook prints one line; longer hook output costs the same in both.

## What made it slow

At `9a329d0`, `cz-rs commit` with hooks took 1.7 s for 1,000 staged files and started git 2,049 times.
Starting git was most of the time, and scanning was most of it on large diffs.

- Each staged file started its own `git cat-file`.
- Git compared all tracked files, not only the staged ones, with `.gitignore`.
- Settings, paths and refs were asked for one by one, some of them twice.
- Each added line was searched for 20 token prefixes and 8 names of secrets.

Later features brought back 20 git processes. At `22e72ff` one git process names all folders of a repo, and the
agent hook loads the settings of a repo once.

`cz-rs commit` with hooks still checks the change twice, once itself and once in the `pre-commit`
hook. Skipping one needs a signal that an agent could fake, so both stay.

The release profile did not change. These were tried on an older version of 1.71 MB. `opt-level = "s"` saves 0.33 MB and makes the large diff 17%
slower. `panic = "abort"` saves 0.14 MB, changes no time, and skips all cleanup
after a crash, such as resetting the terminal. `opt-level = 2` changes nothing.

## Run it again

```sh
just bench
dev/bench/compare.sh
dev/bench/peers.sh
```

The first script takes about 30 seconds. `just bench --only hook` or `--only medium` runs one
part, `--runs` sets the number of runs. To compare two builds, copy each `cz-rs` to its own folder inside the
sandbox volume and pass `--bin before=<folder> --bin after=<folder>`. `compare.sh` builds an image
with the npm tools first, and `peers.sh` one with lefthook and gitleaks too. Only those steps use the
network. `peers.sh` needs `dev/cargo.sh build --release` first.

## Limits of these numbers

- One machine, one git version, inside Docker on WSL2. Starting a process costs more on macOS and
  Windows, which were not measured. Expect other times there, but the same process counts.
- Other work ran on the machine: load average 1 to 12 on 24 CPUs. In two of three runs of `peers.sh`
  the programs that are not ours took up to 1.6 times as long too, so the last one is shown. Compare
  within a table, not between tables.
- Files are in the disk cache. The first run is not counted.
- The repos are generated, with short source lines, and one commit of history.
- `git commit` with no hooks was measured with automatic maintenance off.
- Every run must exit with 0 and print what is expected, and every commit must exist. The script
  stops otherwise.
- Peak memory is that of the largest single process, not the sum.
