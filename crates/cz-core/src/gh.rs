//! GitHub through its program `gh`: the only file that knows either.

use crate::{
    host::{
        line, retry, Change, Check, Edit, Host, Issue, Look, New, Open, Place, Remark, Said, State,
        Templates, To, LIMIT, MAX_CHECKS,
    },
    pr::Merge,
    Repo,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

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

/// Job logs can be huge and their end matters most, so only the last part is kept.
const MAX_OUTPUT: usize = 8 * 1024 * 1024;

/// Reads something. Tried again after a network error, so never use it to create anything.
pub(crate) fn run(repo: &Repo, args: &[&str]) -> Result<String, String> {
    retry(|| call(repo, args, "", LIMIT))
}

pub(crate) fn json(repo: &Repo, args: &[&str]) -> Result<Value, String> {
    parse(&run(repo, args)?)
}

pub(crate) fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("gh gave an answer cz-rs cannot read: {e}"))
}

/// Runs `gh` once with `input` on stdin, and stops it after `limit`.
pub(crate) fn call(
    repo: &Repo,
    args: &[&str],
    input: &str,
    limit: Duration,
) -> Result<String, String> {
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
