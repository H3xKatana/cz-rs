# Configuration

`cz-rs` works without a configuration file. To change something, write a TOML file:

- `cz-rs.toml` at the top of the repo, for everyone who works there
- `cz-rs.toml` inside the git folder, for your own changes to [jobs](jobs.md#change-jobs-for-yourself) and nothing else
- `~/.config/cz-rs/config.toml` for yourself, or `$XDG_CONFIG_HOME/cz-rs/config.toml` when that variable is set

A misspelled key or a wrong value stops the command, and the error names the file. The [examples](examples/README.md) are files to copy for common situations, and [one of them](examples/full/cz-rs.toml) shows every setting.

[Usage counts](telemetry.md#where-it-is) have a file of their own, `~/.config/cz-rs/metrics.toml`, which no repo can override.

## Which value wins

Later layers win over earlier ones:

1. The built-in defaults
2. Your own file
3. The repo's `cz-rs.toml`
4. The jobs in `.git/cz-rs.toml`

Tables merge key by key, so a file that sets one rule keeps the others. `[types]` is the exception: a later file replaces the whole table. Lists such as `scopes` are replaced too.

**The committed `cz-rs.toml` applies, not your edit.** A new or changed file is ignored until you commit it, so that an agent cannot loosen the rules by editing it. `cz-rs doctor`, `cz-rs check` and a `cz-rs commit` without the file say so. An agent needs approval for a commit that contains the change. The file on disk counts in two cases: before the first commit of the repo, and when the committed file has a mistake that the one on disk corrects.

These settings do not follow the order above:

- `mode`: strict wins. A repo can turn it on, and cannot turn off yours.
- `rules.approval`: only your own file can turn it off. It stays on in strict mode, and when the repo's file asks for it.
- `rules.code-owner`: the stricter of your file and the repo's file wins.
- `protect`: for a branch that both files name, the stricter value of each setting applies on your machine.
- `rules.secret`, `personal-data`, `risky-file`, `junk-file`, `large-file` and `ignored-file`: when your own file names one, a repo can make it stricter, never looser.
- `scan.allow_paths`, `accept`, `allow_words` and `allow_kinds`: when your own file sets a list, the repo's list with that name does not count.
- When your own file says `mode = "strict"`, or the clone has a remote named `upstream`, none of the repo's four lists counts, and neither does what its `.gitleaks.toml` and `.gitleaksignore` accept. To accept a line there, use `cz:allow`.
- `rules.subagent-publish`: a repo can make it stricter than your own file, never looser.
- `upgrade`: only your own file counts. A repo cannot decide which program runs on your machine.

## Defaults

This is the complete built-in configuration. The [full example](examples/full/cz-rs.toml) has the same settings with the other values that each one takes.

```toml
scopes = []
max_header = 72
strip_ai_trailers = true
mode = "normal"
upgrade = "notice"
identity = {}
hosts = {}
protect = {}
jobs = {}

[scan]
allow_paths = []
accept = []
allow_words = []
allow_kinds = []
gitleaks = false
tokens = {}

[pr]
max_lines = 1000

[branch]
base = ""
types = ["feature", "bugfix", "hotfix", "release", "ai", "claude", "codex", "copilot", "cursor"]

[trees]
copy = []
link = []

[release]
files = []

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
code-owner = "off"
branch-name = "warn"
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
| `jobs` | table | Commands to run at git hooks. See [Jobs](jobs.md) |
| `scan.allow_paths` | list of strings | Paths that the scanner skips. See [Allowed paths](#allowed-paths) |
| `scan.accept` | list of strings | Findings in past commits that are accepted. See [Accept a finding](#accept-a-finding) |
| `scan.allow_words` | list of strings | A secret that contains one of these words, in upper or lower case, is accepted. 3 characters or more |
| `scan.allow_kinds` | list of strings | Kinds of secret that are accepted, by the name in the finding or by gitleaks rule |
| `scan.gitleaks` | `true` or `false` | Run the installed gitleaks too. See [Coming from gitleaks](#coming-from-gitleaks) |
| `scan.tokens` | table | Token formats of your own. See [Your own token formats](#your-own-token-formats) |
| `pr.max_lines` | whole number | Changed lines above which a pull request needs `--size-reason`. Generated files do not count |
| `branch.base` | string | The branch that work starts from and returns to. Empty takes the default branch of the remote |
| `branch.types` | list of strings | Prefixes that branch names may have besides the commit types |
| `trees.copy`, `trees.link` | lists of strings | See [Worktrees](#worktrees) |
| `release.files` | list of strings | More files that hold the version. Each must contain it exactly once |
| `types` | table | See [Types](#types) |
| `protect` | table | See [Protected branches](#protected-branches) |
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

What `cz-rs` does about a newer release of itself. Only `~/.config/cz-rs/config.toml` sets it.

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

This skips every content and file check for those paths, secrets included. A commit or push that changes such a file says so in a warning.

### Accept a finding

First make sure that the value is not a real secret. Then take the narrowest way that fits:

| Way | Covers |
|---|---|
| `cz:allow` anywhere in the line, for example in a comment | This line of a file or of a commit message |
| `accept = ["418808f1eabb:src/client.py:2"]` under `[scan]` | One line in one past commit, or in its message: `418808f1eabb:commit message:3`. `cz-rs scan --history` prints the text to copy |
| `allow_words`, `allow_kinds` | Every secret with that word, or of that kind |
| `allow_paths` | A file or a folder |

An agent cannot accept a finding by itself. A commit that adds `cz:allow` stops until a person agrees, in the terminal or with [`cz-rs approve`](commands.md#cz-rs-approve), and so does a commit that changes `cz-rs.toml` when an agent makes it. The yes is for the file as it is then: any later change to that file needs another. In a commit message, the yes is for the marked lines. Accepted findings are still shown as warnings.

### Your own token formats

```toml
[scan.tokens]
"acme_live_" = { name = "Acme key", length = 32 }
```

This finds `acme_live_` followed by 32 or more letters, digits, `_`, `-` or `.`. The prefix needs 3 characters or more, `length` at least 8. A repo can add formats to yours and cannot change them.

### Coming from gitleaks

Nothing has to be converted. `cz-rs` reads the committed `.gitleaks.toml` and `.gitleaksignore` at the top of the repo. You can write the same in `cz-rs.toml` and delete them:

| gitleaks | `cz-rs.toml` | Read from the gitleaks file |
|---|---|---|
| `gitleaks:allow` in a line | `cz:allow` | yes, with approval for a new one |
| line in `.gitleaksignore` with a commit | `scan.accept`, without the rule name | yes |
| line in `.gitleaksignore` without a commit | `cz:allow` in the line | yes |
| allowlist `paths` | `scan.allow_paths` | when the expression means "starts with", "ends with" or "contains" |
| allowlist `stopwords` | `scan.allow_words` | yes |
| allowlist `commits` | `scan.accept`, one entry for each finding | yes |
| `disabledRules` | `scan.allow_kinds` | yes |
| `[[rules]]` with a prefix and a length | `scan.tokens` | no |
| other `[[rules]]`, allowlist `regexes`, `targetRules`, `condition`, allowlists of one rule, `extend` with a path or URL | none | no |

What is not read is named in a warning. To apply `[[rules]]`, install gitleaks and set this:

```toml
[scan]
gitleaks = true
```

Then gitleaks runs in the commit check, before a push and in `cz-rs scan`. A place that both found is reported once. If gitleaks is not installed, a warning says so. If you turn this on in your own file, a repo cannot turn it off. Remove a hook that runs gitleaks by itself, or you see its findings twice.

A commit that changes one of the two files, or adds `gitleaks:allow`, needs a person.

### Protected branches

Off by default, also in strict mode. These two lines in `cz-rs.toml` turn it on for `main`, so that it changes only through a pull request:

```toml
[protect.main]
pull_request = true
```

A larger example, with a pattern:

```toml
[protect.main]
reviews = 1
checks = ["test"]
merge = ["squash"]

[protect."release/*"]
```

A named branch can never be force-pushed or deleted. The rest is optional:

| Key | Meaning | Checked before a push | Sent to GitHub |
|---|---|---|---|
| `pull_request` | `true`: no direct push | yes | yes |
| `reviews` | Approving reviews, 0 to 10. More than 0 needs a pull request | as `pull_request` | yes |
| `code_owners` | `true`: an owner from CODEOWNERS has to approve. Needs a pull request | as `pull_request` | yes |
| `checks` | Names of the checks that must pass | no | yes |
| `linear` | `true`: no merge commits | yes | yes |
| `merge` | Allowed methods: `merge`, `rebase`, `squash`. Needs a pull request | by `cz-rs ship --merge` and `cz-rs stack land` | yes |

A key that you leave out says nothing: `cz-rs` does not change it on the server. In a pattern, `*` and `?` stop at `/`. Write `release/**/*` to include deeper names. When several patterns match a branch, the stricter value of each setting counts.

A push that creates a branch is allowed, also with `pull_request = true`.

The check on your machine needs the `pre-push` hook, which `cz-rs setup` installs once `cz-rs.toml` has such a table, or an agent whose commands go through the guard. It catches mistakes early, and `git push --no-verify` skips the hook. Only the server can enforce a rule. [`cz-rs protect`](commands.md#cz-rs-protect) compares the two and brings the server up to date. It uses the repo's `cz-rs.toml` only, never your own file.

### Worktrees

A new worktree has no ignored files. Name the ones it needs, as paths from the top of the repo:

```toml
[trees]
copy = [".env"]
link = ["node_modules"]
```

`copy` is for single files and `link` for files or folders that all worktrees share. Only paths that git ignores are taken, nothing is overwritten, and the content is never printed.

## Strict mode

Strict mode is for work where a mistake is public, such as a contribution to someone else's project. It is on when one of these is true:

- your own file says `mode = "strict"`
- the repo's `cz-rs.toml` says it
- the repo has a remote named `upstream`

It changes three things:

- Every `warn` becomes `block`, except for `branch-name`.
- An agent needs approval for each commit, and `approval` cannot be turned off.
- AI credit lines are never removed, because a person has to decide about disclosure.

A rule that your own file turns off stays off. One that only the repo loosened goes back to its default, and then the first point applies.
