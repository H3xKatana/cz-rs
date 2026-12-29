use crate::approve::{self, Person};
use crate::{
    flow, identity, message, message::Flaw, metrics::Rule, scan, undo, Config, Error, Finding,
    Level, Message, Repo,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};

pub struct Committed {
    pub hash: String,
    pub header: String,
    pub warnings: Vec<Finding>,
    /// What jobs changed in the commit, one line each.
    pub fixed: Vec<String>,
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

/// Keeps an attempt before anything can refuse it, so a correction is all that has to be sent.
/// Returns the commit it starts from.
pub fn remember(repo: &Repo, git_args: &[String], text: &str) -> Result<String, Error> {
    let prefix = repo.output(&["rev-parse", "--show-prefix"])?;
    let attempt = Attempt {
        dir: repo.root()?.join(prefix),
        head: repo.head(),
        args: git_args.into(),
        text: text.into(),
    };
    let saved = attempt_path(repo)?;
    let json = serde_json::to_string(&attempt).expect("strings serialise");
    fs::write(&saved, json).map_err(|e| crate::git::at(&saved, e))?;
    Ok(attempt.head)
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
/// the warnings. `kind` is the type in the commit message, when that is known.
pub fn check(
    repo: &Repo,
    config: &Config,
    git_args: &[String],
    kind: Option<&str>,
) -> Result<Vec<Finding>, Error> {
    let mut found = scan::changes(repo, config, git_args)?;
    let level = config.rules.wrong_author;
    if level != Level::Off {
        let author = identity::problem(repo, config, git_args)?;
        let level = config.effective(level);
        found.extend(author.map(|text| Finding {
            level,
            rule: Rule::WrongAuthor,
            text,
        }));
    }
    let branch = repo.output(&["branch", "--show-current"])?;
    if let Some(text) = flow::name_problem(repo, config, &branch, kind) {
        // Not raised by strict mode: a name is no reason to hold up a contribution.
        let level = config.rules.branch_name;
        let rule = Rule::BranchName;
        found.push(Finding { level, rule, text });
    }
    found.retain(|f| f.level != Level::Off);
    sort_out(found)
}

/// A person has to agree when a line that is about to be committed carries the mark that
/// silences the scanner. Otherwise an agent could accept its own leak.
pub(crate) fn agree(
    repo: &Repo,
    config: &Config,
    git_args: &[String],
    warnings: &[Finding],
    person: Person,
) -> Result<(), Error> {
    if !warnings.iter().any(scan::is_marked) || config.rules.approval == Level::Off {
        return Ok(());
    }
    agree_to(repo, person, || scan::marked(repo, config, git_args))
}

/// `agree`, for what `look` finds: each finding with the git blob it is in.
fn agree_to(
    repo: &Repo,
    person: Person,
    look: impl Fn() -> Result<BTreeMap<String, String>, String>,
) -> Result<(), Error> {
    let marked = look()?;
    if marked.is_empty() {
        return Ok(());
    }
    let (places, blobs): (Vec<_>, Vec<_>) = marked.clone().into_iter().unzip();
    let text = format!("commit with this accepted: {}", places.join(", "));
    if approve::agreed(repo, &text, &blobs)? {
        return Ok(());
    }
    approve::ask_about(repo, &text, &blobs, &[])?;
    if let Some(agrees) = person {
        let mut shown = approve::pending(repo)?;
        shown.retain(|r| r.command == text);
        if !agrees(&text) {
            approve::refuse(repo, &shown)?;
            return Err(Error::Other("not approved, nothing was committed".into()));
        }
        if look()? != marked {
            approve::refuse(repo, &shown)?;
            let why = "the files changed while you read, so nothing was committed";
            return Err(Error::Other(why.into()));
        }
        // Kept for the `pre-commit` hook, which looks for it too.
        return approve::grant(repo, &shown);
    }
    let next = "nothing was committed: this accepts what the scanner would stop, so it needs the user. Ask them to run `cz-rs approve` in a terminal here, then repeat this command";
    Err(Error::NeedsApproval(next.into()))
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

/// The command that commits this text corrected, or `None` when the hooks will accept it.
pub(crate) fn corrected(repo: &Repo, config: &Config, text: &str) -> Result<Option<String>, Error> {
    let message = read(repo, config, text)?;
    let flaws = message.flaws(config);
    let blocks = flaws.iter().any(|f| f.finding.level == Level::Block);
    Ok(blocks.then(|| message.corrected(&flaws)))
}

/// Scans the text of a message like a file. Returns the warnings.
pub fn scan_message(repo: &Repo, config: &Config, text: &str) -> Result<Vec<Finding>, Error> {
    let found = sort_out(scan::message(repo, config, text)?.0);
    found.map_err(|e| {
        let (why, rules) = (e.to_string(), e.rules());
        let with = match why.starts_with(&format!("{}:1: ", scan::MESSAGE)) {
            true => "--subject \"<without it>\"",
            false => "--body \"<without it>\"",
        };
        let with = with.into();
        Error::Retry { why, with, rules }
    })
}

/// `scan_message`, and asks a person when a mark in the message accepts something.
pub(crate) fn check_message(
    repo: &Repo,
    config: &Config,
    text: &str,
    person: Person,
) -> Result<Vec<Finding>, Error> {
    let found = scan_message(repo, config, text)?;
    if found.iter().any(scan::is_marked) && config.rules.approval != Level::Off {
        agree_to(repo, person, || Ok(scan::message(repo, config, text)?.1))?;
    }
    Ok(found)
}

/// Reads a whole message, the same way for `cz-rs commit -m` and the `commit-msg` hook.
pub fn read(repo: &Repo, config: &Config, text: &str) -> Result<Message, Error> {
    // First, because a refusal can repeat the text.
    scan_message(repo, config, text)?;
    read_as_it_is(repo, config, text)
}

fn read_as_it_is(repo: &Repo, config: &Config, text: &str) -> Result<Message, Error> {
    // A merge has its own wording; a continued pick or revert keeps the original message.
    let states = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"].map(String::from);
    if repo.sizes(&states)?.iter().any(Option::is_some) {
        return Ok(Message::plain(text));
    }
    Message::read(text, config).map_err(refusal)
}

fn refusal(flaws: Vec<Flaw>) -> Error {
    let blocking = |f: &Flaw| f.finding.level == Level::Block;
    let mut with: Vec<String> = Vec::new();
    let mut found = Vec::new();
    for Flaw { finding, fix } in flaws.into_iter().filter(blocking) {
        // One option can correct two flaws.
        let name = fix.split(' ').next().unwrap_or_default();
        if !with.iter().any(|w| w.starts_with(name)) {
            with.push(fix);
        }
        found.push(finding);
    }
    Error::Retry {
        rules: found.iter().map(|f| f.rule).collect(),
        why: Error::Rejected(found).to_string(),
        with: with.join(" "),
    }
}

/// Cleans a message and checks it. Returns the final message and its warnings.
pub fn prepare(config: &Config, message: &Message) -> Result<(Message, Vec<Finding>), Error> {
    let mut message = message.clone();
    if config.strips_ai() {
        let text = message::strip_ai(&message.render());
        message = match message.plain {
            true => Message::plain(&text),
            false => Message::parse(&text)?,
        };
    }
    if !message.plain {
        message.body = message::wrap(&message.body);
    }
    let warnings = sort_out(message.check(config))?;
    Ok((message, warnings))
}

pub fn commit(
    repo: &Repo,
    config: &Config,
    message: &Message,
    git_args: Vec<String>,
    person: Person,
) -> Result<Committed, Error> {
    ensure_ready(repo, &git_args)?;
    let mut before = remember(repo, &git_args, &message.render())?;
    scan_message(repo, config, &message.render())?;
    let (message, mut warnings) = prepare(config, message).map_err(|e| match e {
        Error::Rejected(_) => refusal(message.flaws(config)),
        e => e,
    })?;
    let found = check(repo, config, &git_args, Some(&message.kind)).map_err(|e| match e {
        Error::Rejected(found) => Error::Retry {
            rules: found.iter().map(|f| f.rule).collect(),
            why: Error::Rejected(found).to_string(),
            with: String::new(),
        },
        e => e,
    })?;
    agree(repo, config, &git_args, &found, person)?;
    warnings.extend(found);
    let told = check_message(repo, config, &message.render(), person)?;
    let first = format!("{}:1: ", scan::MESSAGE);
    let header = match told.iter().any(|f| f.text.starts_with(&first)) {
        true => "(the scanner found something in the first line)".into(),
        false => message.header(),
    };
    warnings.extend(told);
    let amend = git_args.iter().any(|a| a == "--amend");
    let turn = repo.turn()?;
    let expected = std::mem::replace(&mut before, repo.head());
    ensure_ready(repo, &git_args).map_err(|e| match e {
        Error::NothingStaged if before != expected => {
            let made = repo.output(&["log", "-1", "--format=%h %s"]);
            Error::Other(format!(
                "nothing is staged any more. Another commit took it: {}",
                made.unwrap_or_default()
            ))
        }
        e => e,
    })?;
    let printed = repo.commit(&turn, &message.render(), &git_args)?;
    let fixed = printed.lines().filter(|l| l.starts_with("fixed "));
    let fixed = fixed.map(String::from).collect();
    forget_attempt(repo)?;
    let hash = repo.output(&["rev-parse", "--short", "HEAD"])?;
    // An amend within the same second can produce the same hash.
    if before.starts_with(&hash) && !amend {
        return Err(Error::Other(
            "git reported success but made no commit".into(),
        ));
    }
    undo::remember_commit(repo, &before)?;
    drop(turn);
    Ok(Committed {
        hash,
        header,
        warnings,
        fixed,
    })
}

/// The parts of a refused message that a retry replaces.
#[derive(Default, PartialEq)]
pub struct Changes {
    pub kind: Option<String>,
    pub scope: Option<String>,
    pub subject: Option<String>,
    pub body: Option<String>,
}

impl Changes {
    fn apply(&self, mut message: Message) -> Message {
        if let Some(kind) = &self.kind {
            message.kind = kind.clone();
            message.plain = false;
        }
        if let Some(scope) = &self.scope {
            message.scope = Some(scope.clone()).filter(|s| !s.is_empty());
        }
        if let Some(subject) = &self.subject {
            message.subject = subject.trim().into();
        }
        if let Some(body) = &self.body {
            let is_footer = |t: &&str| {
                ["BREAKING CHANGE: ", "Closes ", "Refs "]
                    .iter()
                    .any(|f| t.starts_with(f))
            };
            let footer = message.body.rsplit("\n\n").next().filter(is_footer);
            let parts = [Some(body.trim()), footer].into_iter().flatten();
            let parts: Vec<_> = parts.filter(|p| !p.is_empty()).collect();
            message.body = parts.join("\n\n");
        }
        message
    }
}

/// Repeats the last failed attempt with its own options, and with these parts replaced.
pub fn retry(
    repo: &Repo,
    config: &Config,
    changes: &Changes,
    person: Person,
) -> Result<Committed, Error> {
    let attempt: Attempt = fs::read_to_string(attempt_path(repo)?)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(|| "no failed commit to retry".to_string())?;
    if attempt.head != repo.head() {
        scan_message(repo, config, &attempt.text)?;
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
    let repo = Repo::at(attempt.dir);
    // Without a scan, because the change can be what takes a secret out. `commit` scans the result.
    let message = match read_as_it_is(&repo, config, &attempt.text) {
        // With a type given, the text it was missing from is the rest of the message.
        Err(_) if changes.kind.is_some() => Ok(Message::plain(&attempt.text)),
        Err(e) => scan_message(&repo, config, &attempt.text).and(Err(e)),
        message => message,
    };
    let done = message.and_then(|m| commit(&repo, config, &changes.apply(m), attempt.args, person));
    done.map_err(|e| match e {
        Error::Retry { why, with, rules } if *changes == Changes::default() && !with.is_empty() => {
            let why = format!(
                "no failed commit to repeat as it was, its message is refused too\nerror: {why}"
            );
            Error::Retry { why, with, rules }
        }
        e => e,
    })
}
