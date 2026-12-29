//! The host's merge queue: add, follow and remove pull requests.
//! Without a queue on the repo, `stack::land` gives the same guarantee one PR at a time.

use crate::{
    approve::{self, Person},
    host::{self, line, Host, PullState, Pulls, QueueState},
    stack::{current, submitted, Branch, Report, Stacks},
    Config, Error, Repo,
};

/// The newest PR of a branch, whatever its state.
fn newest(repo: &Repo, host: &dyn Host, name: &str) -> Result<Option<u64>, String> {
    let wanted = Pulls {
        branch: Some(name),
        state: PullState::Any,
        checks: false,
    };
    let prs = host.pulls(repo, &wanted)?;
    Ok(prs.iter().map(|pr| pr.number).max())
}

fn describe(pull: &QueueState) -> String {
    if let Some(ended) = &pull.ended {
        return ended.clone();
    }
    if let Some(entry) = &pull.entry {
        let mut line = format!("position {}, {}", entry.position, entry.state);
        if let Some(seconds) = entry.seconds_left {
            line += &format!(", about {} min left", seconds.div_ceil(60));
        }
        return line;
    }
    let Some(left) = &pull.left else {
        return "not in the queue".into();
    };
    let mut text = format!("left the queue at {}: {}", left.at, left.reason);
    if !left.failed.is_empty() {
        let failed: Vec<_> = left.failed.iter().map(|name| line(name, 120)).collect();
        text += &format!(", failed: {}", failed.join(", "));
    }
    text + ". Fix it, then: cz-rs stack submit, cz-rs queue add"
}

/// One line for each branch of the stack, or for the current branch alone.
pub fn status(repo: &Repo) -> Result<Report, Error> {
    let host = host::of(repo)?.host;
    let here = current(repo)?;
    let stacks = Stacks::load(repo)?;
    let names = match stacks.contains(&here) {
        true => stacks.whole(&here)?.into_iter().map(|b| b.name).collect(),
        false => vec![here],
    };
    let mut lines = Vec::new();
    for name in names {
        lines.push(match newest(repo, host, &name)? {
            Some(number) => {
                let state = host.queue_state(repo, number)?;
                format!("{name} #{number}: {}", describe(&state))
            }
            None => format!("{name}: no PR"),
        });
    }
    Ok(Report {
        lines,
        complete: true,
    })
}

/// Adds the current PR and every PR below it. The host tests and merges them from the bottom up.
pub fn add(repo: &Repo, config: &Config, person: Person) -> Result<Report, Error> {
    let host = host::of(repo)?.host;
    let list: Vec<Branch> = Stacks::load(repo)?.below(&current(repo)?)?;
    let mut numbers = Vec::new();
    for branch in &list {
        numbers.push(submitted(repo, branch, false)?.number);
    }
    let (bottom, top) = (&list[0], &list[list.len() - 1]);
    // The bottom PR targets the trunk, so its answer is about the trunk's queue.
    if !host.queue_state(repo, numbers[0])?.enabled {
        let why = format!("{0} has no merge queue. {1} for {0}. Without it, merge one tested PR at a time: cz-rs stack land", bottom.parent, host.queue_offer());
        return Err(Error::Other(why));
    }
    let mut plan = vec!["cz-rs queue add".to_string()];
    let link = match list.len() {
        1 => None,
        _ => host.stack_to_link(repo, &numbers)?,
    };
    if link.is_some() {
        plan.push(format!("tell {} that these PRs are a stack", host.name()));
    }
    for (branch, number) in list.iter().zip(&numbers) {
        let commit = &branch.tip[..9];
        plan.push(format!(
            "queue #{number} ({}, {commit}) to merge into {} when its checks pass",
            branch.name, bottom.parent
        ));
    }
    approve::require(repo, config, &plan.join("\n"), person)?;
    if let Some(link) = link {
        host.link_stack(repo, &link)?;
    }
    host.enqueue(repo, numbers[numbers.len() - 1], &top.tip)?;
    let numbers: Vec<_> = numbers.iter().map(|n| format!("#{n}")).collect();
    Ok(Report {
        lines: vec![format!(
            "ok queued {}. Follow with: cz-rs queue",
            numbers.join(", ")
        )],
        complete: true,
    })
}

/// Takes the current PR out of the queue.
pub fn remove(repo: &Repo, config: &Config, person: Person) -> Result<Report, Error> {
    let host = host::of(repo)?.host;
    let name = current(repo)?;
    let none = || Error::Other(format!("{name} is not in the queue"));
    let number = newest(repo, host, &name)?.ok_or_else(none)?;
    let pull = host.queue_state(repo, number)?;
    if pull.entry.is_none() {
        return Err(none());
    }
    let plan = format!("cz-rs queue remove\ntake #{number} ({name}) out of the merge queue, with the PRs stacked on it");
    approve::require(repo, config, &plan, person)?;
    host.leave_queue(repo, &pull.id)?;
    Ok(Report {
        lines: vec![format!("ok #{number} left the queue")],
        complete: true,
    })
}
