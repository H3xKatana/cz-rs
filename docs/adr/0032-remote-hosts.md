# 0032. Keep what is special about a remote host behind one trait

- Status: proposed
- Recorded: 2026-12-28

## Context

Pull requests, issues and checks work with GitHub only, through `gh`. GitLab and Gitea may follow. The rules, the approval, the text checks and the output are the same for all of them, so they must not depend on `gh`.

The hosts differ in more than names. The sources below were read on the day of this record.

| Operation | GitHub (`gh`) | GitLab (`glab`) | Gitea, Forgejo (`tea`) |
|---|---|---|---|
| Name of a repo | `owner/name` | `group/subgroup/name`, any depth [1] | `owner/name` |
| Open a change | `pr create` | merge request, `mr create`, description from a file or stdin [2] | `pulls create`, description from a file or stdin [3] |
| Draft | an option | an option, or `Draft:` in the title [4] | a title prefix, `WIP:` or `[WIP]` unless the server says otherwise [5] |
| Longest description | 65,536 characters | 1,048,576 characters [6] | not found in the documentation |
| Issues | `issue create`, `issue list` | `issue create`, `issue list` | `issues create`, `issues list` |
| Checks | check runs and commit statuses in one GraphQL answer | jobs of a pipeline, and commit statuses [7] | commit statuses, and a combined state [8] |
| Job log | `run view --log-failed` | `GET .../jobs/:id/trace` [9] | `tea actions runs logs`, or `GET .../actions/jobs/{id}/logs` [3][8] |
| Comments | comments, reviews, threads that can be resolved | discussions, with a resolved state [10] | comments and reviews. `tea` resolves review comments, the Forgejo API does not list that call [3][8] |
| Merge method | chosen for each merge | squash is chosen for each merge, the rest is a project setting. `glab mr merge --rebase` rebases first [11][12] | `--style` merge, rebase, squash, rebase-merge [3] |
| Merge only this commit | `--match-head-commit` | `--sha` [11] | `head_commit_id` in the API, not an option of `tea` [3][8][13] |
| Merge queue | merge queue | merge trains, Premium and Ultimate only [14] | merge queue in current Gitea [15], not in the Forgejo API [8] |
| Protected branches | branch protection and rulesets | access levels for push and merge [16] | rules with allowlists and status patterns [15] |
| Code owners | `CODEOWNERS`, can be required | Premium and Ultimate only [17] | `CODEOWNERS` with regular expressions, can be required in current Gitea [15][18] |
| Templates | `.github/`, root, `docs/`. Markdown and YAML forms | `.gitlab/merge_request_templates/`, `.gitlab/issue_templates/`. Markdown only [19] | `.gitea/`, `.github/`, root. Markdown and YAML forms [20] |
| Login | one per server | one per server [21] | named logins, chosen with `--login` or from the remote [3] |

## Options

- **A. A trait in `cz-core`.** One file per host implements it with the host's own program. The compiler says what a new host lacks. A host needs a release of `cz-rs`.
- **B. A separate command per host,** such as `cz-rs-host-gitlab`, that answers in JSON. Others could add hosts without us. It needs a versioned protocol, one more program to install and to trust, and an answer for a program that is missing or old.
- **C. Command templates in the configuration.** Adding a host needs no code. A template cannot join two requests, read a log or tell a failed job from a waiting one, and a repo could then choose which command runs on your machine.

## Decision

Option A. `Host` in `crates/cz-core/src/host.rs` is the boundary, and `gh.rs` is its only implementation in the program.

- Types are neutral. A check is passed, pending, failed or held, and the adapter translates.
- What stays above the boundary holds for every host: rules, approval, looking again before a second create, waiting, and removing control characters from text that others wrote.
- Something that not every host has gets a default body that returns `unsupported`: "cz-rs cannot show job logs on Forge". What must be known before a person is asked is a question of its own, such as `can_merge`.
- The host comes from the remote URLs: `upstream`, then `origin`, then the others. `[hosts]` in the configuration names what runs on another server. Without an entry `gh` is asked, because it knows SSH aliases and GitHub Enterprise logins. If it fails, the error names the server.
- The guard has one table, `HOST_PROGRAMS` in `guard.rs`. It holds `glab` and `tea` too, because an agent can publish with them today.

## Options rejected

- **B and C**, for the reasons above. B can still be built later as one more implementation of the trait.
- **Our own HTTP client.** [0004](0004-run-git-as-a-program.md) applies: the host's program already has the login.

## Consequences

- A second host exists in the tests only (`host/fake.rs`). It has nested groups, no job logs and a merge method it lacks, and goes through `pr`, `watch` and `issue`.
- Text says "pull request" on every host. Whoever adds GitLab decides whether to say "merge request".
- Only `gh.rs` starts `gh`: its helpers are private, and a test fails when another file names the program. `doctor`, `stack` and `queue` go through `Host` too.
- `[hosts]` accepts only `github` today. A built-in name such as `github.com` cannot be changed by it.

## Add a host

1. Write `crates/cz-core/src/<program>.rs` with an implementation of `Host`. Start its program the way `gh::call` does: time limit, no prompts, bounded output. Move that code to `host.rs` then, so that both use it.
2. Add it to `Kind` in `host.rs`: the name for `[hosts]`, the public servers in `of_server`, and the line in `host`. Change the "works with GitHub only" text in `find`.
3. Nested groups: implement `parse_url`. `identity::parse_remote` reads only the last two parts.
4. Say no early: implement `can_merge`, and return `unsupported` for what the host lacks.
5. If its program is new to the guard, add rows to `HOST_PROGRAMS`. When `cz-rs` can open its pull requests and issues, change those rows from `Ask` to `Deny`.
6. Implement `missing`: is the program installed and logged in? `doctor` prints the answer.
7. Copy `crates/cz-rs/tests/github.rs` with a fake program that prints real answers of the new one.
8. Update `[hosts]` in `docs/configuration.md` and the tables in `docs/rules.md`.

## Add a feature that calls the host

Never run `gh` from another file.

1. Add a method to `Host` with neutral types. Give it a default body that returns `unsupported`, unless every host has the feature.
2. Implement it in `gh.rs` with `run`, `json` or `call`. `run` and `json` try again after a network error, so anything that creates uses `call`.
3. Reach the host with `host::of(repo)?.host`, or with `host::find(repo)?` when you need the repo's full name. Ask a person above the boundary, never inside it.

Where the next ones go:

- **Releases (`release.rs`):** the methods that find, create and publish a release, next to `create_issue`. The version, the notes, the tag and the approval stay in `release.rs`.
- **Branch protection and code owners (`protect.rs`):** one method that reads the rules of a branch and one that writes them, with a neutral type for the rules. The adapter says which rule the host cannot hold. Reading `CODEOWNERS` and comparing rules stay in `protect.rs`. Only its places may differ, as the templates do in `Templates`.

## Sources

1. https://docs.gitlab.com/cli/mr/ (option `--repo`)
2. https://docs.gitlab.com/cli/mr/create/
3. https://gitea.com/gitea/tea/src/branch/main/docs/CLI.md
4. https://docs.gitlab.com/user/project/merge_requests/drafts/
5. https://gitea.com/gitea/docs/src/branch/main/docs/usage/issues-prs/pull-request.md
6. https://docs.gitlab.com/api/merge_requests/ and https://docs.gitlab.com/api/issues/
7. https://docs.gitlab.com/api/pipelines/ and https://docs.gitlab.com/api/commits/
8. https://codeberg.org/swagger.v1.json (Forgejo) and https://gitea.com/swagger.v1.json (Gitea)
9. https://docs.gitlab.com/api/jobs/
10. https://docs.gitlab.com/api/discussions/
11. https://docs.gitlab.com/cli/mr/merge/
12. https://docs.gitlab.com/user/project/merge_requests/methods/
13. https://github.com/go-gitea/gitea/blob/main/services/forms/repo_form.go
14. https://docs.gitlab.com/api/merge_trains/
15. https://gitea.com/gitea/docs/src/branch/main/docs/usage/access-control/protected-branches.md
16. https://docs.gitlab.com/api/protected_branches/
17. https://docs.gitlab.com/user/project/codeowners/
18. https://gitea.com/gitea/docs/src/branch/main/docs/usage/repository/code-owners.md
19. https://docs.gitlab.com/user/project/description_templates/
20. https://gitea.com/gitea/docs/src/branch/main/docs/usage/issues-prs/issue-pull-request-templates.md
21. https://docs.gitlab.com/cli/auth/status/

The GitHub column comes from the code in `gh.rs` and `gh help`.
