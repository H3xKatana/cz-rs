# Contributing

Bug reports, new rules and new agent integrations are welcome. Coding agents follow [AGENTS.md](../AGENTS.md), which also maps each kind of change to its file and test.

## Set up

```sh
git clone https://github.com/H3xKatana/cz-rs
cd cz-rs
```

**With only Docker.** No Rust needed. The first run downloads the image and the dependencies.

```sh
dev/cargo.sh test --workspace --locked   # build and test
dev/run.sh cz-rs --help                  # run the result, in a sandbox
```

With [just](https://just.systems) installed, `just setup` prepares everything and `just check` runs all the checks CI runs.

**With Rust.** Version 1.89 or later, and git. CI runs the same commands:

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --check
```

On Windows, use `cargo test -p cz-core --locked`. The other tests need a POSIX shell.

Run stress tests and hostile input only through `dev/run.sh`. It limits memory, time and network. One long input once took a whole machine down.

## From idea to merge

1. **Talk first** when it changes a default, adds a command or adds a dependency: open an issue that says what goes wrong today. A bug fix or a token format can go straight to a pull request.
2. **Branch** from `main`: `feat/`, `fix/`, `docs/` or `chore/`, then lowercase words with hyphens, such as `fix/issue-12-heredoc`.
3. **Write the test first** and see it fail. Then make the smallest change that passes it.
4. **Run `just check`.** Add a line under `Unreleased` in `CHANGELOG.md` if users will notice the change.
5. **Open a pull request** with one idea. Say what was wrong, what changed, and which test shows it. Changes to the guard also get a review that tries to break them.

You are responsible for what you submit, including code an agent wrote. Read it before you open the pull request.

## Specs and decisions

| Change | Write |
|---|---|
| Bug fix, token format, one more case of an existing rule | nothing extra, the test is enough |
| New command, new rule, or changed behaviour | a requirement in the matching file in [docs/specs](../docs/specs/README.md), with a number and a test named after it |
| A whole new module | a new spec, before the code |
| A choice that is hard to reverse, or that people will ask about later: a dependency, a file format, a safety trade-off | an ADR (architecture decision record) in `docs/adr` |

## Example: add a token format

The scanner knows tokens by prefix, shortest length and name.

1. In `crates/cz-core/src/scan/secret.rs`, add the prefix and length to the list in the test `s2_finds_secrets`. The helper `fake` builds the token at run time, so the file never holds something that looks like a real one.
2. Run `dev/cargo.sh test -p cz-core --locked s2_`. It fails.
3. Add a line to `TOKENS` in the same file, sorted by first letter: prefix, allowed characters, shortest and longest length, kind, and the name of the gitleaks rule or `""`. Link to the issuer's documentation in the pull request.
4. Run it again. It passes. If ordinary code could look like the token, add that line to `s2_lets_ordinary_code_pass`.

A rule that people can set to `block`, `warn` or `off` also needs a field in `Rules`, a default in `DEFAULTS`, both in `config.rs`, and a line in the README.

## Commits

Messages follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/): `type(scope): what changed`, at most 72 characters. The scope is optional, usually the module: `guard`, `scan`, `setup`. Say why in the body. Put a change and its test in the same commit.

The repo is checked by its own tool. After `git add`:

```sh
git config user.name "Your Name"          # once per clone, the sandbox
git config user.email "you@example.com"   # cannot see your global config
just run commit --type fix --scope scan --subject "accept short tokens"
```

If you add a remote named `upstream`, `cz-rs` uses strict mode in that clone: every warning blocks.
