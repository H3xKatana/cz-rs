# Spec: code owners and branch protection (stage 2)

## Objective
A repo says in `cz-rs.toml` which branches are protected and how. `cz-rs` refuses a push that breaks this before it leaves the machine, shows where GitHub differs, and applies the difference when a person agrees. It also shows who owns the changed files. Without configuration nothing changes.

## Data flow and trust

```mermaid
flowchart LR
  F[cz-rs.toml at HEAD] --> P[protect.rs]
  U[user's own config] -->|can only tighten| P
  C[CODEOWNERS at the remote commit] --> O[owners.rs] --> P
  A[agent command] --> G[guard] --> P
  H[git pre-push] --> P
  P -->|local refusal, can be skipped| X[the push]
  P -->|difference| Y{person agrees}
  Y -->|yes| R[Host, on GitHub gh/rulesets.rs] --> S[(GitHub rulesets: the real enforcement)]
  S -->|read back| P
```

## Code owners
- **O1** Patterns mean what GitHub documents. `docs/*` covers one level, a folder covers everything inside, a pattern without a slash applies at any depth, and case counts.
- **O2** The last matching line decides. A line without owners means nobody.
- **O3** Lines that GitHub skips are skipped and reported by number: `!`, `[ ]`, `\#`, and anything that is not `@user`, `@org/team` or an email address. A file of 3 MB or more is reported as ignored.
- **O4** `cz-rs owners` groups the changed files by owner, then lists files without one. Invalid lines give exit code 1.

## The `code-owner` rule
- **C1** `off` by default. It looks at pushes to the default branch and to protected branches. A changed file counts when it has owners and none is you. The CODEOWNERS file comes from the commit the remote has.
- **C2** You are the login that the host names, and `user.email` for email owners. A team counts as yours only when GitHub says the membership is active. Anything else counts as not yours, with the reason in the message.
- **C3** `block` refuses and names `cz-rs pr`. `warn` prints, and an agent's push shows it to the person who is asked.

## Local check
- **L1** Without configuration there is no output, no network request and no refusal.
- **L2** For a protected branch the `pre-push` hook refuses deletion, a push that drops commits, a direct push when a pull request is needed, and merge commits when history is linear. One line gives the reason and the next command. Creating a branch is allowed.
- **L3** The user's own file can tighten a repo's rules. A repo cannot loosen them.
- **L4** The guard uses the same function for an agent's `git push`, from what is known without fetching. It skips command lines that change folder or branch first. The hook still sees those.
- **L5** `cz-rs pr` and `cz-rs ship` use the check too, so they work without the hook. `ship --merge` and `stack land` refuse a method that the file forbids.
- **L6** `setup` installs the `pre-push` hook, and `doctor` asks for it, only when `[protect]` or `code-owner` is set, or when a job or lefthook runs there (J12 in [SPEC-hooks.md](SPEC-hooks.md)). For a hook that is not ours, the line to add passes on the input that git gives.

## Server
- **R1** `cz-rs protect` compares and changes nothing. Exit code 3 means a difference, for CI.
- **R2** All active rulesets that surely cover the branch count together, the organization's too. When a pattern cannot be decided, the ruleset does not count, so the result is a reported difference and never a false "ok".
- **R3** `--apply` asks a person for the exact list, also when `approval` is off, then writes, then reads back.
- **R4** Only rulesets named `cz-rs: <pattern>` are written, and none is deleted. What the file does not mention stays. What gets weaker is labelled. A ruleset of ours that also covers another branch is not changed.
- **R5** When the server does not show the change afterwards, the command fails and lists what is still different.
- **R6** Warned about before the approval: reviews with too few people, code owner review where you are the only owner or there is no file, a check that did not run on the latest commit, and no merge method left.
- **R7** A plan without rulesets, missing admin rights and a token without access each get their own message.

## Facts
Checked on 2026-12-28.

| Fact | Source |
|---|---|
| Order `.github/`, root, `docs/`. Last match wins. Under 3 MB. No `!`, `[ ]`, `\#`. Invalid lines are skipped | [About code owners](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners) |
| Rulesets: public repos on Free, also private ones on Pro, Team and Enterprise Cloud | [About rulesets](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets) |
| Rulesets and classic rules add up, the most restrictive counts | same page |
| Admins are exempt from classic rules by default. Its bypass lists exist only in organizations | [About protected branches](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches) |
| `*` does not cross `/` in ruleset patterns | [Creating rulesets](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/creating-rulesets-for-a-repository) |
| `bypass_actors` is shown only to people who can edit the ruleset. `OrganizationAdmin` does not exist in personal repos | [REST: rules](https://docs.github.com/en/rest/repos/rules) |
| Writing rulesets needs Administration write | [Fine-grained token permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens) |
| `deletion`, `non_fast_forward` and `required_linear_history` have only a `type`, no `parameters`, so none are sent | [OpenAPI description, `repository-rule-deletion`](https://github.com/github/rest-api-description/blob/main/descriptions/api.github.com/api.github.com.json), [REST: update a ruleset](https://docs.github.com/en/rest/repos/rules#update-a-repository-ruleset) |
| Authors cannot approve their own pull request | [Reviewing proposed changes](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/reviewing-changes-in-pull-requests/reviewing-proposed-changes-in-a-pull-request) |
| A team membership is readable only when the team is visible to you | [REST: team members](https://docs.github.com/en/rest/teams/members) |

`gh` 2.105 has `gh ruleset list`, `view` and `check`, all read-only. Writing goes through `gh api`.

For later support of other servers:

| | GitLab | Gitea |
|---|---|---|
| File order | root, `docs/`, `.gitlab/` ([docs](https://docs.gitlab.com/user/project/codeowners/)) | root, `docs/`, `.gitea/` ([docs](https://docs.gitea.com/usage/code-owners)) |
| Patterns | as GitHub, plus sections, approval counts, `!` and roles such as `@@maintainer` ([docs](https://docs.gitlab.com/user/project/codeowners/reference/)) | regular expressions, `!` negates |
| Protection | one rule per pattern with roles that may push and merge. The most permissive rule wins ([docs](https://docs.gitlab.com/user/project/repository/branches/protected/)) | one rule per pattern with allowlists ([docs](https://docs.gitea.com/usage/access-control/protected-branches)) |

## Assumptions
- A `PUT` of a ruleset without `bypass_actors` leaves them alone. We send them whenever GitHub showed them.
- GitHub allows a push that creates a branch covered by the pull request rule. The local check does the same.

Neither was tried, because the tests write nothing to GitHub.

## Not included
Classic branch protection, tag rules, bypass lists, signed commits, merge queues, organization rulesets, and whether an owner exists on GitHub (`gh api repos/{owner}/{repo}/codeowners/errors` tells that).

Known limits: `git push --no-verify` skips the hook, and a push that an agent hides in a script is seen only by the hook. More than 100 rulesets in one repo are not all read.

## Tests
`crates/cz-rs/tests/owners.rs` and `protect.rs` run the real binary with a bare remote and a fake `gh` that stores what is written to it. Unit tests are in `owners.rs`, `protect.rs`, `gh/rulesets.rs`, `host/fake.rs`, `config.rs` and `guard.rs`.
