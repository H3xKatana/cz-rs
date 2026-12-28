//! One approval, by a person, for one exact command at one commit.

use crate::{git::at, scan, Config, Error, Finding, Level, Repo};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const LIFETIME: u64 = 10 * 60;

/// An action an agent wants to take.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub command: String,
    pub head: String,
    approved_at: Option<u64>,
}

fn path(repo: &Repo) -> Result<PathBuf, String> {
    repo.git_path("CZ_APPROVAL")
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

/// The request waiting for a decision, if there is one.
pub fn pending(repo: &Repo) -> Result<Option<Request>, Error> {
    let text = fs::read_to_string(path(repo)?).ok();
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
}

fn save(repo: &Repo, request: &Request) -> Result<(), Error> {
    let path = path(repo)?;
    let json = serde_json::to_string(request).expect("strings serialise");
    Ok(fs::write(&path, json).map_err(|e| at(&path, e))?)
}

/// Records what the agent asked for, so the person can see it.
pub fn ask(repo: &Repo, command: &str) -> Result<(), Error> {
    let request = Request {
        command: command.into(),
        head: repo.head(),
        approved_at: None,
    };
    save(repo, &request)
}

/// Uses up the approval for this command. False when there is none, or it no longer applies.
pub fn take(repo: &Repo, command: &str) -> Result<bool, Error> {
    let Some(request) = pending(repo)? else {
        return Ok(false);
    };
    let fresh = request
        .approved_at
        .is_some_and(|t| now().saturating_sub(t) <= LIFETIME);
    let valid = fresh && request.command == command && request.head == repo.head();
    if valid {
        clear(repo)?;
    }
    Ok(valid)
}

/// Shows a text to the person at the terminal and returns their answer. `None` without one.
pub type Person<'a> = Option<&'a dyn Fn(&str) -> bool>;

/// Lets an action of `cz-rs` itself go on only when a person agrees to this exact text.
pub fn require(repo: &Repo, config: &Config, text: &str, person: Person) -> Result<(), Error> {
    if config.rules.approval == Level::Off || take(repo, text)? {
        return Ok(());
    }
    if let Some(agrees) = person {
        let refused = || Error::Other("not approved, nothing was published".into());
        return agrees(text).then_some(()).ok_or_else(refused);
    }
    ask(repo, text)?;
    let next = "nothing was published yet, this needs the user. Ask them to run `cz-rs approve` in a terminal here, then repeat this exact command";
    Err(Error::NeedsApproval(next.into()))
}

pub fn clear(repo: &Repo) -> Result<(), Error> {
    let _ = fs::remove_file(path(repo)?);
    Ok(())
}

pub fn grant(repo: &Repo, mut request: Request) -> Result<(), Error> {
    if request.head != repo.head() {
        clear(repo)?;
        let why = "HEAD has moved since the agent asked. Let it ask again";
        return Err(Error::Other(why.into()));
    }
    request.approved_at = Some(now());
    save(repo, &request)
}

/// What the person should look at before deciding.
pub struct Context {
    pub branch: String,
    /// Commits the remote does not have yet, newest first.
    pub commits: Vec<String>,
    pub findings: Vec<Finding>,
}

pub fn context(repo: &Repo, config: &Config) -> Result<Context, Error> {
    let list = [
        "log",
        "--format=%h %an: %s",
        "-n",
        "21",
        "HEAD",
        "--not",
        "--remotes",
    ];
    let log = repo.output(&list).unwrap_or_default();
    let commits = log.lines().map(String::from).collect();
    Ok(Context {
        branch: repo.output(&["branch", "--show-current"])?,
        commits,
        findings: scan::unpushed(repo, config)?,
    })
}
