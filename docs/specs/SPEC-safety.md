# Spec: safety (v0.2.0)

## Objective
Nothing private is committed by accident, nothing becomes public without a person agreeing to that exact action, and every commit has the right author.

## Scanning
- **S1** Staged additions are scanned by default, by `cz commit` and by a `pre-commit` hook, so commits made with plain git are covered too.
- **S2** `secret` (block): private keys, known token formats, passwords in URLs, and random-looking values assigned to names such as `password` or `api_key`. Placeholders and references to variables pass.
- **S3** `personal-data` (warn): email addresses, card numbers and IBANs with valid checksums, international phone numbers, and home folder paths. Reserved example domains, no-reply addresses and the author's own address pass.
- **S4** `risky-file` (block): environment files, private keys, credential stores, database files. `.env.example` and similar pass. `junk-file` (block): dependency folders, caches, system files, logs. `large-file` (block): over 5 MB. `ignored-file` (warn): added although `.gitignore` excludes it.
- **S5** Output names the file, the line and the kind. It never prints the value found.
- **S6** `[scan] allow_paths` exempts folders such as test fixtures.
- **S7** `cz check` runs everything on demand and reviews `.gitignore`: it lists untracked files that should be ignored, with the lines to add.
- **S8** Memory stays flat however large the diff is.

## Approval
- **A1** Actions that publish or are hard to undo need a person: push, merge, close, release, package publishing, and posting or editing PRs, issues and comments.
- **A2** The person sees the exact command, the branch and commits involved, and the scan result. Approval is for that command at that commit, works once, and expires after ten minutes.
- **A3** Where an agent has its own confirmation dialog, that is used. Elsewhere the agent is refused, and the person runs `cz approve` in a terminal.
- **A4** An agent cannot run `cz approve`.

## Author
- **I1** `[identity]` maps an owner or repo to the right name and email. A commit by anyone else is refused, and the message gives the command that fixes it.
- **I2** Names of coding agents are refused as author even without configuration.

## Strict mode
- **M1** `mode = "strict"`, or automatic when an `upstream` remote exists, meaning a contribution to someone else's project.
- **M2** Every warning blocks, commits need approval as well, and AI credit lines are never removed silently: the person decides, because some projects require disclosure.
- **M3** The user's own config can demand strict mode, and a repo's config cannot turn that off.

## Not covered
Scanning finds common formats, not every secret. It does not replace rotating a leaked key, and the guard remains a guardrail.
