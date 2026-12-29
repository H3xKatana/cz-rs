# Benchmarks

`cz-rs agent-hook` runs before every shell command of an agent. For a command that is not a commit
or a publish it takes about 0.8 ms. Starting any program on the same machine takes about 0.3 ms.

Measured on 2026-12-29 at commit `78c2ec7`: Intel Core Ultra 9 275HX, WSL2 (Linux 6.18), Docker 29.10
limited to 4 CPUs and 1 GB, git 2.39.5, rustc 1.100.1, release build.

## Results

Times are medians of 20 runs in milliseconds, with the middle half of the runs in brackets.

### Agent hook

| Command the agent runs | Time | git processes |
| --- | ---: | ---: |
| `ls -la src` | 0.81 (0.77 to 0.90) | 0 |
| `git status` | 0.88 (0.87 to 0.93) | 0 |
| `git commit -m x`, refused | 0.84 (0.82 to 0.93) | 0 |
| `cz-rs commit ...` | 9.24 (9.09 to 9.54) | 12 |
| `git push`, needs a person | 7.76 (7.49 to 8.16) | 10 |

Passing `git status` through `cz-rs status` takes 1.66 ms, plain `git status` 1.07 ms.

Long commands: 4,000 repeated units (40 to 76 kB) take 2.8 to 4.9 ms and at most 7.2 MiB. From
1,000 to 2,000 to 4,000 units the time never grows faster than the input.

### Checks and commits

"Hooks" means that `cz-rs setup` installed the git hooks. The last column counts git processes.

| Repo and command | Time | git processes |
| --- | ---: | ---: |
| **Small**: 20 files, 1 staged | | |
| `git commit`, no hooks | 1.14 (1.12 to 1.21) | 1 |
| `cz-rs check` | 14.27 (13.39 to 14.83) | 18 |
| `cz-rs pre-commit` | 13.05 (12.67 to 13.67) | 17 |
| `git commit`, hooks | 23.38 (22.36 to 24.85) | 26 |
| `cz-rs commit`, hooks | 46.42 (44.93 to 49.53) | 52 |
| **Medium**: 10,000 files, 1 staged | | |
| `git commit`, no hooks | 5.29 (4.99 to 5.49) | 1 |
| `cz-rs check` | 21.72 (20.88 to 22.39) | 18 |
| `cz-rs pre-commit` | 15.77 (15.32 to 16.50) | 17 |
| `git commit`, hooks | 31.19 (29.96 to 32.46) | 26 |
| `cz-rs commit`, hooks | 56.92 (56.56 to 60.21) | 52 |
| **Many files**: 1,000 files, 1,000 staged | | |
| `git commit`, no hooks | 9.02 (8.82 to 9.27) | 1 |
| `cz-rs check` | 37.60 (36.99 to 38.62) | 18 |
| `cz-rs pre-commit` | 37.41 (36.98 to 38.87) | 17 |
| `git commit`, hooks | 55.91 (52.74 to 57.18) | 26 |
| `cz-rs commit`, hooks | 104.51 (101.08 to 106.18) | 52 |
| **Large diff**: 100 files staged, 100,000 added lines | | |
| `git commit`, no hooks | 16.80 (16.33 to 18.42) | 1 |
| `cz-rs check` | 98.23 (97.19 to 100.44) | 18 |
| `cz-rs pre-commit` | 99.74 (97.86 to 101.45) | 17 |
| `git commit`, hooks | 107.15 (106.39 to 108.23) | 26 |
| `cz-rs commit`, hooks | 221.90 (211.18 to 251.54) | 52 |

cz-rs is not free. In a small repo the git hooks add about 22 ms to a `git commit`. `cz-rs commit`
with those hooks takes about 45 ms more than a `git commit` without them.

It was faster on 2026-12-28 at `1657e6c`, before later features: `cz-rs commit` with hooks took
27.5 ms and 32 git processes in the small repo.

Peak memory of any process in a run is 5.1 MiB for the agent hook when it starts no git, and up to
7.2 MiB for the rest. The binary has 4.41 MB.

### npm tools, small repo, 20 runs

Node 22.24.0, git-cz 4.9.0, commitlint 21.3.0 with `config-conventional`.

| Job | Median | Peak MiB |
| --- | ---: | ---: |
| Check one message: `cz-rs commit-msg` | 7.32 (6.63 to 7.87) | 5.6 |
| Check one message: `commitlint --edit` | 240.11 (225.36 to 261.96) | 91.6 |
| Commit without git hooks: `cz-rs commit` | 30.46 (27.91 to 32.75) | 5.6 |
| Commit without git hooks: `git-cz --non-interactive` | 65.77 (64.20 to 68.05) | 56.4 |

The jobs are close, not equal. commitlint has more message rules and loads its config as
JavaScript. git-cz only builds the message, while `cz-rs commit` also scans the change. Both npm
tools start Node each time, and they are called directly here, without `npx` or Husky.
`commitizen` is left out: its prompt needs a person.

### The same jobs with other tools

Measured on 2026-12-29 with `dev/bench/peers.sh`: lefthook 2.3.3, gitleaks 8.30.1 and commitlint 21.3.0
with `config-conventional`, medians of 20 runs. lefthook runs one job that does nothing. In the second
row it also runs gitleaks on the staged files and commitlint on the message. `cz-rs` runs the same
job and checks the message, the author, the files and secrets.

| One `git commit`, 1 file of 40 lines | 20 files | Peak MiB | 10,000 files | Peak MiB |
| --- | ---: | ---: | ---: | ---: |
| lefthook, 1 job, no checks | 12 ms | | 24 ms | |
| lefthook, 1 job, gitleaks and commitlint | 256 ms | 90 | 277 ms | 90 |
| `cz-rs`, 1 job and its own checks | 40 ms | 5.7 | 61 ms | 6.9 |

| Look for secrets | `cz-rs` | Peak MiB | gitleaks | Peak MiB |
| --- | ---: | ---: | ---: | ---: |
| All of 10,000 files: `scan`, `gitleaks dir` | 157 ms | 6.1 | 1,706 ms | 102 |
| 40 staged lines in 10,000 files: `pre-commit`, `gitleaks git --staged` | 16 ms | 6.5 | 26 ms | 36 |
| 100,000 staged lines | 95 ms | 5.6 | 597 ms | 62 |

| Program | MB |
| --- | ---: |
| `cz-rs` | 4.4 |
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
- Other work ran on the machine: load average 3 to 8 on 24 CPUs. The first of three runs of `just bench`
  took up to twice as long, also for programs that are not ours, so the last one is shown. Compare
  within a table, not between tables.
- Files are in the disk cache. The first run is not counted.
- The repos are generated, with short source lines, and one commit of history.
- `git commit` with no hooks was measured with automatic maintenance off.
- Every run must exit with 0 and print what is expected, and every commit must exist. The script
  stops otherwise.
- Peak memory is that of the largest single process, not the sum.
