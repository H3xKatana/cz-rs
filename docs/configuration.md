# Configuration

`cz-rs` works without a configuration file. To change something, write a TOML file:

- `cz.toml` at the top of the repo, for everyone who works there
- `~/.config/cz/config.toml` for yourself, or `$XDG_CONFIG_HOME/cz/config.toml` when that variable is set

A misspelled key or a wrong value stops the command, and the error names the file.

## Which value wins

Later layers win over earlier ones:

1. The built-in defaults
2. Your own file
3. The repo's `cz.toml`

Tables merge key by key, so a file that sets one rule keeps the others. `[types]` is the exception: a later file replaces the whole table. Lists such as `scopes` are replaced too.

**The committed `cz.toml` applies, not your edit.** Once `HEAD` contains `cz.toml`, changes to it take effect after you commit them. An agent needs approval for a commit while `cz.toml` differs from `HEAD`. If `HEAD` has no `cz.toml`, a new file applies at once.

These settings do not follow the order above:

- `mode`: strict wins. A repo can turn it on, and cannot turn off yours.
- `rules.approval`: only your own file can turn it off. It stays on in strict mode, and when the repo's file asks for it.
- `rules.subagent-publish`: a repo can make it stricter than your own file, never looser.
- `upgrade`: only your own file counts. A repo cannot decide which program runs on your machine.

## Defaults

This is the complete built-in configuration.

```toml
scopes = []
max_header = 72
strip_ai_trailers = true
mode = "normal"
upgrade = "notice"
identity = {}
hosts = {}

[scan]
allow_paths = []

[types]
feat = "A new feature"
fix = "A bug fix"
docs = "Documentation only"
refactor = "Neither fixes a bug nor adds a feature"
perf = "Improves performance"
test = "Adds or corrects tests"
build = "Build system or dependencies"
ci = "CI configuration"
style = "Formatting only"
chore = "Other maintenance"
revert = "Reverts an earlier commit"

[rules]
header-length = "block"
unknown-type = "block"
unknown-scope = "block"
vague-subject = "block"
trailing-period = "warn"
secret = "block"
personal-data = "warn"
risky-file = "block"
junk-file = "block"
large-file = "block"
ignored-file = "warn"
wrong-author = "block"
approval = "block"
subagent-publish = "block"
```

## Settings

| Key | Type | Meaning |
|---|---|---|
| `scopes` | list of strings | Accepted scopes. Empty accepts any scope |
| `max_header` | whole number | Longest first line, in characters, type and scope included |
| `strip_ai_trailers` | `true` or `false` | Remove AI co-author and "Generated with" lines. Human co-authors stay |
| `mode` | `"normal"` or `"strict"` | See [Strict mode](#strict-mode) |
| `upgrade` | `"notice"`, `"auto"` or `"off"` | See [Upgrades](#upgrades) |
| `identity` | table | See [Identity](#identity) |
| `hosts` | table | See [Hosts](#hosts) |
| `scan.allow_paths` | list of strings | Paths that the scanner skips. See [Allowed paths](#allowed-paths) |
| `types` | table | See [Types](#types) |
| `rules` | table | `"block"`, `"warn"` or `"off"` for each rule. [Rules](rules.md) explains each one |

Some projects require you to disclose AI help. Set `strip_ai_trailers = false` there.

### Types

The key is the type, and the value is the text shown in the prompt. Your table replaces all default types, so list every type you want:

```toml
[types]
feat = "A new feature"
fix = "A bug fix"
ops = "Operations"
```

### Identity

Says who commits where, so that work commits do not carry a private address. The key is `owner/repo`, `owner`, or `*` for everything else. The most exact key wins. The owner and the repo come from the URL of the remote `origin`, and upper and lower case count.

```toml
[identity."*"]
name = "Ann Lee"
email = "ann@example.com"

[identity."acme"]
name = "Ann Lee"
email = "ann.lee@example.org"
```

`name` and `email` are both required. This belongs in your own file, not in the repo.

### Hosts

Says what runs on your own git server. The key is the server name in the remote URL. `"github"` is the only value today.

```toml
[hosts]
"git.example.com" = "github"
```

`github.com` and `*.ghe.com` are known. For any other server `cz-rs` tries `gh`, which also knows SSH aliases and GitHub Enterprise servers you are logged in to, so you rarely need an entry. When `gh` cannot use the server, `pr`, `issue`, `watch` and `ship` stop with an error that names it. Everything else works with any server.

### Upgrades

What `cz-rs` does about a newer release of itself. Only `~/.config/cz/config.toml` sets it.

| Value | Meaning |
|---|---|
| `"notice"` | One line on stderr after a command, at most once a day |
| `"auto"` | Install the release after a command, and say so in one line |
| `"off"` | Do not look for releases |

`"auto"` stays within your major version, and before 1.0 within your minor version. For a larger step you get the notice, and `cz-rs upgrade` installs it. It does nothing while a merge or rebase is open, and does not install a release again that you rolled back.

The lookup runs at most once a day in the background, so its answer appears after a later command. It asks GitHub for the public releases page and sends nothing about you or the repo. It runs only for a person at a terminal: never for agents, hooks, pipes or CI. The variable `DO_NOT_TRACK=1` turns it off too.

### Allowed paths

An entry that ends in `/` covers a folder. Any other entry must be the exact path of one file. Paths start at the top of the repo, and patterns such as `*` do not work.

```toml
[scan]
allow_paths = ["tests/fixtures/", "docs/sample.pem"]
```

This skips every content and file check for those paths, secrets included.

## Strict mode

Strict mode is for work where a mistake is public, such as a contribution to someone else's project. It is on when one of these is true:

- your own file says `mode = "strict"`
- the repo's `cz.toml` says it
- the repo has a remote named `upstream`

It changes three things:

- Every `warn` becomes `block`.
- An agent needs approval for each commit, and `approval` cannot be turned off.
- AI credit lines are never removed, because a person has to decide about disclosure.

A rule that is `off` stays off in strict mode, also when the repo turned it off.
