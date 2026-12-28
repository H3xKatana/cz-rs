//! Commands for branches, worktrees and undo.

use clap::{Args, Subcommand};
use cz_core::{config, flow, undo, Error, Repo};
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum Cmd {
    /// Start a branch from the up-to-date base
    Start {
        /// Such as feat/add-login
        name: String,
        /// Issue number to put in the name
        #[arg(long)]
        issue: Option<String>,
        /// Give the branch its own folder, so nothing here changes
        #[arg(short, long, value_name = "PATH", num_args = 0..=1, require_equals = true)]
        worktree: Option<Option<PathBuf>>,
        /// Take uncommitted changes along
        #[arg(long, conflicts_with = "worktree")]
        carry: bool,
        /// Use the last known state of the remote
        #[arg(long)]
        offline: bool,
    },
    /// Merge the base into the current branch
    Sync {
        /// Use the last known state of the remote
        #[arg(long)]
        offline: bool,
    },
    /// Remove merged branches and their worktrees
    Finish(Finish),
    /// Reverse the last commit, start, sync or finish made here
    Undo,
}

#[derive(Args)]
pub struct Finish {
    /// Branches to remove [default: the current one]
    branches: Vec<String>,
    /// Remove every merged branch that is not in use here
    #[arg(long, conflicts_with = "branches")]
    all: bool,
    /// Only show what would be removed
    #[arg(short = 'n', long)]
    dry_run: bool,
    /// Also remove worktrees with ignored files that git cannot restore
    #[arg(long)]
    discard_ignored: bool,
    /// Use the last known state of the remote
    #[arg(long)]
    offline: bool,
}

pub fn run(repo: &Repo, command: Cmd) -> Result<i32, Error> {
    match command {
        Cmd::Start {
            name,
            issue,
            worktree,
            carry,
            offline,
        } => {
            let options = flow::StartOptions {
                issue,
                worktree,
                carry,
                offline,
            };
            let done = flow::start(repo, &config::load(repo)?, &name, &options)?;
            let place = done.worktree.map(|p| format!(" in {}", p.display()));
            println!(
                "ok {} from {} {}{}",
                done.branch,
                done.base,
                done.hash,
                place.unwrap_or_default()
            );
            Ok(0)
        }
        Cmd::Sync { offline } => {
            let done = flow::sync(repo, &config::load(repo)?, offline)?;
            match done.commits {
                0 => println!("ok {} already has all of {}", done.branch, done.base),
                n => println!("ok {} has {n} new commits from {}", done.branch, done.base),
            }
            Ok(0)
        }
        Cmd::Finish(args) => finish(repo, args),
        Cmd::Undo => {
            println!("ok {}", undo::undo(repo)?);
            Ok(0)
        }
    }
}

fn finish(repo: &Repo, args: Finish) -> Result<i32, Error> {
    let options = flow::FinishOptions {
        branches: args.branches,
        all: args.all,
        dry_run: args.dry_run,
        discard_ignored: args.discard_ignored,
        offline: args.offline,
    };
    let report = flow::finish(repo, &config::load(repo)?, &options)?;
    let mut kept = 0;
    for outcome in &report.outcomes {
        let branch = &outcome.branch;
        let done = match &outcome.result {
            Ok(done) => done,
            Err(why) => {
                kept += 1;
                println!("kept {branch}: {why}");
                continue;
            }
        };
        let word = if args.dry_run {
            "would remove"
        } else {
            "removed"
        };
        let tip = flow::short(&done.tip);
        let (mut place, mut restore) = (String::new(), format!("git branch {branch} {tip}"));
        if let Some(path) = &done.worktree {
            place = format!(" and {}", path.display());
            restore += &format!(" && git worktree add '{}' {branch}", path.display());
        }
        println!(
            "{word} {branch}{place}: merged in {} {}. Restore: {restore}",
            report.base,
            flow::short(&done.merged_in)
        );
    }
    if report.outcomes.is_empty() {
        println!("ok no branches besides {}", report.base);
    }
    if let Some(path) = report.go_to {
        println!("Your folder is gone. Next: cd '{}'", path.display());
    }
    Ok(i32::from(kept > 0 && !args.all))
}
