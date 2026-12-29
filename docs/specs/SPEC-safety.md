# Spec: safety (v0.2.0)

## Objective
Nothing private is committed by accident, nothing becomes public without a person agreeing to that exact action, and every commit has the right author.

## Scanning
- **S1** Staged additions are scanned by default, by `cz-rs commit` and by a `pre-commit` hook, so commits made with plain git are covered too. With `--all` or named paths, what git will take from the working tree is scanned instead. While finishing a merge, files identical to the other side are not new.
- **S2** `secret` (block): private keys, known token formats, passwords in URLs, and random-looking values assigned to names such as `password` or `api_key`. Placeholders, references to variables, names made of plain words such as `my-app-tls-v2`, and local logins such as `root:root` pass.
- **S3** `personal-data` (warn): email addresses, card numbers and IBANs with valid checksums, international phone numbers, and home folder paths. Reserved example domains, no-reply addresses, addresses of coding agents and the author's own address pass.
- **S4** `risky-file` (block): environment files, private keys, credential stores, database files. `.env.example` and similar pass. `junk-file` (block): dependency folders, caches, system files, logs. `large-file` (block): over 5 MB. `ignored-file` (warn): added although `.gitignore` excludes it.
- **S5** Output names the file, the line and the kind. It never prints the value found. It lists at most 20 findings per level and counts the rest, so warnings never hide something that blocks.
- **S6** `[scan] allow_paths` exempts folders such as test fixtures.
- **S7** `cz-rs check` runs everything on demand and reviews `.gitignore`: it lists untracked files that should be ignored, with the lines to add.
- **S8** Memory stays flat however large the diff is.

## Approval
- **A1** Actions that publish or are hard to undo need a person: push, merge, close, release, package publishing, and posting or editing PRs, issues and comments.
- **A2** The person sees the exact command, the branch and commits involved, and the scan result. Approval is for that command at that commit, on that branch and in that folder. It also covers where the remotes lead for a push, also one by `cz-rs pr` and `cz-rs ship`, the commits of the refs that it names, the content of the files that the command names, and the commit in each folder it enters. It works once, also when several agents ask together, and expires after ten minutes or when the clock is set back. One answer can cover up to five requests made at the same commit, when all are shown in full (ADR 0037).
- **A2a** A command is judged by the repo it enters, not by the folder the agent starts in: `cd`, `pushd`, `git -C` and `cz-rs -C` are followed to a fixed path, or to a variable that the same line sets to one, and a `cd` in `(...)` ends there. That repo gives the rules and keeps the request. When the text does not say where a step runs, as with `cd "$DIR"`, or the folder does not exist yet, the question says "folder unclear". `cz-rs approve` cannot cover such a command, so the agent is told to write the path out. The rules of the starting folder decide whether a commit there asks.
- **A3** Where an agent has its own confirmation dialog, that is used. Elsewhere the agent is refused, and the person runs `cz-rs approve` in a terminal.
- **A4** An agent cannot run `cz-rs approve`, also when it holds a terminal of its own.
- **A7** A subagent does not publish where its agent says that it is one. The user can turn this off, a repo cannot.

## Author
- **I1** `[identity]` maps an owner or repo, in any letter case, to the right name and email. The author checked is the one the commit will have, `--author` included. A commit by anyone else is refused, and the message gives the command that fixes it. A cherry-pick keeps its original author.
- **I2** Names of coding agents are refused as author even without configuration.

## Strict mode
- **M1** `mode = "strict"`, or automatic when an `upstream` remote exists, meaning a contribution to someone else's project.
- **M2** Every warning blocks, commits need approval as well, and AI credit lines are never removed silently: the person decides, because some projects require disclosure.
- **M3** The user's own config can demand strict mode, and a repo's config cannot turn that off.
- **M4** In strict mode a repo's config cannot switch a rule off or lower it below its default. The user's own config can.

## Not covered
Scanning finds common formats, not every secret. Files git treats as binary, UTF-16 text among them, are checked by name and size only. It does not replace rotating a leaked key, and the guard remains a guardrail.
