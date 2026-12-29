# Architecture

`cz-rs` stands at three points: in front of the agent's shell, inside its own `commit` command, and in git's hooks. The same rules run at each one, so a commit that avoids one point meets the next.

## The path of a commit

```mermaid
flowchart TD
    A["Agent wants to run a shell command"] --> G{"Guard<br/>cz-rs agent-hook"}
    G -- "unchecked git commit, force-push,<br/>skipped hooks" --> D["Refused, with the<br/>command to run instead"]
    D --> A
    G -- "push, merge, publish" --> Q{"Does a person agree?"}
    Q -- no --> D
    Q -- "yes, once" --> X["The command runs"]
    G -- "git commit with a good message,<br/>git hooks active" --> C
    G -- "cz-rs commit" --> M{"Message rules"}
    P["Person runs cz-rs commit"] --> M
    M -- "blocked" --> E["No commit, exit 1"]
    M -- "passes" --> S{"Content and author"}
    S -- "blocked" --> E
    S -- "passes" --> C["git commit"]
    R["Person or script runs git commit"] --> C
    C --> H{"git hooks<br/>pre-commit, commit-msg:<br/>rules, then jobs"}
    H -- "blocked" --> E
    H -- "passes" --> O["Commit"]
```

In strict mode, `cz-rs commit` by an agent also needs a person to agree.

The hooks repeat the checks for a reason. A script, an editor or a person can call `git commit` without `cz-rs`, and the guard never sees it.

## Modules

The library `cz-core` decides and never prints. The command `cz-rs` asks, prints and picks the exit code. An arrow means "uses".

```mermaid
flowchart LR
    subgraph cli["crates/cz-rs"]
        L["lib<br/>commands"] --> PR["prompt<br/>questions"]
    end
    subgraph core["crates/cz-core"]
        hooks["hooks<br/>answers git and agents"]
        guard["guard<br/>reads shell commands"]
        approve["approve<br/>one-time approvals"]
        commit["commit<br/>commit and retry"]
        scan["scan<br/>secrets and files"]
        identity["identity<br/>author"]
        message["message<br/>message rules"]
        config["config<br/>layers"]
        setup["setup<br/>installs hooks"]
        jobs["jobs<br/>the repo's own checks"]
        git["git<br/>starts the program"]
    end
    L --> hooks & commit & setup & approve & config & scan & jobs
    PR --> message
    hooks --> guard & approve & commit & config & message
    commit --> scan & identity & message
    approve --> scan
    identity --> message
    message --> config
    config --> git
    scan --> git
    setup --> git
    jobs --> git
    git --> G[["git"]]
```

Every module except `guard` and `message` starts git through `git`. The diagram leaves out most of those arrows.

`guard` is pure text analysis: a command line goes in, a decision comes out. It does not run git and does not read files. Its input comes from an agent and can be very long, so its memory use has its own test.

State lives in the repo's git folder, one file per worktree:

| File | Content |
|---|---|
| `CZ_LAST_ATTEMPT` | Message and options for `--retry`, kept before the first check. Deleted after a successful commit |
| `CZ_APPROVAL` | The pending or approved requests, at most five |
| `CZ_APPROVAL.lock` | Empty. Held while `CZ_APPROVAL` changes |
| `CZ_PAUSE` | Start and end of a pause of the guard |
| `CZ_COMMIT_OUTPUT` | Output of a running commit |
| `cz-rs-jobs/` | Full output of each job that failed last |

Two files are shared by all worktrees: `CZ_JOBS_TRUST` with the jobs a person accepted, and `cz-rs.toml` with their own changes to jobs.

## Trust boundary

The guard is a guardrail. It stops mistakes, not an agent that sets out to avoid it.

```mermaid
flowchart LR
    subgraph machine["Your machine: the agent has your rights"]
        AG["Agent"] -- "shell commands it reports" --> GU["cz-rs guard"]
        GU --> GIT["git, gh"]
        AG -. "scripts, aliases, edited hooks:<br/>not checked by the guard" .-> GIT
    end
    subgraph server["GitHub: rules outside your machine"]
        BP["Branch protection,<br/>required checks,<br/>token permissions"] --> REPO["Repository"]
    end
    GIT --> BP
```

An agent runs as you, on your machine. It can:

- put git commands in a script file and run the script
- edit the hooks, or the files in `.git`, including a stored approval or a pause
- edit your own `~/.config/cz-rs/config.toml`
- write a `cz-rs.toml` before the first commit of a repo, where it applies at once

What must never happen belongs on the server: branch protection, required checks, and a token that can do only what the agent needs. A token with admin rights can change those rules too. [ADR 0011](adr/0011-guardrail-not-security-boundary.md) records this decision.

The scanner has limits too. It finds common formats, not every secret, and it cannot take back a key that was already pushed.
