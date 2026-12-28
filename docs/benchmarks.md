# Benchmarks

`cz-rs agent-hook` runs before every shell command of an agent. For a command that is not a commit
or a publish it takes about 0.6 ms. Starting any program on the same machine takes about 0.3 ms.

Measured on 2026-12-28: Intel Core Ultra 9 275HX, WSL2 (Linux 6.18), Docker 29.10 limited to 4 CPUs
and 1 GB, git 2.39.5, rustc 1.100.1, release build. "Before" is commit `bdfc94b`, "after" is `7738cef`.

## Results

Times are medians in milliseconds, with the middle half of the runs in brackets.

### Agent hook, 20 runs

| Command the agent runs | Before | After | git processes |
| --- | ---: | ---: | ---: |
| `ls -la src` | 2.77 (2.65 to 2.93) | 0.59 (0.55 to 0.61) | 3 to 0 |
| `git status` | 3.17 (2.84 to 3.93) | 0.65 (0.55 to 0.72) | 3 to 0 |
| `git commit -m x`, refused | 0.55 (0.52 to 0.63) | 0.54 (0.52 to 0.62) | 0 |
| `cz-rs commit ...` | 3.55 (3.40 to 3.69) | 3.49 (3.33 to 3.64) | 4 |
| `git push`, needs a person | 3.50 (3.18 to 3.69) | 3.56 (3.38 to 3.68) | 4 |

The last three did not change beyond the noise.

Long commands: 4,000 repeated units (40 to 76 kB) take 1.0 to 2.0 ms and at most 5.0 MiB. From
1,000 to 2,000 to 4,000 units the time never grows faster than the input. Many heredocs on one
line did before: 0.88, 1.43, 3.20 ms. Now they take 0.82, 1.04, 1.64 ms.

### Checks and commits

Runs: 20 for the first two repos, 7 for many files, 12 for the large diff. "Hooks" means that
`cz-rs setup` installed the git hooks. The last column counts git processes after the change.

| Repo and command | Before | After | git |
| --- | ---: | ---: | ---: |
| **Small**: 20 files, 1 staged | | | |
| `git commit`, no hooks | | 1.19 (1.10 to 1.23) | 1 |
| `cz-rs check` | 10.09 (9.92 to 10.42) | 7.06 (6.79 to 7.20) | 9 |
| `cz-rs pre-commit` | 8.83 (8.53 to 9.12) | 6.24 (5.98 to 6.44) | 8 |
| `git commit`, hooks | 18.33 (18.03 to 18.97) | 12.85 (12.47 to 13.17) | 13 |
| `cz-rs commit`, hooks | 35.50 (35.20 to 35.63) | 23.27 (22.40 to 23.90) | 27 |
| **Medium**: 10,000 files, 1 staged | | | |
| `git commit`, no hooks | | 4.87 (4.75 to 5.32) | 1 |
| `cz-rs check` | 28.47 (27.17 to 30.42) | 13.21 (12.80 to 13.76) | 9 |
| `cz-rs pre-commit` | 23.80 (22.74 to 25.25) | 9.09 (8.89 to 9.37) | 8 |
| `git commit`, hooks | 38.64 (37.61 to 40.46) | 20.41 (19.44 to 21.77) | 13 |
| `cz-rs commit`, hooks | 77.72 (73.67 to 78.87) | 36.73 (36.05 to 38.41) | 27 |
| **Many files**: 1,000 files, 1,000 staged | | | |
| `git commit`, no hooks | | 11.30 (10.24 to 13.74) | 1 |
| `cz-rs check` | 904 (895 to 910) | 39 (37 to 41) | 9 |
| `cz-rs pre-commit` | 926 (907 to 1,075) | 40 (38 to 44) | 8 |
| `git commit`, hooks | 1,417 (1,399 to 1,532) | 75 (73 to 79) | 13 |
| `cz-rs commit`, hooks | 2,345 (2,265 to 2,625) | 120 (114 to 138) | 27 |
| **Large diff**: 100 files staged, 100,000 added lines | | | |
| `git commit`, no hooks | | 16.80 (16.41 to 17.26) | 1 |
| `cz-rs check` | 229 (219 to 251) | 69 (65 to 74) | 9 |
| `cz-rs pre-commit` | 204 (201 to 205) | 58 (58 to 60) | 8 |
| `git commit`, hooks | 226 (222 to 228) | 76 (76 to 79) | 13 |
| `cz-rs commit`, hooks | 434 (432 to 446) | 138 (138 to 140) | 27 |

cz-rs is not free. In a small repo the git hooks add about 12 ms to a `git commit`. `cz-rs commit`
with those hooks takes about 22 ms more than a `git commit` without them.

Peak memory of any process in a run is 3.3 to 3.5 MiB for the agent hook and 4.5 to 6.8 MiB for
the rest. It did not change. The binary went from 1.67 MB to 1.71 MB.

### npm tools, small repo, 20 runs

Node 22.24.0, git-cz 4.9.0, commitlint 21.3.0 with `config-conventional`.

| Job | Median | Peak MiB |
| --- | ---: | ---: |
| Check one message: `cz-rs commit-msg` | 3.18 (3.06 to 3.29) | 4.4 |
| Check one message: `commitlint --edit` | 213.66 (207.78 to 220.14) | 91.5 |
| Commit without git hooks: `cz-rs commit` | 12.37 (11.85 to 12.80) | 4.6 |
| Commit without git hooks: `git-cz --non-interactive` | 64.72 (64.18 to 67.05) | 56.5 |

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

- The agent hook loaded the config before it knew that the command mattered.
- Each staged file started its own `git cat-file`.
- Git compared all tracked files, not only the staged ones, with `.gitignore`.
- Settings, paths and refs were asked for one by one, some of them twice.
- Each added line was searched for 20 token prefixes.

`cz-rs commit` with hooks still checks the change twice, once itself and once in the `pre-commit`
hook. Skipping one needs a signal that an agent could fake, so both stay.

The release profile did not change. `opt-level = "s"` saves 0.33 MB and makes the large diff 17%
slower. `panic = "abort"` saves 0.14 MB, changes no time, and skips all cleanup
after a crash, such as resetting the terminal. `opt-level = 2` changes nothing.

## Run it again

```sh
dev/cargo.sh build --release
CZ_BUILD=release dev/run.sh python3 benches/bench.py
benches/compare.sh
```

The first script takes about 30 seconds. `--only hook` or `--only medium` runs one part, `--runs`
sets the number of runs. To compare two builds, copy each `cz-rs` to its own folder inside the
sandbox volume and pass `--bin before=<folder> --bin after=<folder>`. `compare.sh` builds an image
with the npm tools first; only that step uses the network.

## Limits of these numbers

- One machine, one git version, inside Docker on WSL2. Starting a process costs more on macOS and
  Windows, which were not measured. Expect other times there, but the same process counts.
- Other work ran on the machine: load average 4 to 12 on 24 CPUs. Runs of both builds alternate, so
  both see the same noise. Compare within a table, not between tables.
- Files are in the disk cache. The first run is not counted.
- The repos are generated, with short source lines, and one commit of history.
- `git commit` with no hooks was measured with automatic maintenance off.
- Every run must exit with 0 and print what is expected, and every commit must exist. The script
  stops otherwise.
- Peak memory is that of the largest single process, not the sum.
