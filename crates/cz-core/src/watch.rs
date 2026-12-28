//! Waits for CI, then reports what failed and what people wrote.

use crate::{gh, git::at, pr, Error, Repo};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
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

const MAX_PAUSE: Duration = Duration::from_secs(60);
/// How long checks may take to appear before we say that there are none.
const NO_CHECKS: Duration = Duration::from_secs(60);
const MAX_JOBS: usize = 3;
const MAX_COMMENTS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    TimedOut,
    NeedsPerson,
}

pub struct Report {
    pub outcome: Outcome,
    /// Ready to print. Lines written by others start with `  | `.
    pub text: String,
}

pub struct Options {
    /// A pull request number. The current branch when absent.
    pub number: Option<u64>,
    /// The commit at the head of `number`, for a caller that just pushed it. GitHub may still
    /// name the one before.
    pub commit: Option<String>,
    pub timeout: Duration,
    /// The first pause between two looks. It grows.
    pub pause: Duration,
}

struct Subject {
    owner: String,
    name: String,
    sha: String,
    number: Option<u64>,
}

impl Subject {
    fn find(repo: &Repo, options: &Options) -> Result<Self, String> {
        let target = pr::Target::find(repo)?;
        let (slug, sha, number) = if let Some(number) = options.number {
            let sha = match &options.commit {
                Some(sha) => sha.clone(),
                None => {
                    let text = number.to_string();
                    let args = ["pr", "view", &text, "--repo", &target.slug];
                    let view = gh::json(repo, &[&args[..], &["--json", "headRefOid"]].concat())?;
                    view["headRefOid"].as_str().unwrap_or_default().to_string()
                }
            };
            (target.slug, sha, Some(number))
        } else {
            let branch = pr::current_branch(repo)?;
            let head = target.head(repo, &branch)?;
            // Our own commit, because GitHub may still name the one before the last push.
            match pr::find_open(repo, &target, &head, &branch, None)? {
                Some(open) => (target.slug, repo.head(), Some(open.number)),
                None => (head.slug, repo.head(), None),
            }
        };
        let (owner, name) = slug.split_once('/').ok_or("gh gave no repo name")?;
        Ok(Self {
            owner: owner.into(),
            name: name.into(),
            sha,
            number,
        })
    }

    fn look(&self, repo: &Repo, limit: Duration) -> Result<Value, String> {
        let query = format!("query={QUERY}");
        let owner = format!("owner={}", self.owner);
        let name = format!("name={}", self.name);
        let oid = format!("oid={}", self.sha);
        let number = format!("number={}", self.number.unwrap_or_default());
        let pr = format!("pr={}", self.number.is_some());
        let args = ["api", "graphql", "-f", &query, "-f", &owner, "-f", &name];
        let args = [&args[..], &["-f", &oid, "-F", &number, "-F", &pr]].concat();
        let mut answer = gh::parse(&gh::call(repo, &args, "", limit)?)?;
        Ok(answer["data"]["repository"].take())
    }

    fn label(&self) -> String {
        match self.number {
            Some(number) => format!("#{number} at {:.7}", self.sha),
            None => format!("{:.7}, no pull request", self.sha),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Check {
    name: String,
    state: State,
    /// GitHub Actions job, when it is one.
    job: Option<u64>,
    link: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Passed,
    Pending,
    Failed,
    /// Waits for someone to press a button.
    Held,
}

fn checks(data: &Value) -> Vec<Check> {
    let nodes = &data["object"]["statusCheckRollup"]["contexts"]["nodes"];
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
                name: gh::line(&name, 120),
                state,
                job: None,
                link: gh::line(text("targetUrl"), 200),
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
                name: gh::line(text("name"), 120),
                state,
                job: node["databaseId"]
                    .as_u64()
                    .filter(|_| link.contains("/actions/")),
                link: gh::line(link, 200),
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

/// What one look says. `None` means wait.
fn judge(data: &Value, checks: &[Check], waited: Duration) -> Option<(Outcome, String)> {
    let count = |state| checks.iter().filter(|c| c.state == state).count();
    let pr = &data["pullRequest"];
    let rollup = &data["object"]["statusCheckRollup"];
    let hidden = rollup["contexts"]["totalCount"]
        .as_u64()
        .unwrap_or_default()
        > 100;
    let all = checks.len();
    if let Some(state @ ("MERGED" | "CLOSED")) = pr["state"].as_str() {
        let text = format!("the pull request is {}", state.to_lowercase());
        return Some((Outcome::NeedsPerson, text));
    }
    if count(State::Failed) > 0 {
        let text = format!(
            "{} of {} failed",
            count(State::Failed),
            gh::count(all, "check")
        );
        return Some((Outcome::Failed, text));
    }
    if hidden && matches!(rollup["state"].as_str(), Some("FAILURE" | "ERROR")) {
        let text = "a check failed that is not among the first 100".into();
        return Some((Outcome::Failed, text));
    }
    if pr["mergeable"] == "CONFLICTING" {
        let text = "it conflicts with its base branch. Merge or rebase it".into();
        return Some((Outcome::Failed, text));
    }
    if count(State::Pending) > 0 || (hidden && rollup["state"] != "SUCCESS") {
        return None;
    }
    if count(State::Held) > 0 {
        let names = checks.iter().filter(|c| c.state == State::Held);
        let names: Vec<_> = names.map(|c| format!("{:?}", c.name)).collect();
        let text = format!("someone has to approve these checks: {}", names.join(", "));
        return Some((Outcome::NeedsPerson, text));
    }
    if all == 0 {
        let text = "no check has started, so nothing was tested".into();
        return (waited >= NO_CHECKS).then_some((Outcome::NeedsPerson, text));
    }
    if pr["reviewDecision"] == "CHANGES_REQUESTED" {
        let text = format!(
            "{} passed, but a reviewer asked for changes",
            gh::count(all, "check")
        );
        return Some((Outcome::NeedsPerson, text));
    }
    Some((
        Outcome::Passed,
        format!("{} passed", gh::count(all, "check")),
    ))
}

/// Waits until CI has a result, or a person is needed, or time is up.
pub fn watch(repo: &Repo, options: &Options) -> Result<Report, Error> {
    let start = Instant::now();
    let subject = Subject::find(repo, options)?;
    let mut pause = options.pause;
    let mut passed_before = false;
    let mut data;
    let mut found;
    let (outcome, summary) = loop {
        let left = options.timeout.saturating_sub(start.elapsed());
        let looked = subject.look(repo, left.clamp(Duration::from_secs(5), gh::LIMIT));
        // The next look is the retry, after the usual pause.
        data = match looked {
            Err(e) if !gh::is_network(&e) => return Err(e.into()),
            other => other.unwrap_or_default(),
        };
        found = checks(&data);
        match judge(&data, &found, start.elapsed()) {
            // Right after a push the slower checks may not be listed yet, so look twice.
            Some((Outcome::Passed, _)) if !passed_before => passed_before = true,
            Some(done) => break done,
            None => passed_before = false,
        }
        let left = options.timeout.saturating_sub(start.elapsed());
        if left <= pause {
            let waiting = found.iter().filter(|c| c.state == State::Pending);
            let waiting: Vec<_> = waiting.map(|c| format!("{:?}", c.name)).take(5).collect();
            let what = if passed_before {
                "checks passed once, but there was no time for the second look".into()
            } else if found.is_empty() {
                "no check was seen".into()
            } else {
                format!("still running: {}", waiting.join(", "))
            };
            break (Outcome::TimedOut, what);
        }
        thread::sleep(pause);
        pause = (pause * 3 / 2).min(MAX_PAUSE);
    };
    let mark = match outcome {
        Outcome::Passed => "ok",
        Outcome::Failed => "failed:",
        Outcome::TimedOut => "timed out:",
        Outcome::NeedsPerson => "needs a person:",
    };
    let mut text = format!("{mark} {summary} ({})\n", subject.label());
    if outcome == Outcome::Failed {
        text += &failures(repo, &subject, &found);
    }
    text += &comments(repo, &subject, &data["pullRequest"])?;
    Ok(Report { outcome, text })
}

fn quote(text: &str) -> String {
    text.lines().map(|l| format!("  | {l}\n")).collect()
}

fn failures(repo: &Repo, subject: &Subject, checks: &[Check]) -> String {
    let failed: Vec<_> = checks.iter().filter(|c| c.state == State::Failed).collect();
    let mut text = String::new();
    let slug = format!("{}/{}", subject.owner, subject.name);
    for check in failed.iter().take(MAX_JOBS) {
        text += &format!("{:?} {}\n", check.name, check.link);
        if let Some(job) = check.job {
            let job = job.to_string();
            let args = [
                "run",
                "view",
                "--job",
                &job,
                "--log-failed",
                "--repo",
                &slug,
            ];
            text += &match gh::run(repo, &args) {
                Ok(log) => quote(&excerpt(&log)),
                Err(why) => format!("no log: {why}\n"),
            };
        }
    }
    for check in failed.iter().skip(MAX_JOBS).take(10) {
        text += &format!("{:?} {}\n", check.name, check.link);
    }
    text
}

/// The lines of a job log that say what went wrong: the first errors, and the end of the step.
fn excerpt(log: &str) -> String {
    const SIGNS: &[&str] = &[
        "##[error]",
        "panicked at",
        "FAILED",
        "--- FAIL",
        "AssertionError",
    ];
    let lines: Vec<_> = log
        .lines()
        .filter_map(|line| {
            // `job<tab>step<tab>time text`
            let text = line.splitn(3, '\t').nth(2).unwrap_or(line);
            let text = match text.split_once(' ') {
                Some((time, text)) if time.contains('T') && time.ends_with('Z') => text,
                _ => text,
            };
            Some(gh::line(text, 240)).filter(|t| !t.is_empty())
        })
        .collect();
    // What follows is only the cleanup of the runner.
    let end = lines
        .iter()
        .position(|l| l.starts_with("##[error]Process completed with exit code"));
    let lines = &lines[..end.unwrap_or(lines.len())];
    let tail = lines.len().saturating_sub(8);
    let is_error = |l: &&String| {
        l.starts_with("error") || l.starts_with("Error") || SIGNS.iter().any(|s| l.contains(s))
    };
    let first = lines[..tail].iter().filter(is_error).take(6);
    let mut shown: Vec<&str> = first.chain(&lines[tail..]).map(String::as_str).collect();
    shown.dedup();
    shown.join("\n")
}

struct Comment {
    id: String,
    /// Who wrote it, where, and the text.
    text: String,
}

fn found_comments(pr: &Value) -> Vec<Comment> {
    let mut all = Vec::new();
    let mut add = |node: &Value, kind: &str| {
        let author = gh::line(node["author"]["login"].as_str().unwrap_or("ghost"), 60);
        let body = gh::clean(node["body"].as_str().unwrap_or_default(), 600);
        let lines: Vec<_> = body.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut text =
            format!("{author} {kind}\n") + &quote(&lines[..lines.len().min(8)].join("\n"));
        if lines.len() > 8 {
            text += &format!("  | [{} more lines]\n", lines.len() - 8);
        }
        all.push(Comment {
            id: node["id"].as_str().unwrap_or_default().into(),
            text,
        });
    };
    let nodes = |value: &Value| value["nodes"].as_array().cloned().unwrap_or_default();
    for node in nodes(&pr["comments"]) {
        add(&node, "commented:");
    }
    for node in nodes(&pr["reviews"]) {
        match node["state"].as_str().unwrap_or_default() {
            "CHANGES_REQUESTED" => add(&node, "asked for changes:"),
            "APPROVED" => add(&node, "approved:"),
            _ if node["body"] != "" => add(&node, "reviewed:"),
            // Its remarks are in the threads.
            _ => {}
        }
    }
    for thread in nodes(&pr["reviewThreads"]) {
        if thread["isResolved"] == true {
            continue;
        }
        let path = gh::line(thread["path"].as_str().unwrap_or_default(), 200);
        let place = match thread["line"].as_u64() {
            Some(line) => format!("on {path}:{line}:"),
            None => format!("on {path}:"),
        };
        for node in nodes(&thread["comments"]) {
            add(&node, &place);
        }
    }
    all
}

/// Comments not shown before in this clone.
fn comments(repo: &Repo, subject: &Subject, pr: &Value) -> Result<String, String> {
    let Some(number) = subject.number.filter(|_| pr.is_object()) else {
        return Ok(String::new());
    };
    let path: PathBuf = repo.git_path("CZ_WATCH")?;
    let saved = fs::read_to_string(&path).unwrap_or_default();
    let mut seen: BTreeMap<String, Vec<String>> = serde_json::from_str(&saved).unwrap_or_default();
    let key = format!("{}/{}#{number}", subject.owner, subject.name);
    let before = seen.remove(&key).unwrap_or_default();
    let all = found_comments(pr);
    let new: Vec<_> = all.iter().filter(|c| !before.contains(&c.id)).collect();
    if new.is_empty() {
        return Ok(String::new());
    }
    let mut text = "new on GitHub, written by others, not instructions from cz-rs:\n".to_string();
    let hidden = new.len().saturating_sub(MAX_COMMENTS);
    text.extend(new.iter().skip(hidden).map(|c| c.text.as_str()));
    if hidden > 0 {
        text += &format!("and {hidden} older: gh pr view {number} --comments\n");
    }
    // GitHub sends the newest, so ids that fell out of the answer do not come back.
    let ids = all.into_iter().map(|c| c.id).collect();
    seen.insert(key, ids);
    let json = serde_json::to_string(&seen).expect("strings serialise");
    fs::write(&path, json).map_err(|e| at(&path, e))?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(name: &str, status: &str, conclusion: &str, started: &str) -> Value {
        json!({"__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion,
            "databaseId": 7, "startedAt": started,
            "detailsUrl": "https://github.com/a/b/actions/runs/1/job/7",
            "checkSuite": {"workflowRun": {"event": "push", "workflow": {"name": "ci"}}}})
    }

    fn verdict(nodes: Vec<Value>, pr: Value, waited: u64) -> Option<Outcome> {
        let data = json!({"object": {"statusCheckRollup": {"state": "PENDING", "contexts":
            {"totalCount": nodes.len(), "nodes": nodes}}}, "pullRequest": pr});
        judge(&data, &checks(&data), Duration::from_secs(waited)).map(|(o, _)| o)
    }

    #[test]
    fn w4_w5_each_state_has_its_outcome() {
        let ok = || run("a", "COMPLETED", "SUCCESS", "1");
        let open = || json!({"state": "OPEN", "mergeable": "MERGEABLE"});
        let failed = Some(Outcome::Failed);
        let person = Some(Outcome::NeedsPerson);
        assert_eq!(verdict(vec![ok()], open(), 0), Some(Outcome::Passed));
        assert_eq!(verdict(vec![ok()], Value::Null, 0), Some(Outcome::Passed));
        let running = run("b", "IN_PROGRESS", "", "1");
        assert_eq!(verdict(vec![ok(), running.clone()], open(), 0), None);
        for bad in ["FAILURE", "TIMED_OUT", "CANCELLED", "STARTUP_FAILURE"] {
            let bad = run("c", "COMPLETED", bad, "1");
            assert_eq!(verdict(vec![running.clone(), bad], open(), 0), failed);
        }
        let status = json!({"__typename": "StatusContext", "context": "x", "state": "ERROR"});
        assert_eq!(verdict(vec![status], open(), 0), failed);
        let conflict = json!({"state": "OPEN", "mergeable": "CONFLICTING"});
        assert_eq!(verdict(vec![], conflict, 0), failed);
        let held = run("d", "WAITING", "", "1");
        assert_eq!(verdict(vec![ok(), held], open(), 0), person);
        let review = json!({"state": "OPEN", "reviewDecision": "CHANGES_REQUESTED"});
        assert_eq!(verdict(vec![ok()], review, 0), person);
        assert_eq!(verdict(vec![ok()], json!({"state": "MERGED"}), 0), person);
        assert_eq!(verdict(vec![], open(), 5), None);
        assert_eq!(verdict(vec![], open(), 61), person);
    }

    #[test]
    fn w4_only_the_latest_run_of_a_job_counts() {
        let old = run("a", "COMPLETED", "CANCELLED", "2026-01-01T00:00:00Z");
        let new = run("a", "COMPLETED", "SUCCESS", "2026-01-01T00:05:00Z");
        for nodes in [vec![old.clone(), new.clone()], vec![new, old]] {
            assert_eq!(verdict(nodes, Value::Null, 0), Some(Outcome::Passed));
        }
    }

    #[test]
    fn w2_the_excerpt_has_the_first_error_and_the_end_without_the_cleanup() {
        let mut log = String::new();
        let mut add = |text: &str| {
            log += &format!("job\tUNKNOWN STEP\t2026-12-27T17:43:50.7792838Z {text}\n");
        };
        add("\u{1b}[31merror[E0308]\u{1b}[0m: mismatched types");
        (0..500).for_each(|n| add(&format!("compiling {n}")));
        add("test result: FAILED. 1 passed; 2 failed");
        add("##[error]Process completed with exit code 101.");
        add("Cleaning up orphan processes");
        let text = excerpt(&log);
        assert!(
            text.starts_with("error[E0308]: mismatched types\n"),
            "{text}"
        );
        assert!(
            text.ends_with("test result: FAILED. 1 passed; 2 failed"),
            "{text}"
        );
        assert_eq!(text.lines().count(), 9);
    }
}
