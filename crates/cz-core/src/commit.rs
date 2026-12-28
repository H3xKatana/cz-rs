use crate::{identity, message, scan, Config, Error, Finding, Level, Message, Repo};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

pub struct Committed {
    pub hash: String,
    pub header: String,
    pub warnings: Vec<Finding>,
}

/// What `retry` replays. `head` tells whether the repo has moved on since.
#[derive(Serialize, Deserialize)]
struct Attempt {
    /// Paths in `args` are relative to this directory.
    dir: PathBuf,
    head: String,
    args: Vec<String>,
    text: String,
}

fn attempt_path(repo: &Repo) -> Result<PathBuf, String> {
    repo.own_file("CZ_LAST_ATTEMPT")
}

/// Call when a new attempt starts, so a later retry can't pick up an older message.
pub fn forget_attempt(repo: &Repo) -> Result<(), Error> {
    let _ = fs::remove_file(attempt_path(repo)?);
    Ok(())
}

/// Fails early when `git commit` with these options would have nothing to record.
pub fn ensure_ready(repo: &Repo, git_args: &[String]) -> Result<(), Error> {
    let staged = [
        "diff",
        "--cached",
        "--quiet",
        "--no-relative",
        "--ignore-submodules=none",
    ];
    if git_args.is_empty() && repo.output(&staged).is_ok() && !repo.has_ref("MERGE_HEAD") {
        return Err(Error::NothingStaged);
    }
    Ok(())
}

/// Checks the author and the content of what `git commit` with these options records. Returns
/// the warnings.
pub fn check(repo: &Repo, config: &Config, git_args: &[String]) -> Result<Vec<Finding>, Error> {
    let mut found = scan::changes(repo, config, git_args)?;
    let level = config.rules.wrong_author;
    if level != Level::Off {
        let author = identity::problem(repo, config, git_args)?;
        let level = config.effective(level);
        found.extend(author.map(|text| Finding { level, text }));
    }
    sort_out(found)
}

pub(crate) fn sort_out(found: Vec<Finding>) -> Result<Vec<Finding>, Error> {
    let (blocking, warnings): (Vec<_>, Vec<_>) =
        found.into_iter().partition(|f| f.level == Level::Block);
    if blocking.is_empty() {
        Ok(warnings)
    } else {
        Err(Error::Rejected(blocking))
    }
}

/// Cleans a message and checks it. Returns the final message and its warnings.
pub fn prepare(config: &Config, message: &Message) -> Result<(Message, Vec<Finding>), Error> {
    let mut message = message.clone();
    if config.strips_ai() {
        message = Message::parse(&message::strip_ai(&message.render()))?;
    }
    let warnings = sort_out(message.check(config))?;
    Ok((message, warnings))
}

pub fn commit(
    repo: &Repo,
    config: &Config,
    message: &Message,
    git_args: Vec<String>,
) -> Result<Committed, Error> {
    ensure_ready(repo, &git_args)?;
    let (message, mut warnings) = prepare(config, message)?;
    warnings.extend(check(repo, config, &git_args)?);
    let amend = git_args.iter().any(|a| a == "--amend");
    let prefix = repo.output(&["rev-parse", "--show-prefix"])?;
    let attempt = Attempt {
        dir: repo.root()?.join(prefix),
        head: repo.head(),
        args: git_args,
        text: message.render(),
    };
    let saved = attempt_path(repo)?;
    let json = serde_json::to_string(&attempt).expect("strings serialise");
    fs::write(&saved, json).map_err(|e| crate::git::at(&saved, e))?;
    repo.commit(&attempt.text, &attempt.args)?;
    let _ = fs::remove_file(&saved);
    let hash = repo.output(&["rev-parse", "--short", "HEAD"])?;
    // An amend within the same second can produce the same hash.
    if attempt.head.starts_with(&hash) && !amend {
        return Err(Error::Other(
            "git reported success but made no commit".into(),
        ));
    }
    Ok(Committed {
        hash,
        header: message.header(),
        warnings,
    })
}

/// Replays the last failed attempt with its own options.
pub fn retry(repo: &Repo, config: &Config) -> Result<Committed, Error> {
    let attempt: Attempt = fs::read_to_string(attempt_path(repo)?)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(|| "no failed commit to retry".to_string())?;
    if attempt.head != repo.head() {
        return Err(Error::Other(format!(
            "HEAD has moved since that attempt, so a retry could commit the wrong thing. Its message was:\n{}",
            attempt.text.trim_end()
        )));
    }
    if !attempt.dir.is_dir() {
        let why = format!(
            "{} is gone, so the options no longer apply",
            attempt.dir.display()
        );
        return Err(Error::Other(why));
    }
    let message = Message::parse(&attempt.text)?;
    commit(&Repo::at(attempt.dir), config, &message, attempt.args)
}
