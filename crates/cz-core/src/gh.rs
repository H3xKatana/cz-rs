//! GitHub through its program `gh`. Only this file runs it, see `only_this_file_runs_gh`.

use crate::{
    host::{
        line, retry, Change, Check, Edit, Host, Issue, Landing, LeftQueue, Link, Look, New, Open,
        Place, Protection, Pull, PullState, Pulls, QueueEntry, QueueState, Remark, RuleSet, Said,
        State, Templates, To, LIMIT, MAX_CHECKS,
    },
    pr::Merge,
    protect::Rules,
    setup, Repo,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

mod rulesets;

/// Everything a look needs in one request. `gh pr view` has no review threads.
const QUERY: &str = "query($owner:String!,$name:String!,$oid:GitObjectID!,$number:Int!,$pr:Boolean!){
repository(owner:$owner,name:$name){
object(oid:$oid){... on Commit{statusCheckRollup{state contexts(first:100){totalCount nodes{__typename
... on CheckRun{name status conclusion databaseId detailsUrl startedAt checkSuite{workflowRun{event workflow{name}}}}
... on StatusContext{context state targetUrl description}}}}}}
pullRequest(number:$number)@include(if:$pr){state mergeable reviewDecision
comments(last:20){nodes{id author{login} body}}
reviews(last:20){nodes{id state author{login} body}}
reviewThreads(last:50){nodes{isResolved path line comments(last:5){nodes{id author{login} body}}}}}}}";

const QUEUE_QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){
id state baseRefName isMergeQueueEnabled
mergeQueueEntry{position state estimatedTimeToMerge}
timelineItems(last:1,itemTypes:REMOVED_FROM_MERGE_QUEUE_EVENT){nodes{... on RemovedFromMergeQueueEvent{
createdAt reason beforeCommit{statusCheckRollup{contexts(first:100){nodes{
... on CheckRun{name conclusion} ... on StatusContext{context state}}}}}}}}}}}";

/// Job logs can be huge and their end matters most, so only the last part is kept.
const MAX_OUTPUT: usize = 8 * 1024 * 1024;

/// Reads something. Tried again after a network error, so never use it to create anything.
fn run(repo: &Repo, args: &[&str]) -> Result<String, String> {
    retry(|| call(repo, args, "", LIMIT))
}

fn json(repo: &Repo, args: &[&str]) -> Result<Value, String> {
    parse(&run(repo, args)?)
}

fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("gh gave an answer cz-rs cannot read: {e}"))
}

/// Runs `gh` once with `input` on stdin, and stops it after `limit`.
fn call(repo: &Repo, args: &[&str], input: &str, limit: Duration) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    let mut child = Command::new("gh")
        .args(args)
        .current_dir(repo.dir())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .env_remove("GH_FORCE_TTY")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run gh: {e}. Install it from https://cli.github.com"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_string();
    // On its own thread, so a `gh` that never reads cannot keep us waiting.
    thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stdout = collect(child.stdout.take().expect("stdout is piped"));
    let stderr = collect(child.stderr.take().expect("stderr is piped"));
    let left = || deadline.saturating_duration_since(Instant::now());
    let read = |from: mpsc::Receiver<Vec<u8>>| from.recv_timeout(left()).ok();
    // Both close when gh ends, so waiting for them is waiting for gh.
    let (Some(out), Some(err)) = (read(stdout), read(stderr)) else {
        let _ = child.kill();
        let _ = child.wait();
        let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
        return Err(format!(
            "gh {what} timed out after {} seconds",
            limit.as_secs()
        ));
    };
    let status = child.wait().map_err(|e| format!("cannot run gh: {e}"))?;
    if status.success() {
        return Ok(String::from_utf8_lossy(&out).trim().to_string());
    }
    let why = line(&String::from_utf8_lossy(&err), 400);
    Err(if why.is_empty() {
        format!("gh failed with {status}")
    } else {
        format!("gh: {why}")
    })
}

/// Fails when GitHub did not see `workflow` build this file from `git_ref`. Without a login, or
/// with a `gh` from before attestations, nothing can be said and that is no failure.
pub(crate) fn attested(
    file: &Path,
    project: &str,
    workflow: &str,
    git_ref: &str,
) -> Result<(), String> {
    let here = Repo::at(".");
    let run = |args: &[&str]| call(&here, args, "", LIMIT);
    let verify = ["attestation", "verify"];
    if Github.missing("github.com").is_some() || run(&[&verify[..], &["--help"]].concat()).is_err()
    {
        return Ok(());
    }
    let file = file.display().to_string();
    let from = ["--repo", project, "--signer-workflow", workflow];
    let rest = ["--source-ref", git_ref, "--hostname", "github.com", &file];
    let checks = [&verify[..], &from, &rest].concat();
    // The reason comes after a list of what was tried.
    let why = |e: String| e.lines().last().unwrap_or_default().to_string();
    run(&checks).map(drop).map_err(why)
}

fn collect(mut from: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = vec![0; 64 * 1024];
        while let Ok(count @ 1..) = from.read(&mut buffer) {
            kept.extend_from_slice(&buffer[..count]);
            if kept.len() > 2 * MAX_OUTPUT {
                kept.drain(..kept.len() - MAX_OUTPUT);
            }
        }
        let _ = send.send(kept);
    });
    receive
}

pub(crate) struct Github;

impl Host for Github {
    fn name(&self) -> &'static str {
        "GitHub"
    }

    fn max_text(&self) -> usize {
        65_536
    }

    fn templates(&self) -> &'static Templates {
        &Templates {
            folders: &[".github/", "", "docs/"],
            change: &[
                "pull_request_template.md",
                "pull_request_template.txt",
                "pull_request_template",
            ],
            issues: ".github/issue_template/",
            issue: &["issue_template.md"],
            owners: &[".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"],
        }
    }

    fn command(&self, to: To) -> String {
        match to {
            To::ReadIssue => "gh issue view <number>".into(),
            To::ListMyIssues => "gh issue list --author @me".into(),
            To::MarkReady => "gh pr ready".into(),
            To::ReadComments(number) => format!("gh pr view {number} --comments"),
        }
    }

    fn place(&self, repo: &Repo) -> Result<Place, String> {
        let info = json(
            repo,
            &["repo", "view", "--json", "nameWithOwner,defaultBranchRef"],
        )?;
        let slug = info["nameWithOwner"].as_str().unwrap_or_default();
        if slug.is_empty() {
            return Err("gh does not know which GitHub repo this is".into());
        }
        let default = info["defaultBranchRef"]["name"].as_str();
        Ok(Place {
            slug: slug.into(),
            default_branch: default.unwrap_or("main").into(),
        })
    }

    fn open_changes(&self, repo: &Repo, slug: &str, branch: &str) -> Result<Vec<Open>, String> {
        let fields = "number,title,body,url,baseRefName,isDraft,headRepositoryOwner";
        let head = format!("--head={branch}");
        let args = ["pr", "list", "--repo", slug, &head];
        let list = json(
            repo,
            &[&args[..], &["--state", "open", "--json", fields]].concat(),
        )?;
        let open = list.as_array().into_iter().flatten().map(|pr| Open {
            number: pr["number"].as_u64().unwrap_or_default(),
            title: text(pr, "title"),
            body: text(pr, "body"),
            url: text(pr, "url"),
            base: text(pr, "baseRefName"),
            draft: pr["isDraft"] == true,
            owner: text(&pr["headRepositoryOwner"], "login"),
        });
        Ok(open.collect())
    }

    fn create_change(&self, repo: &Repo, slug: &str, new: &New) -> Result<(u64, String), String> {
        let head = match new.fork {
            Some(owner) => format!("--head={owner}:{}", new.branch),
            None => format!("--head={}", new.branch),
        };
        let base = format!("--base={}", new.base);
        let title = format!("--title={}", new.title);
        let mut args = vec!["pr", "create", "--repo", slug, &head, &base, &title];
        args.extend(["--body-file", "-"]);
        if new.draft {
            args.push("--draft");
        }
        created(&call(repo, &args, new.body, LIMIT)?)
            .ok_or_else(|| "gh did not print the address of the new pull request".into())
    }

    fn edit_change(&self, repo: &Repo, slug: &str, number: u64, edit: &Edit) -> Result<(), String> {
        let number = number.to_string();
        let title = edit.title.map(|t| format!("--title={t}"));
        let base = edit.base.map(|b| format!("--base={b}"));
        let mut args = vec!["pr", "edit", &number, "--repo", slug];
        args.extend(title.as_deref());
        args.extend(base.as_deref());
        if edit.body.is_some() {
            args.extend(["--body-file", "-"]);
        }
        call(repo, &args, edit.body.unwrap_or_default(), LIMIT).map(drop)
    }

    fn head_of(&self, repo: &Repo, slug: &str, number: u64) -> Result<String, String> {
        let number = number.to_string();
        let args = [
            "pr",
            "view",
            &number,
            "--repo",
            slug,
            "--json",
            "headRefOid",
        ];
        Ok(text(&json(repo, &args)?, "headRefOid"))
    }

    fn is_merged(&self, repo: &Repo, slug: &str, number: u64) -> Result<bool, String> {
        let number = number.to_string();
        let args = ["pr", "view", &number, "--repo", slug, "--json", "state"];
        Ok(json(repo, &args)?["state"] == "MERGED")
    }

    fn merge_change(
        &self,
        repo: &Repo,
        slug: &str,
        number: u64,
        sha: &str,
        how: Merge,
    ) -> Result<(), String> {
        let number = number.to_string();
        let args = ["pr", "merge", &number, "--repo", slug, how.option()];
        let args = [&args[..], &["--match-head-commit", sha]].concat();
        call(repo, &args, "", LIMIT).map(drop)
    }

    fn look(
        &self,
        repo: &Repo,
        slug: &str,
        sha: &str,
        number: Option<u64>,
        limit: Duration,
    ) -> Result<Look, String> {
        let (owner, name) = slug.split_once('/').ok_or("gh gave no repo name")?;
        let query = format!("query={QUERY}");
        let owner = format!("owner={owner}");
        let name = format!("name={name}");
        let oid = format!("oid={sha}");
        let pr = format!("pr={}", number.is_some());
        let number = format!("number={}", number.unwrap_or_default());
        let args = ["api", "graphql", "-f", &query, "-f", &owner, "-f", &name];
        let args = [&args[..], &["-f", &oid, "-F", &number, "-F", &pr]].concat();
        let answer = parse(&call(repo, &args, "", limit)?)?;
        Ok(read_look(&answer["data"]["repository"]))
    }

    fn job_log(&self, repo: &Repo, slug: &str, job: u64) -> Result<String, String> {
        let job = job.to_string();
        let args = ["run", "view", "--job", &job, "--log-failed", "--repo", slug];
        Ok(plain_log(&run(repo, &args)?))
    }

    fn search_issues(
        &self,
        repo: &Repo,
        slug: &str,
        words: &[String],
    ) -> Result<Vec<Issue>, String> {
        // GitHub accepts at most five ORs.
        let words = &words[..words.len().min(6)];
        let search = format!("--search={} in:title", words.join(" OR "));
        let args = ["issue", "list", "--repo", slug, "--state", "all", &search];
        issues(repo, &[&args[..], &["--limit", "50"]].concat())
    }

    fn my_issues(&self, repo: &Repo, slug: &str) -> Result<Vec<Issue>, String> {
        let args = [
            "issue", "list", "--repo", slug, "--state", "all", "--author", "@me",
        ];
        issues(repo, &[&args[..], &["--limit", "10"]].concat())
    }

    fn create_issue(
        &self,
        repo: &Repo,
        slug: &str,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<(u64, String), String> {
        let title = format!("--title={title}");
        let labels: Vec<_> = labels.iter().map(|l| format!("--label={l}")).collect();
        let mut args = vec!["issue", "create", "--repo", slug, &title];
        args.extend(["--body-file", "-"]);
        args.extend(labels.iter().map(String::as_str));
        created(&call(repo, &args, body, LIMIT)?)
            .ok_or_else(|| "gh did not print the address of the new issue".into())
    }

    fn release_page(&self, repo: &Repo, slug: &str, tag: &str) -> Result<Option<String>, String> {
        let args = ["release", "view", tag, "--repo", slug, "--json", "url"];
        match json(repo, &args) {
            Err(why) if why.contains("release not found") => Ok(None),
            page => page.map(|page| Some(text(&page, "url"))),
        }
    }

    fn pulls(&self, repo: &Repo, wanted: &Pulls) -> Result<Vec<Pull>, String> {
        let state = match wanted.state {
            PullState::Open => "open",
            PullState::Merged => "merged",
            PullState::Any => "all",
        };
        let mut fields =
            "number,headRefName,baseRefName,headRefOid,mergeCommit,isDraft,isCrossRepository"
                .to_string();
        if wanted.checks {
            fields += ",statusCheckRollup";
        }
        let mut args = vec!["pr", "list", "--state", state, "--json", &fields];
        match wanted.branch {
            Some(name) => args.extend(["--head", name]),
            None => args.extend(["--limit", "1000"]),
        }
        let list = json(repo, &args)?;
        let own = list.as_array().into_iter().flatten();
        let own = own.filter(|pr| pr["isCrossRepository"] != true);
        let pulls = own.map(|pr| Pull {
            number: pr["number"].as_u64().unwrap_or_default(),
            branch: text(pr, "headRefName"),
            base: text(pr, "baseRefName"),
            head: text(pr, "headRefOid"),
            merged_as: text(&pr["mergeCommit"], "oid"),
            draft: pr["isDraft"] == true,
            checks: rollup(&pr["statusCheckRollup"]),
        });
        Ok(pulls.collect())
    }

    fn land(&self, repo: &Repo, number: u64, sha: &str, method: &str) -> Result<Landing, String> {
        let method = format!("merge_method={method}");
        merge_async(repo, number, &method, sha)
    }

    fn queue_state(&self, repo: &Repo, number: u64) -> Result<QueueState, String> {
        let number = format!("number={number}");
        let query = format!("query={QUEUE_QUERY}");
        let args = [
            "api",
            "graphql",
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-F",
            &number,
            "-f",
            &query,
        ];
        let answer = json(repo, &args)?;
        Ok(read_queue(&answer["data"]["repository"]["pullRequest"]))
    }

    fn queue_offer(&self) -> &'static str {
        "GitHub offers one to repos owned by an organisation, and an admin turns it on"
    }

    /// GitHub queues several pull requests together only when it knows them as a stack.
    fn stack_to_link(&self, repo: &Repo, numbers: &[u64]) -> Result<Option<Link>, String> {
        let mut known = Vec::new();
        for number in numbers {
            let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}");
            known.push(json(repo, &["api", &path])?["stack"]["number"].as_u64());
        }
        let split = known.iter().take_while(|k| k.is_some()).count();
        let same = known[..split].iter().all(|k| *k == known[0]);
        if !same || known[split..].iter().any(Option::is_some) {
            let why =
                "GitHub has these PRs in different stacks. Unstack them on GitHub, then try again";
            return Err(why.into());
        }
        Ok((split < numbers.len()).then(|| Link {
            stack: known[0],
            numbers: numbers[split..].to_vec(),
        }))
    }

    fn link_stack(&self, repo: &Repo, link: &Link) -> Result<(), String> {
        let path = match link.stack {
            Some(stack) => format!("repos/{{owner}}/{{repo}}/stacks/{stack}/add"),
            None => "repos/{owner}/{repo}/stacks".into(),
        };
        let numbers = link.numbers.iter();
        let numbers: Vec<_> = numbers.map(|n| format!("pull_requests[]={n}")).collect();
        let mut args = vec!["api", "--method", "POST", &path];
        args.extend(numbers.iter().flat_map(|n| ["-F", n]));
        call(repo, &args, "", LIMIT).map(drop)
    }

    fn enqueue(&self, repo: &Repo, number: u64, sha: &str) -> Result<(), String> {
        merge_async(repo, number, "merge_action=merge_queue", sha).map(drop)
    }

    fn leave_queue(&self, repo: &Repo, id: &str) -> Result<(), String> {
        let id = format!("id={id}");
        let query = "query=mutation($id:ID!){dequeuePullRequest(input:{id:$id}){clientMutationId}}";
        run(repo, &["api", "graphql", "-f", &id, "-f", query]).map(drop)
    }

    fn me(&self, repo: &Repo) -> Option<String> {
        let login = run(repo, &["api", "user", "--jq", ".login"]).ok()?;
        Some(login).filter(|l| !l.is_empty())
    }

    fn in_team(&self, repo: &Repo, org: &str, team: &str, login: &str) -> Option<bool> {
        // It answers the same for "not a member" and "not visible".
        let path = format!("orgs/{org}/teams/{team}/memberships/{login}");
        Some(json(repo, &["api", &path]).ok()?["state"] == "active")
    }

    fn protection(&self, repo: &Repo, place: &Place) -> Result<Protection, String> {
        rulesets::read(repo, place)
    }

    fn protect(
        &self,
        repo: &Repo,
        slug: &str,
        name: &str,
        branch: &str,
        current: Option<&RuleSet>,
        rules: &Rules,
    ) -> Result<(), String> {
        rulesets::write(repo, slug, name, branch, current, rules)
    }

    fn other_protection(&self, repo: &Repo, slug: &str, branch: &str) -> Option<&'static str> {
        rulesets::has_classic(repo, slug, branch).then_some("classic branch protection rule")
    }

    fn people(&self, repo: &Repo, slug: &str) -> Option<usize> {
        rulesets::people(repo, slug)
    }

    fn recent_checks(&self, repo: &Repo, slug: &str, branch: &str) -> Option<BTreeSet<String>> {
        rulesets::recent_checks(repo, slug, branch)
    }

    fn missing(&self, server: &str) -> Option<String> {
        if setup::find("gh").is_none() {
            let why = "gh is not installed, pull requests and issues need it";
            return Some(format!("{why}. Get it from https://cli.github.com"));
        }
        let public = server == "ssh.github.com" || server.starts_with("github.com-");
        let server = if public { "github.com" } else { server };
        // Prints the token, which is dropped. `gh auth status` would use the network.
        let logged_in = Command::new("gh")
            .args(["auth", "token", "--hostname", server])
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let login = match server {
            "github.com" => "gh auth login".into(),
            _ => format!("gh auth login --hostname {server}"),
        };
        (!logged_in).then(|| format!("gh is not logged in. Run: {login}"))
    }
}

/// Asks GitHub to merge or queue, and waits for the answer.
fn merge_async(repo: &Repo, number: u64, how: &str, sha: &str) -> Result<Landing, String> {
    let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/merge-async");
    let sha = format!("sha={sha}");
    let args = ["api", "--method", "PUT", &path, "-f", how, "-f", &sha];
    // Sent once: a second request after a lost answer could meet a merged PR.
    let mut answer = parse(&call(repo, &args, "", LIMIT)?)?;
    let id = text(&answer["details"], "uuid");
    let result = format!("{path}/{id}");
    for _ in 0..120 {
        match text(&answer, "status").as_str() {
            "pending" => thread::sleep(Duration::from_secs(1)),
            "merged" => return Ok(Landing::Merged(text(&answer["details"], "sha"))),
            "enqueued" => return Ok(Landing::Queued),
            _ => {
                let why = text(&answer["details"], "message");
                return Err(format!("GitHub did not merge #{number}: {why}"));
            }
        }
        answer = json(repo, &["api", &result])?;
    }
    Err(format!(
        "GitHub is still working on #{number}. Look at it with: gh pr view {number}"
    ))
}

/// The checks that `gh pr list` prints.
fn rollup(list: &Value) -> Vec<Check> {
    let checks = list.as_array().into_iter().flatten().map(|check| {
        // Check runs have a name and a conclusion, commit statuses a context and a state.
        let name = check["name"].as_str().or_else(|| check["context"].as_str());
        let result = check["conclusion"].as_str().filter(|c| !c.is_empty());
        Check {
            name: name.unwrap_or("unnamed").into(),
            state: match result.or_else(|| check["state"].as_str()) {
                Some("SUCCESS" | "NEUTRAL" | "SKIPPED") => State::Passed,
                None | Some("PENDING" | "EXPECTED") => State::Pending,
                Some(_) => State::Failed,
            },
            job: None,
            link: String::new(),
        }
    });
    checks.collect()
}

/// Reads the answer to `QUEUE_QUERY`.
fn read_queue(pull: &Value) -> QueueState {
    let word = |value: &Value| {
        let word = value.as_str().unwrap_or("unknown");
        word.to_lowercase().replace('_', " ")
    };
    let entry = &pull["mergeQueueEntry"];
    let event = &pull["timelineItems"]["nodes"][0];
    let checks = &event["beforeCommit"]["statusCheckRollup"]["contexts"]["nodes"];
    let failed = checks.as_array().into_iter().flatten().filter(|c| {
        let result = c["conclusion"].as_str().or_else(|| c["state"].as_str());
        matches!(
            result,
            Some("FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "STARTUP_FAILURE")
        )
    });
    let failed = failed.filter_map(|c| c["name"].as_str().or_else(|| c["context"].as_str()));
    QueueState {
        id: text(pull, "id"),
        enabled: pull["isMergeQueueEnabled"] == true,
        ended: (pull["state"] != "OPEN").then(|| word(&pull["state"])),
        entry: entry["position"].as_u64().map(|position| QueueEntry {
            position,
            state: word(&entry["state"]),
            seconds_left: entry["estimatedTimeToMerge"].as_u64(),
        }),
        left: (!event.is_null()).then(|| LeftQueue {
            at: event["createdAt"]
                .as_str()
                .unwrap_or("an unknown time")
                .into(),
            reason: word(&event["reason"]),
            failed: failed.map(String::from).collect(),
        }),
    }
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().into()
}

fn issues(repo: &Repo, args: &[&str]) -> Result<Vec<Issue>, String> {
    let list = json(
        repo,
        &[args, &["--json", "number,title,state,url"]].concat(),
    )?;
    let found = list.as_array().into_iter().flatten().map(|issue| Issue {
        number: issue["number"].as_u64().unwrap_or_default(),
        title: text(issue, "title"),
        state: text(issue, "state"),
        url: text(issue, "url"),
    });
    Ok(found.collect())
}

/// Number and address from what `gh pr create` or `gh issue create` prints.
fn created(text: &str) -> Option<(u64, String)> {
    let url = text.lines().rev().find(|l| l.starts_with("https://"))?;
    let number = url.trim().rsplit('/').next()?.parse().ok()?;
    Some((number, url.into()))
}

/// Reads the answer to `QUERY`.
pub(crate) fn read_look(data: &Value) -> Look {
    let rollup = &data["object"]["statusCheckRollup"];
    let total = rollup["contexts"]["totalCount"].as_u64();
    let hidden = total.unwrap_or_default() > MAX_CHECKS as u64;
    let result = match rollup["state"].as_str() {
        Some("SUCCESS") => State::Passed,
        Some("FAILURE" | "ERROR") => State::Failed,
        _ => State::Pending,
    };
    let pr = &data["pullRequest"];
    Look {
        checks: checks(&rollup["contexts"]["nodes"]),
        unlisted: hidden.then_some(result),
        change: pr.is_object().then(|| Change {
            ended: match pr["state"].as_str() {
                Some("MERGED") => Some("merged"),
                Some("CLOSED") => Some("closed"),
                _ => None,
            },
            conflicts: pr["mergeable"] == "CONFLICTING",
            changes_requested: pr["reviewDecision"] == "CHANGES_REQUESTED",
            remarks: remarks(pr),
        }),
    }
}

fn checks(nodes: &Value) -> Vec<Check> {
    // A job that ran again is listed twice; only its latest run counts.
    let mut latest: BTreeMap<String, (&str, Check)> = BTreeMap::new();
    for node in nodes.as_array().into_iter().flatten() {
        let text = |key: &str| node[key].as_str().unwrap_or_default();
        let (key, check) = if node["__typename"] == "StatusContext" {
            let state = match text("state") {
                "SUCCESS" => State::Passed,
                "PENDING" | "EXPECTED" => State::Pending,
                _ => State::Failed,
            };
            let name = format!("{} {}", text("context"), text("description"));
            let check = Check {
                name,
                state,
                job: None,
                link: text("targetUrl").into(),
            };
            (text("context").to_string(), check)
        } else {
            let state = match (text("status"), text("conclusion")) {
                ("COMPLETED", "SUCCESS" | "NEUTRAL" | "SKIPPED") => State::Passed,
                ("COMPLETED", "ACTION_REQUIRED") | ("WAITING", _) => State::Held,
                ("COMPLETED", "STALE") => State::Pending,
                ("COMPLETED", _) => State::Failed,
                _ => State::Pending,
            };
            let run = &node["checkSuite"]["workflowRun"];
            let link = text("detailsUrl");
            let check = Check {
                name: text("name").into(),
                state,
                job: node["databaseId"]
                    .as_u64()
                    .filter(|_| link.contains("/actions/")),
                link: link.into(),
            };
            let key = format!(
                "{}\n{}\n{}",
                text("name"),
                run["workflow"]["name"],
                run["event"]
            );
            (key, check)
        };
        let started = text("startedAt");
        if latest
            .get(&key)
            .is_none_or(|(before, _)| *before <= started)
        {
            latest.insert(key, (started, check));
        }
    }
    latest.into_values().map(|(_, check)| check).collect()
}

fn remarks(pr: &Value) -> Vec<Remark> {
    let mut all = Vec::new();
    let mut add = |node: &Value, said: Said| {
        all.push(Remark {
            id: text(node, "id"),
            author: node["author"]["login"].as_str().unwrap_or("ghost").into(),
            said,
            body: text(node, "body"),
        });
    };
    let nodes = |value: &Value| value["nodes"].as_array().cloned().unwrap_or_default();
    for node in nodes(&pr["comments"]) {
        add(&node, Said::Comment);
    }
    for node in nodes(&pr["reviews"]) {
        match node["state"].as_str().unwrap_or_default() {
            "CHANGES_REQUESTED" => add(&node, Said::ChangesRequested),
            "APPROVED" => add(&node, Said::Approved),
            _ if node["body"] != "" => add(&node, Said::Review),
            // Its remarks are in the threads.
            _ => {}
        }
    }
    for thread in nodes(&pr["reviewThreads"]) {
        if thread["isResolved"] == true {
            continue;
        }
        for node in nodes(&thread["comments"]) {
            add(
                &node,
                Said::On(text(&thread, "path"), thread["line"].as_u64()),
            );
        }
    }
    all
}

/// A job log without job, step and time, and without the cleanup of the runner at its end.
pub(crate) fn plain_log(log: &str) -> String {
    const END: &str = "##[error]Process completed with exit code";
    let mut out = String::new();
    for row in log.lines() {
        // `job<tab>step<tab>time text`
        let text = row.splitn(3, '\t').nth(2).unwrap_or(row);
        let text = match text.split_once(' ') {
            Some((time, text)) if time.contains('T') && time.ends_with('Z') => text,
            _ => text,
        };
        if text.contains(END) && line(text, 240).starts_with(END) {
            break;
        }
        out.push_str(text);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn sources(dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if fs::read_to_string(&path).is_ok_and(|text| text.contains("\"gh\"")) {
                found.push(path.file_name().unwrap().to_str().unwrap().into());
            }
        }
    }

    /// Its functions are private, so another file could only start the program by name.
    #[test]
    fn only_this_file_runs_gh() {
        let mut found = Vec::new();
        for dir in ["src", "../cz-rs/src"] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
            sources(&dir, &mut found);
        }
        found.sort();
        // The guard only compares the name with what an agent wants to run.
        assert_eq!(found, ["gh.rs", "guard.rs"], "put the call behind `Host`");
    }

    #[test]
    fn t2_reads_the_address_of_what_was_created() {
        let text = "Warning: 1 uncommitted change\nhttps://github.com/a/b/pull/12\n";
        assert_eq!(
            created(text),
            Some((12, "https://github.com/a/b/pull/12".into()))
        );
        assert_eq!(created("https://github.com/a/b/tree/x"), None);
        assert_eq!(created(""), None);
    }
}
