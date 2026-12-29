//! From merged work to a pushed tag. Nothing leaves the machine before a person approved it.

use crate::{
    approve::{self, Person},
    changelog,
    changelog::{Bump, History},
    commit,
    flow::{self, Base},
    git::at,
    host::{self, State},
    setup, undo,
    versions::{self, Version},
    Config, Error, Message, Repo,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The newest release tag that HEAD contains. Pre-releases do not count.
fn last_tag(
    repo: &Repo,
    counts: impl Fn(&str) -> bool,
) -> Result<Option<(Version, String)>, String> {
    let tags = repo.output(&["tag", "--merged", "HEAD"])?;
    let tags = tags.lines().filter(|t| counts(t)).filter_map(|tag| {
        let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))?;
        version.pre.is_empty().then(|| (version, tag.to_string()))
    });
    Ok(tags.max_by_key(|(v, _)| v.numbers()))
}

fn since(repo: &Repo, last: Option<&str>, drafted: Option<&str>) -> Result<History, String> {
    let known = |c: &&str| {
        let hash = c.chars().all(|c| c.is_ascii_hexdigit());
        hash && repo
            .output(&["merge-base", "--is-ancestor", c, "HEAD"])
            .is_ok()
    };
    let last = last.map(|t| format!("^refs/tags/{t}"));
    let drafted = drafted.filter(known).map(|c| format!("^{c}"));
    let mut range = vec!["HEAD"];
    range.extend(last.as_deref());
    range.extend(drafted.as_deref());
    changelog::history(repo, &range)
}

fn read_changelog(repo: &Repo) -> Result<String, String> {
    let path = repo.root()?.join(changelog::FILE);
    match fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        text => text.map_err(|e| at(&path, e)),
    }
}

/// Draft entries for everything since the last release.
pub fn draft(repo: &Repo) -> Result<History, Error> {
    let last = last_tag(repo, |_| true)?;
    Ok(since(
        repo,
        last.as_ref().map(|(_, tag)| tag.as_str()),
        None,
    )?)
}

/// Adds the entries that were not drafted before to `CHANGELOG.md`. Returns how many.
pub fn write_draft(repo: &Repo) -> Result<usize, Error> {
    let last = last_tag(repo, |_| true)?;
    let last = last.as_ref().map(|(_, tag)| tag.as_str());
    let text = read_changelog(repo)?;
    let entries = since(repo, last, changelog::drafted_up_to(&text))?.entries;
    if !entries.is_empty() {
        let path = repo.root()?.join(changelog::FILE);
        let text = changelog::add(&text, &entries, &repo.head());
        fs::write(&path, text).map_err(|e| at(&path, e))?;
    }
    Ok(entries.len())
}

/// Everything a release would do, and what stands in its way.
pub struct Plan {
    pub version: Version,
    pub tag: String,
    pub notes: String,
    /// Reasons not to release now.
    pub blockers: Vec<String>,
    last: Option<String>,
    base: Base,
    /// The release commit, when an earlier run or a merged release branch made it.
    commit: Option<String>,
    /// Files with their new text, for a release commit that is still to be made.
    files: Vec<(PathBuf, String)>,
    remarks: Vec<String>,
}

impl std::fmt::Display for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let last = self.last.as_deref().unwrap_or("none");
        writeln!(f, "release {} (last release: {last})", self.version)?;
        let place = self.base.name();
        match &self.commit {
            Some(commit) => writeln!(f, "commit: {}, made before", flow::short(commit))?,
            None => {
                let names = self
                    .files
                    .iter()
                    .map(|(name, _)| name.display().to_string());
                let names: Vec<_> = names.collect();
                writeln!(f, "commit: {:?} with {}", self.header(), names.join(" "))?;
            }
        }
        writeln!(
            f,
            "push: {} to {place}, and tag {}",
            self.base.branch, self.tag
        )?;
        for remark in &self.remarks {
            writeln!(f, "{remark}")?;
        }
        write!(f, "notes:\n\n{}", self.notes)
    }
}

impl Plan {
    fn header(&self) -> String {
        message(&self.tag).header()
    }
}

fn message(tag: &str) -> Message {
    Message {
        kind: "chore".into(),
        subject: format!("release {tag}"),
        ..Message::default()
    }
}

fn remote_tags(repo: &Repo, remote: &str) -> Result<HashSet<String>, String> {
    let list = repo.output(&["ls-remote", "--tags", "--refs", remote])?;
    let names = list.lines().filter_map(|l| l.split_once("\trefs/tags/"));
    Ok(names.map(|(_, name)| name.into()).collect())
}

/// What CI says about a commit. `Err` is a reason to wait.
fn ci(repo: &Repo, commit: &str) -> Result<String, String> {
    let place = host::find(repo);
    let look = place.and_then(|(host, place)| {
        host::retry(|| host.look(repo, &place.slug, commit, None, host::LIMIT))
    });
    let look = match look {
        Ok(look) => look,
        Err(why) => return Ok(format!("CI: unknown, {why}")),
    };
    let short = flow::short(commit);
    for (state, says) in [
        (State::Failed, "CI failed on"),
        (State::Pending, "CI is still running on"),
        (State::Held, "CI waits for a person on"),
    ] {
        let found = look.checks.iter().find(|c| c.state == state);
        let name = found.map(|c| host::line(&c.name, 120));
        let hidden = || (look.unlisted == Some(state)).then(|| "a check".into());
        if let Some(name) = name.or_else(hidden) {
            return Err(format!("{says} {short}: {name}"));
        }
    }
    Ok(match look.checks.len() {
        0 => format!("CI: no checks for {short}"),
        n => format!("CI: {} passed", host::count(n, "check")),
    })
}

/// The page of the release that the project's CI made for this tag, if there is one.
pub fn page(repo: &Repo, tag: &str) -> Result<Option<String>, Error> {
    let (host, place) = host::find(repo)?;
    let page = host.release_page(repo, &place.slug, tag)?;
    Ok(page.map(|url| host::line(&url, 200)))
}

/// Works out the next release. Changes nothing but remote-tracking branches and tags.
pub fn plan(repo: &Repo, config: &Config, version: Option<&str>) -> Result<Plan, Error> {
    // Git lists files relative to where it runs, so everything here runs at the top.
    let repo = &Repo::at(repo.root()?);
    let wanted = version.map(|text| {
        let parsed = Version::parse(text.strip_prefix('v').unwrap_or(text));
        parsed.ok_or_else(|| format!("{text:?} is not a version such as 1.2.3"))
    });
    let wanted = wanted.transpose()?;
    let base = Base::fetch(repo, config, false)?;
    let (mut blockers, mut remarks) = (Vec::new(), Vec::new());
    let mut published = HashSet::new();
    if let Some(remote) = &base.remote {
        published = remote_tags(repo, remote)?;
        // Without force: a tag that differs from the remote is a problem to report.
        let fetch = ["fetch", "--quiet", remote, "refs/tags/*:refs/tags/*"];
        if let Err(e) = repo.output(&fetch) {
            blockers.push(format!("tags here and on {remote} differ: {e}"));
        }
    } else {
        blockers.push("there is no remote to publish to".into());
    }
    if flow::current_branch(repo)? != base.branch {
        blockers.push(format!(
            "releases start on {0}. Run: git switch {0}",
            base.branch
        ));
    }
    if !repo
        .output(&["status", "--porcelain", "--untracked-files=no"])?
        .is_empty()
    {
        blockers.push("there are uncommitted changes".into());
    }
    let behind = flow::count(repo, "HEAD", &base.full_ref())?;
    if behind > 0 {
        let name = base.name();
        blockers.push(format!("{behind} commits behind {name}. Run: cz-rs sync"));
    }
    let ahead = flow::count(repo, &base.full_ref(), "HEAD")?;
    if ahead > 0 {
        let name = base.name();
        remarks.push(format!(
            "also pushes {ahead} commits that {name} does not have"
        ));
    }

    let on_remote = |tag: &str| base.remote.is_none() || published.contains(tag);
    let last = last_tag(repo, on_remote)?;
    let last_version = last.as_ref().map(|(v, _)| v.clone());
    let last_tag = last.map(|(_, tag)| tag);
    let prefix = match &last_tag {
        Some(tag) if !tag.starts_with('v') => "",
        _ => "v",
    };
    let is_newer = |v: &Version| {
        last_version
            .as_ref()
            .is_none_or(|l| v.numbers() > l.numbers())
    };
    let text = read_changelog(repo)?;

    // A version in the changelog without a published tag was prepared, but not finished.
    let prepared = changelog::newest(&text).filter(|(v, ..)| {
        let same = wanted.as_ref().is_none_or(|w| w == v);
        same && is_newer(v) && !published.contains(&format!("{prefix}{v}"))
    });
    let found = match &prepared {
        Some((_, heading, _)) => {
            let find = format!("-S{heading}");
            let log = [
                "log",
                "-1",
                "--first-parent",
                "--format=%H",
                &find,
                "--",
                changelog::FILE,
            ];
            Some(repo.output(&log)?).filter(|c| !c.is_empty())
        }
        None => None,
    };
    if let (Some((version, _, notes)), Some(commit)) = (prepared, found) {
        let tag = format!("{prefix}{version}");
        let ours = repo.output(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/tags/{tag}^{{commit}}"),
        ]);
        if ours.is_ok_and(|c| c != commit) {
            blockers.push(format!(
                "tag {tag} exists only here and on another commit. Remove it: git tag -d {tag}"
            ));
        }
        check_ci(repo, &commit, &mut blockers, &mut remarks);
        return Ok(Plan {
            version,
            tag,
            notes,
            blockers,
            last: last_tag,
            base,
            commit: Some(commit),
            files: Vec::new(),
            remarks,
        });
    }

    let history = since(repo, last_tag.as_deref(), None)?;
    let in_file = versions::current(repo)?;
    let file_version = in_file.as_ref().and_then(|(_, v)| Version::parse(v));
    let version = match (wanted, &last_version) {
        (Some(version), _) => version,
        (None, Some(last)) => {
            if let (Some((name, text)), Some(v)) = (&in_file, &file_version) {
                if is_newer(v) {
                    blockers.push(format!(
                        "{name} says {text}, but the last release is {last}. Choose one with --version"
                    ));
                }
            }
            if history.bump.is_none() {
                let why = format!(
                    "nothing to release since {last}: no feat, fix, perf or breaking change"
                );
                blockers.push(why);
            }
            changelog::next(last, history.bump.unwrap_or(Bump::Patch))
        }
        (None, None) => file_version
            .or_else(|| Version::parse("0.1.0"))
            .expect("a valid version"),
    };
    if !is_newer(&version) {
        let last = last_tag.as_deref().unwrap_or_default();
        blockers.push(format!("{version} is not newer than {last}"));
    }
    let tag = format!("{prefix}{version}");
    if published.contains(&tag) || repo.has_ref(&format!("refs/tags/{tag}")) {
        blockers.push(format!("tag {tag} exists already"));
    }

    let own = changelog::unreleased_notes(&text);
    let notes = match own.is_empty() {
        true => changelog::render(&history.entries),
        false => own.clone(),
    };
    if notes.is_empty() {
        blockers.push("the changelog has nothing to say about this version".into());
    }
    if let (Some(up_to), false) = (changelog::drafted_up_to(&text), own.is_empty()) {
        let missing = since(repo, last_tag.as_deref(), Some(up_to))?.entries.len();
        if missing > 0 {
            remarks.push(format!(
                "not in the changelog yet: {missing} newer changes. Run: cz-rs changelog --write"
            ));
        }
    }
    if history.unclear > 0 {
        let n = history.unclear;
        remarks.push(format!(
            "{n} commits have no conventional message and were not counted"
        ));
    }
    check_ci(repo, &repo.head(), &mut blockers, &mut remarks);

    let mut files = versions::update(repo, config, &version.to_string())?;
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH);
    let date = changelog::date(seconds.map_or(0, |d| d.as_secs()));
    let new = changelog::release(
        &text,
        &version.to_string(),
        &tag,
        last_tag.as_deref(),
        &date,
        &notes,
    );
    files.push((changelog::FILE.into(), new));
    Ok(Plan {
        version,
        tag,
        notes,
        blockers,
        last: last_tag,
        base,
        commit: None,
        files,
        remarks,
    })
}

fn check_ci(repo: &Repo, commit: &str, blockers: &mut Vec<String>, remarks: &mut Vec<String>) {
    match ci(repo, commit) {
        Ok(remark) => remarks.push(remark),
        Err(blocker) => blockers.push(blocker),
    }
}

fn refuse(plan: &Plan) -> Result<(), Error> {
    match plan.blockers.is_empty() {
        true => Ok(()),
        false => Err(Error::Other(plan.blockers.join("\nerror: "))),
    }
}

/// What a release is about to write, kept until its commit is made.
#[derive(Serialize, Deserialize)]
struct Halfway {
    head: String,
    files: Vec<(PathBuf, String)>,
}

fn halfway(repo: &Repo) -> Result<PathBuf, String> {
    repo.own_file("CZ_RELEASE")
}

/// Takes back the files that a killed release wrote and did not commit, so that it can start
/// again. A file that was changed since stays as it is.
pub fn recover(repo: &Repo) -> Result<(), Error> {
    let path = halfway(repo)?;
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(());
    };
    // Git may still be making the commit.
    let _turn = repo.turn()?;
    let repo = &Repo::at(repo.root()?);
    let root = repo.root()?;
    if let Some(half) = serde_json::from_str::<Halfway>(&text)
        .ok()
        .filter(|h| h.head == repo.head())
    {
        for (name, text) in &half.files {
            // The last one may have been written only in part.
            if fs::read(root.join(name)).is_ok_and(|now| text.as_bytes().starts_with(&now)) {
                put_back(repo, &root, name)?;
            }
        }
    }
    fs::remove_file(&path).map_err(|e| at(&path, e))?;
    Ok(())
}

/// Gives a file the text it has in the last commit.
fn put_back(repo: &Repo, root: &Path, name: &Path) -> Result<(), String> {
    let file = name.to_string_lossy();
    repo.output(&["reset", "--quiet", "--", &file])?;
    match repo.has_ref(&format!("HEAD:{file}")) {
        true => repo
            .output(&["checkout", "--quiet", "--", &file])
            .map(|_| ()),
        false => fs::remove_file(root.join(name)).map_err(|e| at(name, e)),
    }
}

/// Writes the files and commits them. Puts everything back when the commit is refused.
fn make_commit(repo: &Repo, config: &Config, plan: &Plan, person: Person) -> Result<(), Error> {
    let root = repo.root()?;
    let message = message(&plan.tag);
    commit::prepare(config, &message)?;
    let names: Vec<_> = plan
        .files
        .iter()
        .map(|(n, _)| n.to_string_lossy())
        .collect();
    let git = |args: &[&str]| {
        let names = names.iter().map(AsRef::as_ref);
        repo.output(&args.iter().copied().chain(names).collect::<Vec<_>>())
    };
    let had_changelog = repo.has_ref(&format!("HEAD:{}", changelog::FILE));
    if !had_changelog && root.join(changelog::FILE).exists() {
        let why = format!("{} is not tracked by git. Commit it first", changelog::FILE);
        return Err(Error::Other(why));
    }
    let half = Halfway {
        head: repo.head(),
        files: plan.files.clone(),
    };
    let path = halfway(repo)?;
    let json = serde_json::to_string(&half).map_err(|e| e.to_string())?;
    setup::write(&path, Some(&json)).map_err(|e| at(&path, e))?;
    let attempt = || {
        for (name, text) in &plan.files {
            let path = root.join(name);
            fs::write(&path, text).map_err(|e| at(&path, e))?;
        }
        git(&["add", "--"])?;
        commit::commit(repo, config, &message, Vec::new(), person).map(|_| ())
    };
    let done = attempt().inspect_err(|_| {
        // The files were clean before, so HEAD has their old text.
        for (name, _) in &plan.files {
            let _ = put_back(repo, &root, name);
        }
    });
    let _ = fs::remove_file(path);
    done
}

/// Puts the release commit on its own local branch, for a pull request.
pub fn branch(repo: &Repo, config: &Config, plan: &Plan, person: Person) -> Result<String, Error> {
    refuse(plan)?;
    let repo = &Repo::at(repo.root()?);
    if plan.commit.is_some() {
        let why = format!("{} is merged already. Run: cz-rs release --push", plan.tag);
        return Err(Error::Other(why));
    }
    let name = format!("release/{}", plan.tag);
    let start = repo.head();
    // A killed run may have made the branch, and nothing more.
    match repo.output(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("refs/heads/{name}"),
    ]) {
        Ok(tip) if tip == start => repo.output(&["switch", "--quiet", &name])?,
        _ => repo.output(&["switch", "--quiet", "--no-track", "-c", &name])?,
    };
    if let Err(e) = make_commit(repo, config, plan, person) {
        repo.output(&["switch", "--quiet", &plan.base.branch])?;
        flow::delete_branch(repo, &name, &start)?;
        return Err(e);
    }
    Ok(name)
}

/// Commits, tags and pushes, once a person approved exactly this plan. Returns the commit.
pub fn publish(repo: &Repo, config: &Config, plan: &Plan, person: Person) -> Result<String, Error> {
    refuse(plan)?;
    let repo = &Repo::at(repo.root()?);
    let remote = plan
        .base
        .remote
        .as_deref()
        .ok_or("there is no remote to publish to".to_string())?;
    let question = format!("cz-rs release --push\n\n{plan}");
    approve::require(repo, config, &question, person)?;
    let before = repo.head();
    let commit = match &plan.commit {
        Some(commit) => commit.clone(),
        None => {
            make_commit(repo, config, plan, person)?;
            repo.head()
        }
    };
    let tag_ref = format!("refs/tags/{}", plan.tag);
    if !repo.has_ref(&tag_ref) {
        let text = format!("{}\n\n{}", plan.tag, plan.notes);
        // Verbatim, because git would drop the headings as comments.
        let tag = [
            "tag",
            "--annotate",
            "--cleanup=verbatim",
            "-m",
            &text,
            &plan.tag,
            &commit,
        ];
        repo.output(&tag)?;
    }
    let branch = format!("HEAD:refs/heads/{}", plan.base.branch);
    let push = ["push", "--quiet", "--atomic", remote, &branch, &tag_ref];
    let Err(e) = repo.output(&push) else {
        undo::forget(repo)?;
        return Ok(commit);
    };
    // Only what the remote surely does not have is taken back.
    match remote_tags(repo, remote) {
        Ok(tags) if tags.contains(&plan.tag) => Ok(commit),
        Ok(_) => {
            repo.output(&["tag", "--delete", &plan.tag])?;
            if plan.commit.is_none() && repo.head() == commit {
                repo.output(&["reset", "--quiet", "--keep", &before])?;
                undo::forget(repo)?;
            }
            Err(Error::Other(format!("{remote} refused the push, and nothing changed: {e}")))
        }
        Err(_) => Err(Error::Other(format!(
            "could not reach {remote}: {e}\nThe commit and tag are ready here. Run the same command again to continue"
        ))),
    }
}
