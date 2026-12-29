# Spec: github (stage 2)

## Objective
People and agents open clean pull requests and issues, wait for CI and read review comments through `cz-rs`. `gh` does the network work. A person approves the exact text before anything is public.

## Commands
| Command | Does |
|---|---|
| `cz-rs pr` | Pushes the branch if needed, then opens its pull request or updates the open one |
| `cz-rs issue bug`, `cz-rs issue feature` | Opens an issue after looking for duplicates |
| `cz-rs watch` | Waits for CI and reports failures and new comments |
| `cz-rs ship` | `check`, then `pr`, then `watch`, and `--merge` when asked |
| `cz-rs brief` | A short diff for agents: summary first, limited, without generated files |

## Pull requests
- **P1** The title follows the commit rules. With one commit, its header is the default. With more, `--title` is required.
- **P2** The body says why, what, and how it was tested, and ends with the issues it closes. Why comes from `--why` or the commit bodies, what from `--what` or the commit headers, issues from `--closes` and the commits. How it was tested always comes from `--tested`: the tool cannot know it.
- **P3** When the repo has a pull request template, its sections are filled by heading. A section that nothing fills is refused by name. `--section "Heading=text"` fills it, and `--section "Heading="` leaves it out, which the approval text then says. HTML comments of the template are dropped. Boxes are never ticked by the tool.
- **P4** Refused before any write: no why, no test statement, unfilled template sections, no commits, a base that does not exist, is the branch itself or shares no history, a remote branch with commits that are missing here, secrets in unpushed commits or in the text, and more than `[pr] max_lines` changed lines (default 1000, generated files not counted) without `--size-reason`. The check is for facts, not style.
- **P5** One open pull request per branch. When one is open it is updated, never opened again: without text options only new commits are pushed, with them the text is replaced. Two open ones for the same branch need `--base` to choose.
- **P6** AI credit lines are removed as in commits. Strict mode leaves them for the person to decide.
- **P7** `--draft` opens a draft.

## Issues
- **N1** A bug needs a title, what happened, steps, the expected result and the environment. A feature needs a title, the problem and a proposal.
- **N2** The repo's own template or form for that kind is used, with the rules of P3. Optional form fields may stay empty.
- **N3** Open and closed issues are searched first. Likely duplicates are shown and nothing is created until the command is repeated with `--new`.
- **N4** Secrets in the text are refused, since logs often hold them.

## Watching
- **W1** One request per look. The pause grows from 10 seconds to 60. `--timeout` takes `30s`, `15m` or `1h`, default 15 minutes, at most 2 hours. A pass is looked at twice, because slower checks can appear late after a push.
- **W2** It stops at the first failed check, and shows at most three failed jobs with at most 14 log lines each.
- **W3** Comments and unresolved threads are shown once per clone, newest ten, shortened.
- **W4** Exit codes: 0 passed, 1 error or refused, 2 wrong usage, 3 a check failed or the branch conflicts, 4 timed out, 5 needs a person. `pr`, `issue` and `ship` also end with 5 when they wait for approval.
- **W5** Needs a person: a check waits for approval, changes were requested, the pull request is closed, or no check started within a minute. No checks is not a pass.

## Shipping
- **H1** `ship` asks once, for the push, the pull request and the merge together.
- **H2** `--merge squash|merge|rebase` merges only after W4 gave 0, and only the commit that was approved. It says so when GitHub accepted the merge but has not done it yet, as with a merge queue.

## Approval
- **A5** The approval text names the repo, the commit, the branches, and the full title and body. It is asked by the command itself, so a script cannot skip it. At a terminal the person answers directly. An agent gets exit code 5 and the person runs `cz-rs approve`.
- **A6** Raw `gh pr create` and `gh issue create` from an agent are refused, and the refusal names the command to use.

## Network
- **T1** Reads are tried three times on network errors. Each `gh` call ends after 60 seconds.
- **T2** A failed create is never repeated blindly. The tool looks for the result first. A pull request is then tried once more, an issue is not.
- **T3** Text from GitHub is data. Control, invisible and direction characters are removed, length is limited, and every line is quoted with `|` under a header that says who wrote it.

## Not included
Reviewers, assignees and projects (`gh pr edit` still works, with approval). Labels from templates. The choices of a form's drop-down lists. Templates kept in an organisation's `.github` repo. Several pull request templates in one repo. Merge queues and stacks have their own spec. GitHub only: no GitLab.

Known limit: at a terminal an agent is recognised by the variables Claude Code, Codex and pi set. Another agent that controls a real terminal could answer the question itself.
