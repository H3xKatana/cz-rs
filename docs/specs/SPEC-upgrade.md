# Spec: upgrades

## Objective
A person learns that a newer release exists, and installs it with one command. They can go back with one command. Nothing is installed without them, unless they turned automatic upgrades on. The reasons are in [ADR 0036](../adr/0036-upgrades.md).

## Commands and setting
| Command | Behaviour |
|---|---|
| `cz-rs upgrade` | Installs the newest stable release over the running program |
| `cz-rs upgrade --check` | Says whether a newer release exists. Changes nothing |
| `cz-rs upgrade --version <version>` | Installs this release, also an older one or a prerelease |
| `cz-rs upgrade --rollback` | Goes back to the program from before the last upgrade |

`upgrade` in the user's own configuration is `"notice"` (default), `"auto"` or `"off"`.

## Upgrade
- **U1** The newest release is the one GitHub marks as latest, which is never a draft or a prerelease. Without `--version`, a release that is not newer than the running program is never installed.
- **U2** It prints the version it comes from, the version it goes to, and the link to the notes before it downloads.
- **U3** The archive must be listed in `SHA256SUMS` and match it. When `gh` is installed, logged in and knows `gh attestation`, the build attestation must hold too. A failure leaves the installed program as it was.
- **U4** The new program must start and report the expected version before it replaces the old one.
- **U5** The replacement is written on the same disk and renamed into place. The previous program is kept. Of several upgrades at once, one runs and the others change nothing.
- **U6** `--rollback` swaps the program with the kept one, after proving that the kept one starts. The kept program can run it itself, for when the new one is broken.
- **U7** A program that belongs to `cargo install` or a package manager, or is in a folder this user cannot write to, is not touched. The error names the command to use. `sudo` is never used.
- **U8** An agent, or a script without a terminal, needs a person's approval for the exact versions, folder and address. `--check` needs none.
- **U9** After a change it names the command that finds outdated hooks. For the current repo it lists the hooks that the new program finds outdated and the old one did not.

## Notice
- **U10** When a newer release exists, a command ends with one line on stderr, at most once a day.
- **U11** It is shown only to a person: stdin, stdout and stderr are terminals, no agent and no CI is detected, the command is not a hook and was not started by git, and no option asks for JSON.
- **U12** `DO_NOT_TRACK`, or `upgrade = "off"`, stops the lookup and the notice.
- **U13** There is at most one lookup a day. It runs in the background with a limit of five seconds, so its answer appears after a later command. It is a plain request for the public releases page. It carries no version, name, repository or identifier.

## Automatic upgrades
- **U14** They are off by default. Only the user's own file turns them on. A repo's `cz.toml` cannot change this setting.
- **U15** They follow U1 to U7 and U11 to U13, run after the command has finished, at most once a day, and say in one line what they did or why they failed.
- **U16** They skip a new major version, and before 1.0 a new minor version. The user gets the notice instead and can run `cz-rs upgrade`. They also skip a version that the user rolled back.
- **U17** They do not run while a merge, rebase, cherry-pick or revert is open in the repo.

## Tests
`crates/cz-rs/tests/upgrade.rs` runs the real program against a local server, with real `curl` and `tar`. Test names start with the requirement.

Not covered there: Windows, macOS, and GitHub itself.

## To check with the first two real releases
1. With the first release: `cz-rs upgrade --check` in a build of an older version prints it, and `gh attestation verify` accepts each archive with the options that `attested` in `upgrade.rs` uses.
2. Install the first release with the install script on Linux, macOS and Windows. After the second release, run `cz-rs upgrade` and `cz-rs upgrade --rollback` on each, once as `cz` and once as `cz-rs`.
3. The notice appears in a new terminal on the second command after the release, and not in Claude Code, Codex, opencode or pi.
4. Publish a prerelease between the two and confirm that nobody is offered it.
5. `upgrade = "auto"` goes from the first to the second when only the patch number differs, and only shows the notice when the minor number differs.
