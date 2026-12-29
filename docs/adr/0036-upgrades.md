# 0036. Upgrade from GitHub releases with curl and tar, and only automatically on request

- Status: accepted
- Recorded: 2026-12-28

## Context
[0009](0009-binaries-on-github-releases.md) ships built programs on GitHub releases, and users update by hand. The guard and the scanner improve with releases, so an old program misses things. But this program sits in front of every commit, so replacing it by surprise is worse than an old one.

What others do:
- **gh** has no command to upgrade itself. It looks at most once every 24 hours and prints a notice on stderr. It does so only when stdout and stderr are terminals and no CI is detected ([source](https://github.com/cli/cli/blob/trunk/internal/update/update.go)). `GH_NO_UPDATE_NOTIFIER` turns it off ([manual](https://cli.github.com/manual/gh_help_environment)).
- **uv** has `uv self update`. It works only when its own installer left a receipt, and otherwise points to the package manager ([docs](https://docs.astral.sh/uv/getting-started/installation/#upgrading-uv), [source](https://github.com/astral-sh/uv/blob/main/crates/uv/src/commands/self_update.rs)).
- **rustup** has one setting with three values, `enable`, `disable` and `check-only`, and builds for distributions can leave self-update out ([docs](https://rust-lang.github.io/rustup/basics.html#keeping-rustup-up-to-date)).
- **deno** checks every 24 hours in the background and stores the answer for a later run. `DENO_NO_UPDATE_CHECK` turns it off. On Windows it renames the running program to `deno.old.exe`, because it cannot be overwritten ([source](https://github.com/denoland/deno/blob/main/cli/tools/upgrade.rs)).
- **bun** has `bun upgrade`, and tells Homebrew and Scoop users to use those instead ([docs](https://bun.com/docs/installation#upgrading)).

None of them keeps the previous program for a rollback command in the sources above.

## Decision
**Asking.** `<releases>/latest` answers with a redirect to the newest stable release, and we read the version from its address. The install scripts rely on the same address. It needs no login and does not use up the [limit of the GitHub API](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api), 60 requests an hour for each address without a login. GitHub leaves out drafts and prereleases ([docs](https://docs.github.com/en/rest/releases/releases#get-the-latest-release)).

**The lookup is a `curl` process that nobody waits for.** It writes the address to a file in the cache folder, and a later command reads it. A file per day, created only if it does not exist, makes sure that of many processes one asks and one shows the notice.

**Tools.** `curl`, `tar`, and `sha256sum`, `shasum` or `certutil`, as in the install scripts. Windows has shipped `curl` and `bsdtar`, which reads zip files, [since build 17063 of Windows 10](https://devblogs.microsoft.com/commandline/tar-and-curl-come-to-windows/), so PowerShell is not needed. `curl` runs with `-q`, which ignores `~/.curlrc`: that file can add names or cookies to the request. A proxy comes from the `HTTPS_PROXY` variable.

**Replacing.** Everything happens in `.cz-rs-upgrade` beside the program, so a rename never crosses disks. On Linux and macOS the old program is copied and the new one renamed over it, so there is always a working `cz-rs` for the hooks. On Windows the old one is renamed away first. A file lock, released by the system when a process dies, lets one upgrade run at a time.

**One setting, `upgrade`, with three values**, like rustup. Only the user's own file counts: a repo must not decide which program runs on a machine. There is no command that changes the setting, so nothing has to edit the user's file.

**Major versions.** An automatic upgrade stays within the same major version, before 1.0 within the same minor version. To allow the step, the user runs `cz-rs upgrade`. No option exists for it.

**Agents** need approval as for `cz-rs pr`, inside the program and not in the guard, so it also covers an agent without a hook.

## Options rejected
- **Run the install script again**, as uv does. It would trust a script from the network that no checksum covers. It has no rollback and does not know where the program is.
- **A crate** for HTTP, TLS and hashing. It adds many dependencies for something that runs a few times a year.
- **Wait for the lookup.** It would delay a command every day, and by seconds when offline.
- **A receipt from the installer**, as uv has. It would not know programs installed before it, or unpacked by hand. We look at the path and at cargo's `.crates.toml` instead.
- **Require the attestation always.** It needs `gh` and a login, which the program itself does not.

## Consequences
- The checksum comes from the same place as the archive. It catches a damaged download, not a compromised release. Only the attestation covers that, for users who have `gh`.
- When `gh` is there and the attestation cannot be checked, for example without network access to its API, nothing is installed.
- The first notice comes one command after the lookup.
- A package manager we do not know is not recognised when its folder is writable. The table is `MANAGERS` in `upgrade.rs`.
- An agent that can edit the user's own configuration can turn automatic upgrades on. The same holds for every setting there, see [0011](0011-guardrail-not-security-boundary.md). They still run only for a person at a terminal.
- On Windows there is a moment without a `cz-rs` between two renames. If the second one fails, the first is undone.
