//! One approval, by a person, for one exact command at one commit.

use crate::{git::at, scan, Config, Error, Finding, Level, Repo};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIFETIME: u64 = 10 * 60;

/// An action an agent wants to take.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub command: String,
    head: String,
    branch: String,
    /// The folder the agent is in, relative to the root: `npm publish` depends on it.
    pub dir: String,
    approved_at: Option<u64>,
}

fn path(repo: &Repo) -> Result<PathBuf, String> {
    repo.own_file("CZ_APPROVAL")
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn branch(repo: &Repo) -> String {
    let name = repo.output(&["symbolic-ref", "--quiet", "HEAD"]);
    name.unwrap_or_default()
}

fn dir(repo: &Repo) -> String {
    let dir = repo.output(&["rev-parse", "--show-prefix"]);
    dir.unwrap_or_default()
}

/// The request waiting for a decision, if there is one.
pub fn pending(repo: &Repo) -> Result<Option<Request>, Error> {
    Ok(load(&path(repo)?))
}

fn load(path: &Path) -> Option<Request> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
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
        branch: branch(repo),
        dir: dir(repo),
        approved_at: None,
    };
    save(repo, &request)
}

/// Uses up the approval for this command. False when there is none, or it no longer applies.
pub fn take(repo: &Repo, command: &str) -> Result<bool, Error> {
    let applies = |request: Option<Request>| {
        let Some(request) = request else {
            return false;
        };
        // An approval from the future means the clock was set back, so its age is unknown.
        let age = request.approved_at.and_then(|t| now().checked_sub(t));
        age.is_some_and(|a| a <= LIFETIME)
            && request.command == command
            && request.head == repo.head()
            && request.branch == branch(repo)
            && request.dir == dir(repo)
    };
    if !applies(pending(repo)?) {
        return Ok(false);
    }
    // Moved first, then read again: of several agents asking at once only one gets this file,
    // and it can be a newer request by then.
    let path = path(repo)?;
    let mine = path.with_extension(std::process::id().to_string());
    if fs::rename(&path, &mine).is_err() {
        return Ok(false);
    }
    let valid = applies(load(&mine));
    let _ = match valid {
        true => fs::remove_file(&mine),
        false => fs::rename(&mine, &path),
    };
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
    if request.head != repo.head() || request.branch != branch(repo) {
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
