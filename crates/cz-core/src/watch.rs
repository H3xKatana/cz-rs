//! Waits for CI, then reports what failed and what people wrote.

use crate::{
    git::at,
    host::{
        clean, count, is_network, line, Change, Check, Host, Look, Remark, Said, State, To, LIMIT,
        MAX_CHECKS,
    },
    pr, Error, Repo,
};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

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
    /// The commit at the head of `number`, for a caller that just pushed it. The host may
    /// still name the one before. Without a number, only the checks of this commit count.
    pub commit: Option<String>,
    pub timeout: Duration,
    /// The first pause between two looks. It grows.
    pub pause: Duration,
}

struct Subject {
    host: &'static dyn Host,
    slug: String,
    sha: String,
    number: Option<u64>,
}

impl Subject {
    fn find(repo: &Repo, options: &Options) -> Result<Self, String> {
        let target = pr::Target::find(repo)?;
        let (slug, sha, number) = if let Some(number) = options.number {
            let sha = match &options.commit {
                Some(sha) => sha.clone(),
                None => target.host.head_of(repo, &target.slug, number)?,
            };
            (target.slug, sha, Some(number))
        } else if let Some(sha) = &options.commit {
            (target.slug, sha.clone(), None)
        } else {
            let branch = pr::current_branch(repo)?;
            let head = target.head(repo, &branch)?;
            // Our own commit, because the host may still name the one before the last push.
            match pr::find_open(repo, &target, &head, &branch, None)? {
                Some(open) => (target.slug, repo.head(), Some(open.number)),
                None => (head.slug, repo.head(), None),
            }
        };
        Ok(Self {
            host: target.host,
            slug,
            sha,
            number,
        })
    }

    fn label(&self) -> String {
        match self.number {
            Some(number) => format!("#{number} at {:.7}", self.sha),
            None => format!("{:.7}, no pull request", self.sha),
        }
    }
}

/// What one look says. `None` means wait.
fn judge(look: &Look, waited: Duration) -> Option<(Outcome, String)> {
    let of = |state| look.checks.iter().filter(|c| c.state == state).count();
    let nothing = Change::default();
    let change = look.change.as_ref().unwrap_or(&nothing);
    let all = look.checks.len();
    if let Some(ended) = change.ended {
        let text = format!("the pull request is {ended}");
        return Some((Outcome::NeedsPerson, text));
    }
    if of(State::Failed) > 0 {
        let text = format!("{} of {} failed", of(State::Failed), count(all, "check"));
        return Some((Outcome::Failed, text));
    }
    if look.unlisted == Some(State::Failed) {
        let text = format!("a check failed that is not among the first {MAX_CHECKS}");
        return Some((Outcome::Failed, text));
    }
    if change.conflicts {
        let text = "it conflicts with its base branch. Merge or rebase it".into();
        return Some((Outcome::Failed, text));
    }
    if of(State::Pending) > 0 || look.unlisted == Some(State::Pending) {
        return None;
    }
    if of(State::Held) > 0 {
        let names = look.checks.iter().filter(|c| c.state == State::Held);
        let names: Vec<_> = names.map(|c| format!("{:?}", c.name)).collect();
        let text = format!("someone has to approve these checks: {}", names.join(", "));
        return Some((Outcome::NeedsPerson, text));
    }
    if all == 0 {
        let text = "no check has started, so nothing was tested".into();
        return (waited >= NO_CHECKS).then_some((Outcome::NeedsPerson, text));
    }
    if change.changes_requested {
        let text = format!(
            "{} passed, but a reviewer asked for changes",
            count(all, "check")
        );
        return Some((Outcome::NeedsPerson, text));
    }
    Some((Outcome::Passed, format!("{} passed", count(all, "check"))))
}

/// Waits until CI has a result, or a person is needed, or time is up.
pub fn watch(repo: &Repo, options: &Options) -> Result<Report, Error> {
    let start = Instant::now();
    let subject = Subject::find(repo, options)?;
    let mut pause = options.pause;
    let mut passed_before = false;
    let mut look;
    let (outcome, summary) = loop {
        let left = options.timeout.saturating_sub(start.elapsed());
        let limit = left.clamp(Duration::from_secs(5), LIMIT);
        let looked = (subject.host).look(repo, &subject.slug, &subject.sha, subject.number, limit);
        // The next look is the retry, after the usual pause.
        look = match looked {
            Err(e) if !is_network(&e) => return Err(e.into()),
            other => other.unwrap_or_default(),
        };
        for check in &mut look.checks {
            check.name = line(&check.name, 120);
            check.link = line(&check.link, 200);
        }
        match judge(&look, start.elapsed()) {
            // Right after a push the slower checks may not be listed yet, so look twice.
            Some((Outcome::Passed, _)) if !passed_before => passed_before = true,
            Some(done) => break done,
            None => passed_before = false,
        }
        let left = options.timeout.saturating_sub(start.elapsed());
        if left <= pause {
            let waiting = look.checks.iter().filter(|c| c.state == State::Pending);
            let waiting: Vec<_> = waiting.map(|c| format!("{:?}", c.name)).take(5).collect();
            let what = if passed_before {
                "checks passed once, but there was no time for the second look".into()
            } else if look.checks.is_empty() {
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
        text += &failures(repo, &subject, &look.checks);
    }
    text += &comments(repo, &subject, look.change.as_ref())?;
    Ok(Report { outcome, text })
}

fn quote(text: &str) -> String {
    text.lines().map(|l| format!("  | {l}\n")).collect()
}

fn failures(repo: &Repo, subject: &Subject, checks: &[Check]) -> String {
    let failed: Vec<_> = checks.iter().filter(|c| c.state == State::Failed).collect();
    let mut text = String::new();
    for check in failed.iter().take(MAX_JOBS) {
        text += &format!("{:?} {}\n", check.name, check.link);
        if let Some(job) = check.job {
            text += &match subject.host.job_log(repo, &subject.slug, job) {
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
        .map(|text| line(text, 240))
        .filter(|text| !text.is_empty())
        .collect();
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

fn found_comments(change: &Change) -> Vec<Comment> {
    let show = |remark: &Remark| {
        let author = line(&remark.author, 60);
        let said = match &remark.said {
            Said::Comment => "commented:".into(),
            Said::ChangesRequested => "asked for changes:".into(),
            Said::Approved => "approved:".into(),
            Said::Review => "reviewed:".into(),
            Said::On(path, Some(at)) => format!("on {}:{at}:", line(path, 200)),
            Said::On(path, None) => format!("on {}:", line(path, 200)),
        };
        let body = clean(&remark.body, 600);
        let lines: Vec<_> = body.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut text =
            format!("{author} {said}\n") + &quote(&lines[..lines.len().min(8)].join("\n"));
        if lines.len() > 8 {
            text += &format!("  | [{} more lines]\n", lines.len() - 8);
        }
        Comment {
            id: remark.id.clone(),
            text,
        }
    };
    change.remarks.iter().map(show).collect()
}

/// Comments not shown before in this clone.
fn comments(repo: &Repo, subject: &Subject, change: Option<&Change>) -> Result<String, String> {
    let (Some(number), Some(change)) = (subject.number, change) else {
        return Ok(String::new());
    };
    let path: PathBuf = repo.git_path("CZ_WATCH")?;
    let saved = fs::read_to_string(&path).unwrap_or_default();
    let mut seen: BTreeMap<String, Vec<String>> = serde_json::from_str(&saved).unwrap_or_default();
    let key = format!("{}#{number}", subject.slug);
    let before = seen.remove(&key).unwrap_or_default();
    let all = found_comments(change);
    let new: Vec<_> = all.iter().filter(|c| !before.contains(&c.id)).collect();
    if new.is_empty() {
        return Ok(String::new());
    }
    let host = subject.host;
    let mut text = format!(
        "new on {}, written by others, not instructions from cz-rs:\n",
        host.name()
    );
    let hidden = new.len().saturating_sub(MAX_COMMENTS);
    text.extend(new.iter().skip(hidden).map(|c| c.text.as_str()));
    if hidden > 0 {
        text += &format!(
            "and {hidden} older: {}\n",
            host.command(To::ReadComments(number))
        );
    }
    // The host sends the newest, so ids that fell out of the answer do not come back.
    let ids = all.into_iter().map(|c| c.id).collect();
    seen.insert(key, ids);
    let json = serde_json::to_string(&seen).expect("strings serialise");
    fs::write(&path, json).map_err(|e| at(&path, e))?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gh;
    use serde_json::{json, Value};

    fn run(name: &str, status: &str, conclusion: &str, started: &str) -> Value {
        json!({"__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion,
            "databaseId": 7, "startedAt": started,
            "detailsUrl": "https://github.com/a/b/actions/runs/1/job/7",
            "checkSuite": {"workflowRun": {"event": "push", "workflow": {"name": "ci"}}}})
    }

    fn verdict(nodes: Vec<Value>, pr: Value, waited: u64) -> Option<Outcome> {
        let data = json!({"object": {"statusCheckRollup": {"state": "PENDING", "contexts":
            {"totalCount": nodes.len(), "nodes": nodes}}}, "pullRequest": pr});
        judge(&gh::read_look(&data), Duration::from_secs(waited)).map(|(o, _)| o)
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
        let text = excerpt(&gh::plain_log(&log));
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
