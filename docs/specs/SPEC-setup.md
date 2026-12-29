# Spec: install, setup and doctor

## Objective
A person on Linux, macOS or Windows installs `cz-rs` and connects it to their agent in about a minute. An agent can do the same from one page, [agent-setup.md](../integrations/agent-setup.md).

## Commands
| Command | Behaviour |
|---|---|
| `install.sh`, `install.ps1` | Download, verify and install `cz-rs` for this user. |
| `cz-rs setup` | Installs the hooks. See R9 and R13 in [SPEC-stage-1.md](SPEC-stage-1.md). |
| `cz-rs doctor` | Says what is wrong and the command that fixes it. Changes nothing. |

## Install
- **N1** The scripts take the archive built by `.github/workflows/release.yml` and check it against `SHA256SUMS` before unpacking. On a mismatch, or when the archive is not listed, nothing is installed and an older install stays as it was.
- **N2** They install to a user folder without `sudo` and never edit a shell profile or any agent configuration. When that folder is not on `PATH` they print the line that adds it.
- **N3** `--version` pins a release and `--to` picks the folder (`-Version` and `-To` in PowerShell).
- **N4** An unsupported system and a missing release each give one error that says what to do instead.

The checksum comes from the same place as the archive. It catches a damaged or incomplete download, not a compromised release.

## Doctor
- **D1** One line per problem on stderr, with the fix, and exit code 1. With no problem, one `ok` line and exit code 0. A `note:` line reports something that blocks nothing today and does not change the exit code.
- **D2** Git is present and at least 2.31, the first version with `rev-parse --path-format`. The folder is in a repository with a working tree. When one of these fails, the later checks are skipped.
- **D3** The `cz-rs` that hooks find on `PATH` exists, starts, and has the version that is running.
- **D4** The git hooks `commit-msg` and `pre-commit`, and `pre-push` when the configuration needs it, call `cz-rs`, and git can run them: the file is where `core.hooksPath` points and is executable. In a hook that is not ours, our line has to be the first command. Behind the pre-commit framework our file is `<hook>.legacy`, which it runs first. `setup`, `doctor`, `pause` and the guard share this check. `dev/test-hook-managers.sh` runs the real pre-commit and husky.
- **D5** Each agent with a folder in the repo has a current hook. An agent that is only installed on the machine is a note, unless no agent has a hook yet: then it is a problem. A hook in the user's own agent config counts, and the `ok` line says for each agent whether the hook comes from the repo or from the user.
- **D6** Trust in Codex and pi is given in those programs, and `doctor` cannot see it. The `ok` line repeats the step.
- **D7** The configuration loads, and git has an author that `cz-rs` accepts.
- **D8** When `origin` is on github.com, a missing `gh` or a missing login is a note. The login check reads local state and does not use the network.

There is no `--json`: the exit code and the lines carry everything an agent acts on.

## Setup
- **P1** Without `cz-rs` on `PATH`, setup writes nothing and prints the line that adds the folder of the running program.
- **P2** Success ends with the next step. When no agent is found, it says how to name one.
- **P3** Repositories and programs in folders with spaces work.

## Tests
`crates/cz-rs/tests/setup.rs` runs the real binary, one test per D and P requirement. `dev/test-install.sh` runs the install scripts in containers against a local server, with good, damaged, unlisted and missing archives.
