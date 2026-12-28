//! `cz-rs upgrade`, and the line about a new release after other commands.

use crate::github;
use clap::Args;
use cz_core::{
    approve,
    config::{self, Upgrade},
    doctor,
    upgrade::{self, Place, Version},
    Error, Level, Repo,
};
use std::{
    env,
    io::{self, IsTerminal},
};

#[derive(Args)]
pub struct UpgradeArgs {
    /// Only say whether a newer release exists
    #[arg(long, conflicts_with_all = ["version", "rollback"])]
    check: bool,
    /// Install this release, also an older one or a prerelease
    #[arg(long, conflicts_with = "rollback")]
    version: Option<Version>,
    /// Go back to the program from before the last upgrade
    #[arg(long)]
    rollback: bool,
}

pub fn run(repo: &Repo, args: &UpgradeArgs) -> Result<i32, Error> {
    if args.check {
        let from = Version::running();
        let newest = upgrade::newest()?;
        match newest > from {
            true => println!("{}", available(&newest)),
            false => println!("ok cz-rs {from} is up to date, the newest release is {newest}"),
        }
        return Ok(0);
    }
    let place = Place::find()?;
    let dir = place.dir().display();
    let to = match &args.version {
        _ if args.rollback => place.previous()?,
        Some(version) => version.clone(),
        None => upgrade::newest()?,
    };
    // Not the running version: the kept program can run this for one that is broken.
    let from = match place.installed() {
        Ok(from) if !args.rollback && (to == from || (to < from && args.version.is_none())) => {
            println!("ok cz-rs {from} is installed, the release is {to}. Nothing to do");
            return Ok(0);
        }
        Ok(from) => from.to_string(),
        Err(_) => "(does not start)".into(),
    };
    // The person who approves also sees the address, because a variable can replace it.
    let source = match args.rollback {
        true => "The program from before the last upgrade".into(),
        false => format!("Notes: {}", to.notes()),
    };
    let step = format!("cz-rs {from} -> {to} in {dir}. {source}");
    println!("{step}");
    allow(repo, &format!("replace {step}"))?;
    let known = doctor::run(repo).problems;
    match args.rollback {
        true => place.rollback()?,
        false => place.install(&to, 600)?,
    }
    println!("ok cz-rs {to} installed in {dir}. Go back with: cz-rs upgrade --rollback");
    for problem in place.hook_problems(repo) {
        if !known.contains(&problem) {
            println!("hooks here: {problem}");
        }
    }
    println!(
        "next: run cz-rs doctor in each repo you set up, it finds hooks older than this cz-rs"
    );
    Ok(0)
}

fn available(new: &Version) -> String {
    format!(
        "cz-rs {new} is available, you have {}. Run: cz-rs upgrade. Notes: {}",
        Version::running(),
        new.notes()
    )
}

/// A person at a terminal asked for it by typing the command. Everyone else needs one to agree.
fn allow(repo: &Repo, step: &str) -> Result<(), Error> {
    if github::person_is_here() {
        return Ok(());
    }
    let config = config::load(repo)?;
    if config.rules.approval != Level::Off && repo.git_path("HEAD").is_err() {
        let why = "nothing was changed, this needs the user. Ask them to run it in a terminal";
        return Err(Error::NeedsApproval(why.into()));
    }
    approve::require(repo, &config, step, None)
}

/// Tells a person about a newer release, or installs it if they chose that. Says nothing when it
/// cannot find out, because the command before it is what they wanted.
pub fn after_command(repo: &Repo) {
    let is_set = |name: &str| env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0");
    // Git sets these for hooks, aliases and the commands of a rebase.
    let by_git = [
        "GIT_DIR",
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
        "GIT_REFLOG_ACTION",
    ];
    if !github::person_is_here()
        || !io::stdout().is_terminal()
        || is_set("CI")
        || is_set("DO_NOT_TRACK")
        || by_git.iter().any(|name| env::var_os(name).is_some())
        || env::args().any(|a| a.starts_with("--json"))
    {
        return;
    }
    let choice = config::own().map_or(Upgrade::Off, |c| c.upgrade);
    if choice == Upgrade::Off {
        return;
    }
    let Some(new) = upgrade::news() else {
        return;
    };
    let from = Version::running();
    if choice == Upgrade::Notice || !from.is_compatible(&new) || upgrade::is_busy(repo) {
        return eprintln!("{}", available(&new));
    }
    match install(&new) {
        Ok(true) => eprintln!("cz-rs upgraded itself from {from} to {new}. Undo: cz-rs upgrade --rollback. Check hooks: cz-rs doctor. Notes: {}", new.notes()),
        Ok(false) => eprintln!("{}", available(&new)),
        Err(e) => eprintln!("cz-rs could not upgrade itself to {new}: {e}"),
    }
}

/// False when the user went back from this release before.
fn install(new: &Version) -> Result<bool, String> {
    let place = Place::find()?;
    if place.previous().is_ok_and(|old| old >= *new) {
        return Ok(false);
    }
    // The answer can be from an earlier day, and the release may be gone since.
    if upgrade::newest()? != *new {
        return Ok(false);
    }
    place.install(new, 60)?;
    Ok(true)
}
