//! Commands for branches, worktrees, undo, releases and splitting.

use crate::github::{self, WatchArgs};
use clap::{Args, Subcommand};
use cz_core::{changelog, config, flow, release, split, trees, undo, Error, Repo};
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
    /// List every worktree, open one, or clean up old ones
    Trees {
        #[command(subcommand)]
        command: Option<Trees>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Reverse the last commit, start, sync or finish made here
    Undo,
    /// Propose how to split changed files into few commits. Changes nothing
    Split,
    /// Show changelog entries for everything since the last release
    Changelog {
        /// Add the new ones to CHANGELOG.md, as drafts to edit
        #[arg(long)]
        write: bool,
    },
    /// Show the next release. Changes nothing without --push or --branch
    Release {
        /// Use this version instead of the one the commits lead to
        #[arg(long)]
        version: Option<String>,
        /// Commit, tag and push after the user approved it, then wait for CI as `watch` does
        #[arg(long, conflicts_with = "branch")]
        push: bool,
        /// Only commit, on a local release branch for a pull request
        #[arg(long)]
        branch: bool,
        #[command(flatten)]
        watch: WatchArgs,
    },
}

#[derive(Subcommand)]
pub enum Trees {
    /// Print the folder of a branch, and make it first when there is none
    Open { branch: String },
    /// Show which worktrees can go: merged, never used, or without a folder
    Clean {
        /// Remove them
        #[arg(long)]
        apply: bool,
        /// Days without activity before one can go
        #[arg(long, value_name = "DAYS", default_value_t = 1)]
        idle: u64,
        /// Also those with ignored files that git cannot restore
        #[arg(long)]
        discard_ignored: bool,
        /// Use the last known state of the remote
        #[arg(long)]
        offline: bool,
    },
}

#[derive(Args)]
pub struct Finish {
    /// Branches to remove, or folders of worktrees [default: the current branch]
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
            for note in done.notes {
                println!("{note}");
            }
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
        Cmd::Split => split(repo),
        Cmd::Changelog { write } => changelog(repo, write),
        Cmd::Release {
            version,
            push,
            branch,
            watch,
        } => {
            let push = push.then_some(&watch);
            release(repo, version.as_deref(), push, branch)
        }
        Cmd::Trees { command, json } => trees(repo, command, json),
        Cmd::Undo => {
            println!("ok {}", undo::undo(repo, &config::load(repo)?)?);
            Ok(0)
        }
    }
}

fn discard(ignored: bool) -> flow::Discard {
    match ignored {
        true => flow::Discard::Ask,
        false => flow::Discard::Nothing,
    }
}

fn finish(repo: &Repo, args: Finish) -> Result<i32, Error> {
    let options = flow::FinishOptions {
        branches: args.branches,
        all: args.all,
        dry_run: args.dry_run,
        discard: discard(args.discard_ignored),
        unused: false,
        offline: args.offline,
    };
    let report = flow::finish(repo, &config::load(repo)?, &options, github::person())?;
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
        if let Some(kept_on) = &done.kept_on {
            let restore = done.restore(branch);
            println!("{word} {branch}: its commit is on {kept_on}. Restore: {restore}");
            continue;
        }
        let place = done.worktree.as_ref();
        let place = place.map(|p| format!(" and {}", p.display()));
        println!(
            "{word} {branch}{}: merged in {} {}. Restore: {}",
            place.unwrap_or_default(),
            report.base,
            flow::short(done.merged_in.as_deref().unwrap_or_default()),
            done.restore(branch)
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

fn changelog(repo: &Repo, write: bool) -> Result<i32, Error> {
    if write {
        match release::write_draft(repo)? {
            0 => println!("ok nothing new for {}", changelog::FILE),
            n => println!("ok {n} drafts added to {}. Edit them", changelog::FILE),
        }
        return Ok(0);
    }
    let history = release::draft(repo)?;
    match history.entries.is_empty() {
        true => println!("ok nothing users would notice since the last release"),
        false => println!("{}", changelog::render(&history.entries)),
    }
    if history.unclear > 0 {
        eprintln!(
            "warning: {} commits have no conventional message",
            history.unclear
        );
    }
    Ok(0)
}

fn release(
    repo: &Repo,
    version: Option<&str>,
    push: Option<&WatchArgs>,
    branch: bool,
) -> Result<i32, Error> {
    if push.is_some() || branch {
        release::recover(repo)?;
    }
    let config = config::load(repo)?;
    let plan = release::plan(repo, &config, version)?;
    if let Some(args) = push {
        let commit = release::publish(repo, &config, &plan, github::person())?;
        println!("ok pushed {}", plan.tag);
        // The release is out, so from here on nothing is a reason to say that it failed.
        let code = match github::watch(repo, None, Some(commit), args) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("warning: pushed, but CI was not watched: {e}");
                return Ok(0);
            }
        };
        match release::page(repo, &plan.tag) {
            Ok(Some(url)) => println!("release: {url}"),
            Ok(None) => println!("no release page for {} yet", plan.tag),
            Err(e) => eprintln!("warning: {e}"),
        }
        return Ok(code);
    }
    if branch {
        let name = release::branch(repo, &config, &plan, github::person())?;
        println!("ok {name}. Open a pull request, and after the merge run: cz-rs release --push");
        return Ok(0);
    }
    println!("{plan}");
    for blocker in &plan.blockers {
        eprintln!("not ready: {blocker}");
    }
    Ok(i32::from(!plan.blockers.is_empty()))
}

fn split(repo: &Repo) -> Result<i32, Error> {
    let groups = split::propose(repo)?;
    match groups.len() {
        0 => println!("ok nothing has changed"),
        1 => println!("ok one commit is enough"),
        n => println!(
            "{n} commits proposed. Nothing has changed yet: run these, or commit all at once"
        ),
    }
    for group in groups.iter().filter(|_| groups.len() > 1) {
        // `:/` counts from the top of the repository, wherever this runs.
        let quote = |f: &String| format!("':/{}'", f.replace('\'', "'\\''"));
        let files: Vec<_> = group.files.iter().map(quote).collect();
        println!("\ngit add -- {}", files.join(" "));
        let kind = group.kind.unwrap_or("<type>");
        println!("cz-rs commit --type {kind} --subject \"<what changed>\"");
    }
    Ok(0)
}

fn trees(repo: &Repo, command: Option<Trees>, json: bool) -> Result<i32, Error> {
    let config = config::load(repo)?;
    match command {
        None => {
            let all = trees::list(repo, &config)?;
            if json {
                println!("{}", trees::json(&all));
            } else {
                for tree in all {
                    println!("{tree}");
                }
            }
        }
        Some(Trees::Open { branch }) => {
            let opened = trees::open(repo, &config, &branch)?;
            // Only the path goes to stdout, for `cd "$(cz-rs trees open <branch>)"`.
            for note in opened.notes {
                eprintln!("{note}");
            }
            println!("{}", opened.path.display());
        }
        Some(Trees::Clean {
            apply,
            idle,
            discard_ignored,
            offline,
        }) => {
            let options = trees::CleanOptions {
                apply,
                idle_days: idle,
                discard: discard(discard_ignored),
                offline,
            };
            let word = if apply { "removed" } else { "would remove" };
            let mut found = 0;
            for tree in trees::clean(repo, &config, &options, github::person())? {
                match tree.result {
                    Err(why) => println!("kept {}: {why}", tree.name),
                    Ok((why, restore)) => {
                        found += 1;
                        let (name, path) = (tree.name, tree.path.display());
                        println!("{word} {name} and {path}: {why}. Restore: {restore}");
                    }
                }
            }
            match found {
                0 => println!("ok nothing to clean up"),
                n if apply => println!("ok removed {n}. Take it back: cz-rs undo"),
                n => println!("ok {n} can go. Remove them: cz-rs trees clean --apply"),
            }
        }
    }
    Ok(0)
}
