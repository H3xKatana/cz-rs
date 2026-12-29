# 0033. Scan for secrets with our own rules, and keep the decisions made for gitleaks

- Status: proposed
- Recorded: 2026-12-28

## Context
The scanner knew 20 token prefixes and found 19.7% of a set of made-up secrets, gitleaks 69.7% ([numbers](../specs/SPEC-leaks.md#measured)). Repos ran gitleaks beside `cz-rs`, with its own config, hook and exceptions. The aim is one tool and one config file.

What exists:
- [gitleaks 8.30.1](https://github.com/gitleaks/gitleaks/tree/v8.30.1), MIT licence: 222 rules, each a regular expression with keywords and a lowest entropy. Exceptions are allowlists in `.gitleaks.toml`, places in `.gitleaksignore`, a baseline report, and `gitleaks:allow` in a line.
- [TruffleHog 3.101.0](https://github.com/trufflesecurity/trufflehog/tree/v3.101.0), AGPL-3.0: finds candidates and asks the provider whether they work. Its documentation and a few of its patterns were read for comparison. Nothing was copied from it.
- [GitHub secret scanning](https://docs.github.com/en/code-security/reference/secret-security/supported-secret-scanning-patterns) runs on the server, after a push. GitHub also describes [the checksum in its tokens](https://github.blog/engineering/platform-security/behind-githubs-new-authentication-token-formats/).

## Options
1. **Call gitleaks.** All its rules at once. But every machine and CI job must install a 23 MB program, a finding still needs our approval, and its `gitleaks:allow` lets an agent silence a finding by itself.
2. **Our own rules, matched by hand.** No dependency. We maintain the list of formats.
3. **Our own rules with the `regex` crate.** Custom rules from `.gitleaks.toml` would work here. Costs below.

## Decision
Option 2, and gitleaks can run beside it for the rules that only it can apply.

- A token is a prefix, a set of characters and a length. Formats are facts from the providers' documentation, compared with the names and lengths in the gitleaks rules. The source file credits gitleaks. No rule text was copied.
- A value without a format counts when the name beside it says secret and the value looks random.
- A person agrees to each exception: a mark in a line and a change to `.gitleaksignore` or `.gitleaks.toml` stop the commit until then, and a changed `cz-rs.toml` already did. Accepted findings stay visible.
- A place is named `commit:path:line`. It needs no hash of the secret, so [ADR 0007](0007-findings-never-show-the-value.md) stays as it is.
- `.gitleaksignore` and `.gitleaks.toml` are read as committed, like `cz-rs.toml` ([ADR 0005](0005-committed-config-wins.md)). A path expression counts only when it means "starts with", "ends with" or "contains". Everything else is named in a warning, not guessed.
- With `gitleaks = true` it runs with the committed files, and a place that both found is reported once.

## What the regex crate would cost
Measured in the sandbox, release build. The maintainer decides; nothing was added.

| | Now | `regex` 1 | `regex-lite` 0.1 |
|---|---|---|---|
| Program size | 2.59 MB | 4.03 MB | 2.67 MB |
| Start (`--version`) | 0.73 ms | 0.79 ms | 0.73 ms |
| Small commit, no custom rule | 14.6 ms | 13.4 ms | 12.6 ms |
| Small commit, 10 custom rules | not possible | 19.5 ms | 13.5 ms |
| 4.5 MB staged, no custom rule | 202 ms | 175 ms | 179 ms |
| 4.5 MB staged, 10 custom rules | not possible | 194 ms | 947 ms |

The three programs do the same without a custom rule, so those rows show the noise of the measurement: up to 26 ms.

## What gitleaks still does better
- Custom rules with regular expressions, also with several parts that must stand close together.
- Providers without a recognisable format that are named beside the value, such as Datadog or Algolia. We find those only when the name says key, token, secret or password.
- Formats we do not list. It has 222 rules, we have 119 prefixes and 9 other shapes, and other people keep its list up to date.
- Secrets inside base64, percent encoding and archives, when asked.
- Reports as SARIF, CSV and JUnit, and a baseline file for many old findings at once.
- More years of use on more repos.

## Consequences
- We follow the providers. A new format is one line in `TOKENS` in `scan/secret.rs`.
- A repo with custom gitleaks rules sees one warning per commit until it sets `gitleaks = true` or moves them to `[scan.tokens]`.
- `cz-rs` cannot change another hook that runs gitleaks by itself. Remove that hook, or the finding appears there too.
- gitleaks reads `.gitleaksignore` from the disk in any case. With `gitleaks = true`, an edit that is not committed therefore also needs a person.
