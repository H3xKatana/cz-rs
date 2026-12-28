//! GitHub's merge queue: add, follow and remove pull requests.
//! Without a queue on the repo, `stack::land` gives the same guarantee one PR at a time.

use crate::{
    approve::{self, Person},
    gh,
    stack::{current, merge_request, submitted, Branch, Report, Stacks},
    Config, Error, Repo,
};
use serde_json::Value;

const STATE: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){
id state baseRefName isMergeQueueEnabled
mergeQueueEntry{position state estimatedTimeToMerge}
timelineItems(last:1,itemTypes:REMOVED_FROM_MERGE_QUEUE_EVENT){nodes{... on RemovedFromMergeQueueEvent{
createdAt reason beforeCommit{statusCheckRollup{contexts(first:100){nodes{
... on CheckRun{name conclusion} ... on StatusContext{context state}}}}}}}}}}}";

fn state(repo: &Repo, number: u64) -> Result<Value, String> {
    let number = format!("number={number}");
    let query = format!("query={STATE}");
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
    let mut answer = gh::json(repo, &args)?;
    Ok(answer["data"]["repository"]["pullRequest"].take())
}

/// The newest PR of a branch, whatever its state.
fn newest(repo: &Repo, name: &str) -> Result<Option<u64>, String> {
    let fields = "number,isCrossRepository";
    let list = [
        "pr", "list", "--head", name, "--state", "all", "--json", fields,
    ];
    let prs = gh::json(repo, &list)?;
    let prs = prs.as_array().into_iter().flatten();
    let own = prs.filter(|pr| pr["isCrossRepository"] != true);
    Ok(own.filter_map(|pr| pr["number"].as_u64()).max())
}

fn describe(pull: &Value) -> String {
    let word = |value: &Value| {
        let word = value.as_str().unwrap_or("unknown");
        word.to_lowercase().replace('_', " ")
    };
    if pull["state"] != "OPEN" {
        return word(&pull["state"]);
    }
    let entry = &pull["mergeQueueEntry"];
    if let Some(position) = entry["position"].as_u64() {
        let mut line = format!("position {position}, {}", word(&entry["state"]));
        if let Some(seconds) = entry["estimatedTimeToMerge"].as_u64() {
            line += &format!(", about {} min left", seconds.div_ceil(60));
        }
        return line;
    }
    let event = &pull["timelineItems"]["nodes"][0];
    if event.is_null() {
        return "not in the queue".into();
    }
    let checks = &event["beforeCommit"]["statusCheckRollup"]["contexts"]["nodes"];
    let failed: Vec<_> = checks
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            let result = c["conclusion"].as_str().or_else(|| c["state"].as_str());
            matches!(
                result,
                Some("FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "STARTUP_FAILURE")
            )
        })
        .filter_map(|c| c["name"].as_str().or_else(|| c["context"].as_str()))
        .collect();
    let mut line = format!(
        "left the queue at {}: {}",
        event["createdAt"].as_str().unwrap_or("an unknown time"),
        word(&event["reason"])
    );
    if !failed.is_empty() {
        line += &format!(", failed: {}", failed.join(", "));
    }
    line + ". Fix it, then: cz-rs stack submit, cz-rs queue add"
}

/// One line for each branch of the stack, or for the current branch alone.
pub fn status(repo: &Repo) -> Result<Report, Error> {
    let here = current(repo)?;
    let stacks = Stacks::load(repo)?;
    let names = match stacks.contains(&here) {
        true => stacks.whole(&here)?.into_iter().map(|b| b.name).collect(),
        false => vec![here],
    };
    let mut lines = Vec::new();
    for name in names {
        lines.push(match newest(repo, &name)? {
            Some(number) => format!("{name} #{number}: {}", describe(&state(repo, number)?)),
            None => format!("{name}: no PR"),
        });
    }
    Ok(Report {
        lines,
        complete: true,
    })
}

/// Adds the current PR and every PR below it. GitHub tests and merges them from the bottom up.
pub fn add(repo: &Repo, config: &Config, person: Person) -> Result<Report, Error> {
    let list: Vec<Branch> = Stacks::load(repo)?.below(&current(repo)?)?;
    let mut numbers = Vec::new();
    for branch in &list {
        numbers.push(submitted(repo, branch, "")?.0);
    }
    let (bottom, top) = (&list[0], &list[list.len() - 1]);
    // The bottom PR targets the trunk, so its answer is about the trunk's queue.
    if state(repo, numbers[0])?["isMergeQueueEnabled"] != true {
        let why = format!("{0} has no merge queue. GitHub offers one to repos owned by an organisation, and an admin turns it on for {0}. Without it, merge one tested PR at a time: cz-rs stack land", bottom.parent);
        return Err(Error::Other(why));
    }
    let mut plan = vec!["cz-rs queue add".to_string()];
    // GitHub queues several PRs together only when it knows them as a stack.
    let link = match list.len() {
        1 => None,
        _ => link(repo, &numbers)?,
    };
    if link.is_some() {
        plan.push("tell GitHub that these PRs are a stack".into());
    }
    for (branch, number) in list.iter().zip(&numbers) {
        let commit = &branch.tip[..9];
        plan.push(format!(
            "queue #{number} ({}, {commit}) to merge into {} when its checks pass",
            branch.name, bottom.parent
        ));
    }
    approve::require(repo, config, &plan.join("\n"), person)?;
    if let Some(args) = link {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        gh::call(repo, &args, "", gh::LIMIT)?;
    }
    let sha = format!("sha={}", top.tip);
    let number = numbers[numbers.len() - 1];
    merge_request(repo, number, &["merge_action=merge_queue", &sha])?;
    let numbers: Vec<_> = numbers.iter().map(|n| format!("#{n}")).collect();
    Ok(Report {
        lines: vec![format!(
            "ok queued {}. Follow with: cz-rs queue",
            numbers.join(", ")
        )],
        complete: true,
    })
}

/// The `gh` call that makes GitHub know these PRs as one stack, or none when it already does.
fn link(repo: &Repo, numbers: &[u64]) -> Result<Option<Vec<String>>, Error> {
    let mut known = Vec::new();
    for number in numbers {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}");
        known.push(gh::json(repo, &["api", &path])?["stack"]["number"].as_u64());
    }
    let split = known.iter().take_while(|k| k.is_some()).count();
    let same = known[..split].iter().all(|k| *k == known[0]);
    if !same || known[split..].iter().any(Option::is_some) {
        let why =
            "GitHub has these PRs in different stacks. Unstack them on GitHub, then try again";
        return Err(Error::Other(why.into()));
    }
    if split == numbers.len() {
        return Ok(None);
    }
    let path = match known[0] {
        Some(stack) => format!("repos/{{owner}}/{{repo}}/stacks/{stack}/add"),
        None => "repos/{owner}/{repo}/stacks".into(),
    };
    let mut args: Vec<String> = ["api", "--method", "POST"].map(String::from).into();
    args.push(path);
    for number in &numbers[split..] {
        args.extend(["-F".into(), format!("pull_requests[]={number}")]);
    }
    Ok(Some(args))
}

/// Takes the current PR out of the queue.
pub fn remove(repo: &Repo, config: &Config, person: Person) -> Result<Report, Error> {
    let name = current(repo)?;
    let none = || Error::Other(format!("{name} is not in the queue"));
    let number = newest(repo, &name)?.ok_or_else(none)?;
    let pull = state(repo, number)?;
    if pull["mergeQueueEntry"].is_null() {
        return Err(none());
    }
    let plan = format!("cz-rs queue remove\ntake #{number} ({name}) out of the merge queue, with the PRs stacked on it");
    approve::require(repo, config, &plan, person)?;
    let id = format!("id={}", pull["id"].as_str().unwrap_or_default());
    let query = "query=mutation($id:ID!){dequeuePullRequest(input:{id:$id}){clientMutationId}}";
    gh::run(repo, &["api", "graphql", "-f", &id, "-f", query])?;
    Ok(Report {
        lines: vec![format!("ok #{number} left the queue")],
        complete: true,
    })
}
