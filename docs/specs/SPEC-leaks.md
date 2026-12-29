# Spec: finding leaked secrets

## Objective
Most repos need no second tool to keep keys out of git. A finding is worth reading, a person decides about every exception, and after a real leak the tool says what to do.

Decision and comparison with gitleaks: [ADR 0033](../adr/0033-secret-scanning.md).

## Defaults
Nothing has to be configured. A secret blocks the commit, personal data warns, and past commits are read only on request.

## Requirements
Test names in `crates/cz-rs/tests/leaks.rs` and in `crates/cz-core/src/scan` start with these numbers.

- **L1** `cz-rs scan` reads the files that git does not ignore. `cz-rs scan <range>` reads those commits, `--history` reads all of them, also what a merge adds by itself. A scan that could not run is an error, never "no secrets found".
- **L2** A finding in a commit says whether a remote already has it. One line at the end says that the key must be replaced at its provider. A blocked commit says what to do too.
- **L3** Tokens of known providers are found by prefix, allowed characters and length. Values without a format are found by the name beside them, and only when they look random. Neither the text nor `--json` holds the value or a hash of it.
- **L4** A long line is read to its end, in parts, so memory does not grow with it.
- **L5** `cz:allow` or `gitleaks:allow` in a line accepts it only after a person agreed to that commit. The yes is for the content of the file at that moment: after any change to the file, a person is asked again. The finding stays visible as a warning, in `cz-rs scan` and in what `cz-rs approve` shows.
- **L6** The config accepts findings by path, by word, by kind, and by place in one commit (`commit:path:line`). What the user's own file says can only be made stricter by a repo, and with a strict user nothing that the repo accepts counts. Changed files that the config skips are named. A committed `cz-rs.toml` counts, an edit does not.
- **L7** `[scan.tokens]` adds formats by prefix. A repo can add to the user's own and cannot remove them.
- **L8** A repo that used gitleaks keeps its decisions: marks, `.gitleaksignore`, and the parts of `.gitleaks.toml` that can be applied exactly. The rest is named in one line. Changing these files needs a person.
- **L9** With `gitleaks = true` the installed gitleaks runs too, and a place that both found is reported once.
- **L10** Repeated input does not make the scan slow.
- **L11** The message of a commit is scanned with the rules and levels for files: by `cz-rs commit`, by the `commit-msg` hook, before a push, and in a scan of past commits. No refusal and no success line repeats a line with a finding.

## Measured
On 2026-12-28 with gitleaks 8.30.1. Repeat it with `dev/bench/leaks.sh <repo>...`, which makes the tokens at run time.

| | Before | gitleaks | Now |
|---|---|---|---|
| Found, of 1,535 made-up secrets in 76 groups | 19.7% | 69.7% | 99.7% |
| False alarms in 90 lines that look like secrets | 0 | 0 | 0 |
| Findings in Django 5.2 | 15 | 6 | 4 |
| Findings in Rails 8.0.0 | 63 | 20 | 39 |
| Findings in Gitea 1.24.0 | 76 | 59 | 49 |
| Findings in Redis 8.0.0 | 1 | 0 | 0 |
| Findings in Kubernetes 1.33.0 | 271 | 336 | 220 |
| Findings in VS Code 1.100.0 | 6 | 13 | 5 |
| Findings in the six repos | 432 | 434 | 317 |

How to read this:
- The same person wrote the made-up secrets and the rules, so 99.7% says that the listed formats work. It does not say that 99.7% of real leaks are found.
- Each secret stands in ten kinds of places. The largest gap to gitleaks is a token without quotes in the middle of a sentence or a header.
- Most findings in the six repos are test keys and test passwords written into the code. No scanner can tell them from real ones without asking the provider, which this tool never does.

Time on 2026-12-29 against commit a3c304b, median of 7 runs in the sandbox (release build, 4 CPUs), whole command. The scan now looks for more and costs up to 27 ms more on 4 MB:

| Staged change | Before | Now |
|---|---|---|
| 1 file, 50 lines | 9.0 ms | 10.3 ms |
| 1 file, 4.5 MB of C | 82 ms | 104 ms |
| 200 files of 20 KB | 65 ms | 92 ms |
| 4.5 MB on one line | 32 ms, only the first 64 KB were read | 169 ms, all of it |

The files of Kubernetes take 6 s. The history of Redis (12,605 commits) takes 6.0 s and 5 MB of memory in `cz-rs`; `git log -p` alone takes 6.2 s, gitleaks 7.8 s and 73 MB.

Later on 2026-12-29 the scan learned to read binary files and the changes of merges. Against commit 9b243e8, on a busier machine: text as in the table within 6 ms, 4.5 MB of random bytes 11 ms before and 158 ms now, the history of Redis with all its branches 10.2 s before and 15.3 s now, because git compares each merge with its parents.

## Not built
- **Asking a provider whether a key works.** It would send the secret over the network.
- **Checksums.** GitHub describes one for its tokens. No scan of the six repos had a finding that it would have removed, and a provider that changes its format would make real tokens pass.
- **A hash of the secret as its name in the config.** For a short password, a hash is enough to guess it.
- **SARIF.** The exit code and `--json` are enough for CI.
- **Regular expressions.** See ADR 0033 for the cost.

## Limits
- `git commit --patch` and `--interactive` choose lines after the check of `cz-rs commit`. Only the `pre-commit` hook sees those.
- In a line with a zero byte, which is how binary data looks, only token formats and webhook addresses are found. UTF-16 text is read like any other. `.gitattributes` has no influence.
- In a merge commit, git shows no lines of a file that it takes for binary. The scan names such a file. The commit hook reads it.
- Encoded and compressed secrets are not found.
