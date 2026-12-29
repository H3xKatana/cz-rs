# Rules

Each rule is set to `block`, `warn` or `off` under `[rules]` in [the configuration](configuration.md). A blocked commit does not happen. A warning is printed and the commit goes through. In [strict mode](configuration.md#strict-mode), warnings block too.

The rules apply to `cz-rs commit` and, after `cz-rs setup`, to plain `git commit`.

## Message rules

A message has the form `type(scope): subject`. The scope is optional, and `!` before the colon marks a breaking change. A header without that form, or an empty subject, always blocks.

### `header-length`

Default: `block`. The first line is longer than `max_header`, 72 characters by default. The error shows the part that is too much.

**Fix:** move the reason to `--body`, then run the `--retry` command from the error.

### `unknown-type`

Default: `block`. The type is not in `[types]`. The error lists the accepted ones. When the word looks like a scope, as in `ui: align the header`, it shows a corrected header. The type in it is a guess from the first word, so read it.

`release` is not a type. A type says what kind of change this is, and a release commit is maintenance on a part of the project: `chore(release): v1.2.0`. If your project uses `release:`, add it to `[types]`.

**Fix:** use a listed type, or add yours to `[types]`.

### `unknown-scope`

Default: `block`. The scope is not in `scopes`. While that list is empty, any scope passes.

**Fix:** use a listed scope, leave the scope out, or add it to `scopes`.

### `vague-subject`

Default: `block`. Every word of the subject is a filler word, such as "fixed stuff", "wip" or "update files".

**Fix:** name the thing that changed. `update login redirect` passes.

### `trailing-period`

Default: `warn`. The subject ends with a period.

**Fix:** remove it.

## Content rules

The scanner reads the lines and files that a commit adds. Lines that you remove, and lines that were there before, are not reported. It reads the message of the commit too. In a line longer than 64 KB, personal data is looked for only at the start.

A finding shows the file, the line and the kind, never the value. After 20 findings, the rest is a count.

To allow something on purpose, see [Accept a finding](configuration.md#accept-a-finding).

### `secret`

Default: `block`. The line contains one of these:

- a private key header
- a token in a known format, for example of GitHub, GitLab, AWS, Google, Azure, OpenAI, Anthropic, Stripe, Slack, Discord, npm, PyPI, Docker, Vault or Cloudflare. The full list is `TOKENS` in [`scan/secret.rs`](../crates/cz-core/src/scan/secret.rs)
- a token in [a format of your own](configuration.md#your-own-token-formats)
- an address that anyone can post to: Slack and Discord webhooks
- a password inside a URL, except on this machine and at example addresses
- a random-looking value of 12 or more characters, given to a name that contains `password`, `passphrase`, `secret`, `token`, or a key such as `api_key`, `private_key` or `signing_key`. Also after `Authorization: Bearer` and after an option such as `--api-key`, `curl -u name:` or `mysql -p`, and in lines of `.netrc`. Without quotes, the value has to look more random, except in settings files such as `.env`, `.yml` and `.sh`

Placeholders that contain words such as `example`, `your`, `test` or `changeme`, or a run such as `12345678`, pass. So do references to variables, password hashes, form tokens and lock files.

The message of a commit is checked like a file, line by line, and the finding says `commit message:3`. The same is true for `personal-data`, except in credit lines such as `Signed-off-by:`, which exist to hold an address.

`git commit --patch` and `--interactive` choose lines after this check, so their content is checked only by the `pre-commit` hook. Run `cz-rs setup` to have it.

**Fix:** remove the value and read it from the environment. If the value was ever committed or pushed, replace it at the service that issued it. Removing the line does not undo the leak.

### `personal-data`

Default: `warn`. The line contains an email address, a card number, a bank account number (IBAN), an international phone number, or a home folder path with a user name.

Addresses at `example.com`, `example.org` and `example.net`, no-reply addresses and your own `user.email` pass.

**Fix:** use a reserved example address, or a path such as `~/project`.

### `risky-file`

Default: `block`. The file name belongs to one of these groups:

- environment files: `.env`, `.env.production`, `prod.env`. Names with `example`, `sample`, `template`, `dist` or `defaults` pass
- keys: `.pem`, `.key`, `.p12`, `.pfx`, `.jks`, `.keystore`, `.kdbx`, `.ppk`, `id_rsa`, `id_dsa`, `id_ecdsa`, `id_ed25519`
- credential stores: `.netrc`, `.pypirc`, `.npmrc`, `.pgpass`, `.htpasswd`, `.git-credentials`, `credentials.json`, `auth.json`, `service-account.json`, `kubeconfig`, `terraform.tfstate`, `terraform.tfvars`
- data: `.sqlite`, `.sqlite3`, `.db`, `.dump`, `.rdb`, `.bak`

**Fix:** run `git restore --staged <file>` and add the file to `.gitignore`. `cz-rs check` prints the line to add.

### `junk-file`

Default: `block`. The file is in a dependency or cache folder (`node_modules`, `__pycache__`, `.venv`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.terraform`, `.gradle`, `.next`), is a system file (`.DS_Store`, `Thumbs.db`, `desktop.ini`), or ends in `.log`, `.pyc`, `.swp` or `.orig`.

**Fix:** the same as for `risky-file`.

### `large-file`

Default: `block`. The file is larger than 5 MB. The limit is fixed.

**Fix:** store the file elsewhere, or use Git LFS.

### `ignored-file`

Default: `warn`. The file is staged although `.gitignore` excludes it.

**Fix:** unstage it, or remove the line from `.gitignore`.

## Author rule

### `wrong-author`

Default: `block`. The author is not the person that [`identity`](configuration.md#identity) names for this repo. Without a matching entry, the author must not be a coding agent, such as "Claude Code" or "Codex".

**Fix:** run the `git config` command that the error prints.

An author given as `-- --author=...` is checked by the `pre-commit` hook, so only after `cz-rs setup`.

## Code owner rule

### `code-owner`

Default: `off`. Strict mode does not turn it on. These two lines do:

```toml
[rules]
code-owner = "warn"  # or "block"
```

Run `cz-rs setup` again afterwards: it adds the `pre-push` hook.

It applies when a push goes straight to the default branch or to a [protected branch](configuration.md#protected-branches) and changes files that `CODEOWNERS` gives to someone else. A file with several owners is yours when you are one of them. A file without an owner passes.

| Level | Effect |
|---|---|
| `warn` | The hook prints a warning. When an agent pushes, the question to the person names the file and its owner |
| `block` | The push is refused |

You are the account that `gh` is logged in with, and `user.email` for owners given as an email address. For a team, GitHub is asked whether you are a member, which needs the `read:org` scope. When GitHub does not confirm it, the file counts as someone else's and the message says why.

The file is read from the commit that the remote branch has now, so a push cannot give itself the ownership. This check runs on your machine. To enforce it, set `code_owners = true` for the branch and run `cz-rs protect --apply`.

**Fix:** `git switch -c <name>`, then `cz-rs pr`. GitHub then asks the owners for a review.

## Workflow rules

### `branch-name`

Default: `warn`. The branch is not named `<type>/<lowercase-words>`, where the type is a commit type or one of [`branch.types`](configuration.md#settings).

The warning comes once, at the first commit on a branch. `block` applies to every commit. These pass: the main branches, `release/`, `hotfix/`, `dependabot/`, `renovate/`, names with an issue number such as `123-login`, and branches that are on a remote or came from one. In strict mode this stays a warning.

**Fix:** run the `git branch -m` command that it prints. After `cz-rs commit`, the name in it has the type of that commit. `cz-rs start` makes a fitting name.

## Approval rule

### `approval`

Default: `block`. An agent wants to run something that other people see, or that changes its own rules. A person has to agree first. `warn` means the same as `block`. See [which value wins](configuration.md#which-value-wins) before you turn it off.

| Command by an agent | Needs approval |
|---|---|
| `git push`, `git lfs push`, `git subtree push` | always, except `--dry-run` |
| `gh pr`, `gh issue` | create, comment, edit, review, ready, merge, close, reopen, delete, lock, transfer |
| `gh release` | create, edit, upload, delete |
| `gh repo` | create, edit, rename, archive, fork, delete, and `sync` with a name |
| `gh label` | create, edit, delete, clone |
| `gh gist` | create, edit, delete |
| `gh secret`, `gh variable` | set, delete |
| `gh workflow`, `gh run` | run, enable, disable, cancel, delete |
| `gh api` | every request that is not a read. A GraphQL request asks when it changes something, or when `cz-rs` cannot find its text |
| `glab` | the same for merge requests, issues, releases, repos, snippets, variables, pipelines and `api` |
| `tea` | the same for pull requests, issues, comments, releases, repos, branches, webhooks, actions, wiki and `api` |
| `npm`, `pnpm`, `yarn`, `bun`, `cargo`, `poetry`, `uv`, `hatch` | `publish`, also in a workspace, `unpublish`, `yank`, and a change with `dist-tag` |
| `helm`, `gem` | `push` |
| `twine`, `python -m twine` | `upload` |
| `docker`, `podman` | `push`, also for `image`, `manifest` and `compose`. A build with `--push` |
| `cz-rs protect --apply` | always, also when this rule is `off` |
| `cz-rs commit`, `cz-rs release --branch` | in strict mode, or when the commit contains a changed `cz-rs.toml`. The same holds for a plain `git commit` |
| `cz-rs finish`, `cz-rs trees clean --apply` | with `--discard-ignored`, when files that git cannot restore would be deleted. They ask for themselves |
| `cz-rs pr`, `issue`, `ship`, `release --push`, `stack submit`, `stack land`, `queue add`, `queue remove` | always. They ask for themselves, with the exact text, also when a person runs them |

**Allow it:** answer the agent's own dialog. If it has none, run [`cz-rs approve`](commands.md#cz-rs-approve) and tell the agent to repeat the command.

An agent's question lists every action of one command line, for example "commits, then pushes to a remote". `cz-rs pr` and `cz-rs ship` push the branch too, so `git push && cz-rs pr` is refused while this rule is on: it would ask twice.

### `subagent-publish`

Default: `block`. A subagent wants to do something from the table above, or runs a `cz-rs` command that publishes (`pr`, `ship`, `issue`, `stack submit`, `stack land`, `queue add`, `queue remove`). Nobody watches a subagent's chat, so it is told to leave this to the main agent.

| Agent | Can `cz-rs` tell? |
|---|---|
| Claude Code | Yes. [Its hook input](https://code.claude.com/docs/en/hooks#common-input-fields) has `agent_id` for a subagent. A teammate that runs in the same process has one too |
| Codex | Yes, when its hook input has `agent_id`. That field is in [its schema](https://github.com/openai/codex/blob/main/codex-rs/hooks/schema/generated/pre-tool-use.command.input.schema.json), and its manual does not list it for this event |
| opencode, pi | No. The plugins of `cz-rs` do not say who runs the command, so the rule does nothing there |

With `warn` the question names the subagent. With `off` it is asked like any other. The rule does nothing when `approval` is `off`.

**Turn it off for pipelines:** set `subagent-publish = "off"` in your own file. A repo cannot do it for you.

## Refusals without a setting

The guard refuses these commands from an agent, also inside chains, `bash -c`, `$(...)` and wrappers such as `timeout`. They cannot be configured. Commands that you type yourself are not affected.

| Command | What to do instead |
|---|---|
| `git commit`, unless [it is checked](#plain-git-commit) | `cz-rs commit --type <type> --subject "<what changed>"` |
| `--no-verify`, `-n` for commit and am, and `git -c core.hooksPath=...` with a command that runs hooks | Remove the option. Fix what the hook reports |
| `git push --force`, `-f`, `--force-with-lease`, `+branch` | Add a new commit, then `git push`. After an amend: `git reset --soft origin/<branch>`, then `cz-rs commit` and `git push` |
| `git reset --hard` | `git stash push -u` |
| `git clean -f` | `git stash push -u -- <paths>`, which can be undone |
| `git worktree remove`, with or without `--force` | `cz-rs finish <branch>`. Git also deletes ignored files such as `.env`, without a word |
| `git branch -D`, `--delete --force` | `cz-rs finish <branch>`, or `git branch -d <branch>`. Both keep commits that are not merged. Remote copies (`-r`) may be deleted |
| `git stash drop`, `git stash clear` | Leave the stash, or `git stash pop` to use it |
| `cz-rs approve`, `cz-rs pause` | Ask the user to run it |

`git commit --no-edit`, `--dry-run` and `--help` are allowed. So are `git branch -d`, `git worktree list` and `prune`, and `git restore`.

A push that breaks the [protected branches](configuration.md#protected-branches) of `cz-rs.toml` is refused too.

A person can switch these refusals off for a while with [`cz-rs pause`](commands.md#cz-rs-pause). Skipping hooks, `cz-rs approve` and `cz-rs pause` stay refused.

### Plain `git commit`

A plain `git commit -m "..."` runs when its message passes the rules and the git hooks of `cz-rs` are active in that repo. The hooks then check message, content and author. It is refused when:

- the message breaks a rule. The refusal shows the corrected `cz-rs commit` line when there is one
- the message is not in the command, as with `-F`, an editor or a variable
- the hooks are missing, or the command could switch them off

[ADR 0039](adr/0039-let-a-checked-git-commit-run.md) has the reasons.

The guard does not know every dangerous command. `git checkout -- .` and `git restore .` pass. See [what it cannot stop](architecture.md#trust-boundary).
