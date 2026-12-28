# Benchmarks

`cz-rs agent-hook` runs before every shell command of an agent. For a command that is not a commit
or a publish it takes about 0.6 ms. Starting any program on the same machine takes about 0.3 ms.

Measured on 2026-12-28: Intel Core Ultra 9 275HX, WSL2 (Linux 6.18), Docker 29.10 limited to 4 CPUs
and 1 GB, git 2.39.5, rustc 1.100.1, release build. "Before" is commit `9a329d0`, "after" is `1657e6c`.

## Results

Times are medians in milliseconds, with the middle half of the runs in brackets.

### Agent hook, 20 runs

| Command the agent runs | Before | After | git processes |
| --- | ---: | ---: | ---: |
| `ls -la src` | 0.58 (0.56 to 0.66) | 0.62 (0.58 to 0.65) | 0 |
| `git status` | 0.60 (0.57 to 0.62) | 0.62 (0.60 to 0.63) | 0 |
| `git commit -m x`, refused | 0.62 (0.58 to 0.71) | 0.62 (0.61 to 0.66) | 0 |
| `cz-rs commit ...` | 5.17 (4.80 to 5.47) | 4.72 (4.35 to 5.17) | 6 to 5 |
| `git push`, needs a person | 4.16 (3.98 to 4.45) | 4.22 (4.03 to 4.45) | 5 |

Only the `cz-rs commit` row changed: one git process less. The first two were slow in an older version:
at `bdfc94b` they took about 2.9 ms and three git processes, because the hook loaded its config for
every command. Passing `git status` through `cz-rs status` takes 1.63 ms, plain `git status` 1.09 ms.

Long commands: 4,000 repeated units (40 to 76 kB) take 1.3 to 2.1 ms and at most 5.3 MiB. From
1,000 to 2,000 to 4,000 units the time never grows faster than the input. Many heredocs on one
line did before: 0.86, 1.40, 3.19 ms. Now they take 0.78, 1.04, 1.61 ms.

### Checks and commits

Runs: 20 for the first two repos, 6 for many files, 12 for the large diff. "Hooks" means that
`cz-rs setup` installed the git hooks. The last column counts git processes.

| Repo and command | Before | After | git processes |
| --- | ---: | ---: | ---: |
| **Small**: 20 files, 1 staged | | | |
| `git commit`, no hooks | | 1.06 (1.02 to 1.16) | 1 |
| `cz-rs check` | 13.4 (13.1 to 14.6) | 10.1 (9.36 to 10.7) | 18 to 12 |
| `cz-rs pre-commit` | 11.9 (11.2 to 13.2) | 9.07 (8.50 to 9.67) | 14 to 10 |
| `git commit`, hooks | 21.4 (20.6 to 22.2) | 14.9 (14.6 to 15.6) | 25 to 16 |
| `cz-rs commit`, hooks | 40.3 (39.2 to 41.1) | 27.5 (26.8 to 27.9) | 51 to 32 |
| **Medium**: 10,000 files, 1 staged | | | |
| `git commit`, no hooks | | 6.41 (5.92 to 6.99) | 1 |
| `cz-rs check` | 37.0 (36.3 to 38.0) | 19.6 (19.1 to 21.0) | 18 to 12 |
| `cz-rs pre-commit` | 27.4 (26.4 to 29.1) | 12.1 (11.5 to 12.9) | 14 to 10 |
| `git commit`, hooks | 38.7 (37.4 to 41.0) | 23.2 (22.3 to 23.7) | 25 to 16 |
| `cz-rs commit`, hooks | 72.7 (71.4 to 74.5) | 37.0 (36.3 to 39.1) | 51 to 32 |
| **Many files**: 1,000 files, 1,000 staged | | | |
| `git commit`, no hooks | | 9.23 (9.00 to 9.55) | 1 |
| `cz-rs check` | 904 (854 to 943) | 38.4 (37.2 to 39.4) | 1017 to 12 |
| `cz-rs pre-commit` | 892 (852 to 914) | 36.5 (35.4 to 37.3) | 1013 to 10 |
| `git commit`, hooks | 852 (849 to 876) | 42.8 (42.6 to 44.0) | 1024 to 16 |
| `cz-rs commit`, hooks | 1,734 (1,713 to 1,743) | 85.2 (82.1 to 89.9) | 2049 to 32 |
| **Large diff**: 100 files staged, 100,000 added lines | | | |
| `git commit`, no hooks | | 14.3 (14.0 to 14.8) | 1 |
| `cz-rs check` | 245 (243 to 248) | 60.1 (59.8 to 60.8) | 117 to 12 |
| `cz-rs pre-commit` | 243 (238 to 246) | 56.3 (56.0 to 56.7) | 113 to 10 |
| `git commit`, hooks | 256 (251 to 259) | 66.0 (65.4 to 67.2) | 124 to 16 |
| `cz-rs commit`, hooks | 506 (500 to 524) | 128 (127 to 129) | 249 to 32 |

cz-rs is not free. In a small repo the git hooks add about 14 ms to a `git commit`. `cz-rs commit`
with those hooks takes about 26 ms more than a `git commit` without them.

Peak memory of any process in a run is 3.7 MiB for the agent hook when it starts no git, and 4.4 to
6.9 MiB for the rest. It did not change. The binary went from 2.44 MB to 2.46 MB.

### npm tools, small repo, 20 runs

Node 22.24.0, git-cz 4.9.0, commitlint 21.3.0 with `config-conventional`.

| Job | Median | Peak MiB |
| --- | ---: | ---: |
| Check one message: `cz-rs commit-msg` | 5.19 (4.48 to 5.61) | 4.4 |
| Check one message: `commitlint --edit` | 239.90 (234.11 to 247.26) | 90.4 |
| Commit without git hooks: `cz-rs commit` | 14.06 (13.56 to 14.96) | 4.6 |
| Commit without git hooks: `git-cz --non-interactive` | 79.04 (72.73 to 83.98) | 56.4 |

The jobs are close, not equal. commitlint has more message rules and loads its config as
JavaScript. git-cz only builds the message, while `cz-rs commit` also scans the change. Both npm
tools start Node each time, and they are called directly here, without `npx` or Husky.
`commitizen` is left out: its prompt needs a person.

### Text an agent sends and reads

Tokens are estimated as characters divided by 4, for the command sent plus the output read. No
tokenizer was used. The frame around a tool call is not counted, so each extra call costs more
than shown.

| Case | Calls | Sent | Read | Tokens, about |
| --- | ---: | ---: | ---: | ---: |
| Good message, `git commit` + commitlint | 1 | 41 | 107 | 37 |
| Good message, `cz-rs commit` | 1 | 56 | 36 | 23 |
| Bad message, then corrected, `git commit` + commitlint | 2 | 68 | 341 | 102 |
| Bad message, then corrected, `cz-rs commit` | 2 | 103 | 90 | 48 |
| `git commit` refused by the guard, then `cz-rs commit` | 2 | 83 | 151 | 59 |
| Message with a body, a project hook fails once, `git commit` | 2 | 262 | 126 | 97 |
| Message with a body, a project hook fails once, `cz-rs commit --retry` | 2 | 170 | 125 | 74 |

These are short messages and one file. `git commit -q` prints nothing on success, which is less
than `cz-rs` prints. The project hook prints one line; longer hook output costs the same in both.

## What made it slow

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
benches/compare.sh
```

The first script takes about 30 seconds. `just bench --only hook` or `--only medium` runs one
part, `--runs` sets the number of runs. To compare two builds, copy each `cz-rs` to its own folder inside the
sandbox volume and pass `--bin before=<folder> --bin after=<folder>`. `compare.sh` builds an image
with the npm tools first; only that step uses the network.

## Limits of these numbers

- One machine, one git version, inside Docker on WSL2. Starting a process costs more on macOS and
  Windows, which were not measured. Expect other times there, but the same process counts.
- Other work ran on the machine: load average 3 to 7 on 24 CPUs. Runs of both builds alternate, so
  both see the same noise. Compare within a table, not between tables.
- Files are in the disk cache. The first run is not counted.
- The repos are generated, with short source lines, and one commit of history.
- `git commit` with no hooks was measured with automatic maintenance off.
- Every run must exit with 0 and print what is expected, and every commit must exist. The script
  stops otherwise.
- Peak memory is that of the largest single process, not the sum.
