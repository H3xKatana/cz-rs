//! Opens and updates pull requests, after a person approved the exact text.

use crate::{
    approve::{self, Person},
    brief, commit, gh, identity, message, scan,
    template::{self, Answer},
    Config, Error, Finding, Level, Message, Repo,
};
use std::fmt::Write;

/// GitHub refuses longer texts.
const MAX_BODY: usize = 65_536;

/// What the author says about a pull request. Commits fill in what is absent, where they can.
#[derive(Clone, Debug, Default)]
pub struct Details {
    /// The current branch when absent.
    pub branch: Option<String>,
    /// The open pull request's base or the default branch when absent.
    pub base: Option<String>,
    pub title: Option<String>,
    pub why: Option<String>,
    pub what: Option<String>,
    pub tested: Option<String>,
    pub closes: Vec<String>,
    /// Heading and text, for sections of the repo's template or new ones.
    pub sections: Vec<(String, String)>,
    /// Why a pull request over the size limit is not split.
    pub size_reason: Option<String>,
    pub draft: bool,
}

impl Details {
    fn describes(&self) -> bool {
        self.why.is_some()
            || self.what.is_some()
            || self.tested.is_some()
            || self.size_reason.is_some()
            || !self.closes.is_empty()
            || !self.sections.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Merge {
    Squash,
    Merge,
    Rebase,
}

impl Merge {
    fn option(self) -> &'static str {
        match self {
            Self::Squash => "--squash",
            Self::Merge => "--merge",
            Self::Rebase => "--rebase",
        }
    }
}

#[derive(Debug)]
pub struct Published {
    /// "opened", "updated" or "unchanged".
    pub what: &'static str,
    pub number: u64,
    pub url: String,
    pub branch: String,
    pub base: String,
    /// The commit at its head.
    pub sha: String,
    pub pushed: bool,
}

pub struct Done {
    /// In the order they were asked for.
    pub prs: Vec<Published>,
    pub warnings: Vec<Finding>,
    /// Set only when a person approved the merge too.
    merge: Option<Merge>,
    slug: String,
}

/// Where pull requests go.
pub(crate) struct Target {
    /// `owner/name` of the repo that receives them.
    pub slug: String,
    default: String,
    /// Remote that holds the base branches.
    remote: String,
}

/// Where a branch is pushed.
pub(crate) struct Head {
    remote: String,
    owner: String,
    pub slug: String,
}

impl Target {
    pub(crate) fn find(repo: &Repo) -> Result<Self, String> {
        let info = gh::json(
            repo,
            &["repo", "view", "--json", "nameWithOwner,defaultBranchRef"],
        )?;
        let slug = info["nameWithOwner"].as_str().unwrap_or_default();
        if slug.is_empty() {
            return Err("gh does not know which GitHub repo this is".into());
        }
        let remotes = repo.output(&["remote"])?;
        let holds = |remote: &&str| {
            slug_of(repo, remote)
                .is_some_and(|(o, n)| slug.eq_ignore_ascii_case(&format!("{o}/{n}")))
        };
        Ok(Self {
            slug: slug.into(),
            default: info["defaultBranchRef"]["name"]
                .as_str()
                .unwrap_or("main")
                .into(),
            remote: remotes.lines().find(holds).unwrap_or("origin").into(),
        })
    }

    pub(crate) fn head(&self, repo: &Repo, branch: &str) -> Result<Head, String> {
        let setting = |key: &str| repo.output(&["config", key]).ok().filter(|v| !v.is_empty());
        // A branch made from upstream/main tracks it, but is not pushed there.
        let same = setting(&format!("branch.{branch}.merge"))
            .is_some_and(|m| m == format!("refs/heads/{branch}"));
        let tracked = || setting(&format!("branch.{branch}.remote")).filter(|r| same && r != ".");
        let remote = setting(&format!("branch.{branch}.pushRemote"))
            .or_else(|| setting("remote.pushDefault"))
            .or_else(tracked)
            .unwrap_or_else(|| "origin".into());
        let (owner, name) = slug_of(repo, &remote).ok_or_else(|| {
            format!("remote {remote:?} is missing. Run: git remote add {remote} <url>")
        })?;
        Ok(Head {
            remote,
            slug: format!("{owner}/{name}"),
            owner,
        })
    }

    fn is_fork(&self, head: &Head) -> bool {
        let owner = self.slug.split('/').next().unwrap_or_default();
        !head.owner.eq_ignore_ascii_case(owner)
    }
}

fn slug_of(repo: &Repo, remote: &str) -> Option<(String, String)> {
    identity::parse_remote(
        &repo
            .output(&["config", &format!("remote.{remote}.url")])
            .ok()?,
    )
}

pub(crate) struct Open {
    pub number: u64,
    title: String,
    body: String,
    url: String,
    base: String,
    draft: bool,
}

/// The open pull request of a branch, if any.
pub(crate) fn find_open(
    repo: &Repo,
    target: &Target,
    head: &Head,
    branch: &str,
    base: Option<&str>,
) -> Result<Option<Open>, String> {
    let fields = "number,title,body,url,baseRefName,isDraft,headRepositoryOwner";
    let head_option = format!("--head={branch}");
    let args = ["pr", "list", "--repo", &target.slug, &head_option];
    let list = gh::json(
        repo,
        &[&args[..], &["--state", "open", "--json", fields]].concat(),
    )?;
    let text = |pr: &serde_json::Value, key: &str| pr[key].as_str().unwrap_or_default().to_string();
    let mut open: Vec<_> = list
        .as_array()
        .into_iter()
        .flatten()
        // Someone else's fork may use the same branch name.
        .filter(|pr| {
            let owner = pr["headRepositoryOwner"]["login"].as_str();
            owner.is_some_and(|o| o.eq_ignore_ascii_case(&head.owner))
        })
        .map(|pr| Open {
            number: pr["number"].as_u64().unwrap_or_default(),
            title: text(pr, "title"),
            body: text(pr, "body"),
            url: gh::line(&text(pr, "url"), 200),
            base: text(pr, "baseRefName"),
            draft: pr["isDraft"] == true,
        })
        .collect();
    if open.len() > 1 {
        let all: Vec<_> = open
            .iter()
            .map(|pr| format!("#{} into {}", pr.number, gh::line(&pr.base, 100)))
            .collect();
        open.retain(|pr| Some(pr.base.as_str()) == base);
        if open.is_empty() {
            return Err(format!(
                "{branch} has more than one open pull request: {}. Choose with --base",
                all.join(", ")
            ));
        }
    }
    Ok(open.pop())
}

pub(crate) fn current_branch(repo: &Repo) -> Result<String, String> {
    let branch = repo.output(&["branch", "--show-current"])?;
    if branch.is_empty() {
        return Err("no branch is checked out. Run: git switch -c <name>".into());
    }
    Ok(branch)
}

/// The commit a remote branch points to right now.
fn remote_sha(repo: &Repo, remote: &str, branch: &str) -> Result<Option<String>, String> {
    let name = format!("refs/heads/{branch}");
    let list = gh::retry(|| repo.output(&["ls-remote", remote, &name]))?;
    let mut lines = list.lines().filter_map(|l| l.split_once('\t'));
    Ok(lines.find(|(_, n)| *n == name).map(|(sha, _)| sha.into()))
}

/// The commits of a branch, sorted into what a description needs.
#[derive(Default)]
struct Facts {
    headers: Vec<String>,
    why: Vec<String>,
    breaking: Vec<String>,
    closes: Vec<String>,
}

fn facts(repo: &Repo, range: &str) -> Result<Facts, String> {
    let log = [
        "log",
        "--reverse",
        "--no-merges",
        "-n",
        "200",
        "--format=%B%x00",
    ];
    let log = repo.output(&[&log[..], &[range]].concat())?;
    let mut facts = Facts::default();
    for text in log.split('\0').map(str::trim).filter(|t| !t.is_empty()) {
        let (header, body) = text.split_once('\n').unwrap_or((text, ""));
        facts.headers.push(header.trim().into());
        let mut why = Vec::new();
        for line in body.lines() {
            let (key, rest) = line.split_once([':', ' ']).unwrap_or((line, ""));
            let key = key.to_lowercase();
            let issue = rest.trim().contains('#') || rest.contains("/issues/");
            let verbs = ["closes", "close", "fixes", "fix", "resolves", "resolve"];
            if verbs.contains(&key.as_str()) && issue && !rest.trim().contains(' ') {
                facts.closes.push(format!("Closes {}", rest.trim()));
            } else if let Some(what) = line.strip_prefix("BREAKING CHANGE:") {
                facts.breaking.push(what.trim().into());
            } else if !key.ends_with("-by") && key != "change-id" {
                why.push(line);
            }
        }
        let why = why.join("\n").trim().to_string();
        if !why.is_empty() {
            facts.why.push(why);
        }
    }
    Ok(facts)
}

/// One checked pull request, ready to be approved.
struct Step {
    branch: String,
    base: String,
    sha: String,
    head: Head,
    fork: bool,
    open: Option<Open>,
    /// How many commits to push, when the remote does not have them.
    push: Option<usize>,
    title: Option<String>,
    body: Option<String>,
    left_out: Vec<String>,
    draft: bool,
}

impl Step {
    fn new_base(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.base != self.base)
    }

    fn edits(&self) -> bool {
        self.title.is_some() || self.body.is_some() || self.new_base()
    }

    /// What the person approves. Empty when nothing would change.
    fn text(&self, slug: &str) -> String {
        let mut text = String::new();
        if let Some(commits) = self.push {
            let _ = writeln!(
                text,
                "push {} of {} at {:.10} to {}",
                gh::count(commits, "commit"),
                self.branch,
                self.sha,
                self.head.slug
            );
        }
        let draft = if self.draft { "draft " } else { "" };
        let _ = match &self.open {
            None => writeln!(
                text,
                "open a {draft}pull request on {slug}: {} into {}",
                self.branch, self.base
            ),
            Some(open) if self.edits() => {
                writeln!(text, "change pull request #{} on {slug}", open.number)
            }
            Some(_) => Ok(()),
        };
        if self.new_base() {
            let _ = writeln!(text, "new base: {}", self.base);
        }
        if let Some(title) = &self.title {
            let _ = writeln!(text, "title: {title}");
        }
        if !self.left_out.is_empty() {
            let _ = writeln!(
                text,
                "left out of the template: {}",
                self.left_out.join(", ")
            );
        }
        if let Some(body) = &self.body {
            let old = if self.open.is_some() {
                " (replaces the text there now)"
            } else {
                ""
            };
            let _ = writeln!(text, "description{old}:\n\n{body}");
        }
        text
    }
}

fn blocking(text: String) -> Finding {
    Finding {
        level: Level::Block,
        text,
    }
}

fn plan(
    repo: &Repo,
    config: &Config,
    target: &Target,
    details: &Details,
    earlier: &[Step],
) -> Result<(Step, Vec<Finding>), Error> {
    let branch = match &details.branch {
        Some(branch) => branch.clone(),
        None => current_branch(repo)?,
    };
    let sha = repo
        .output(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ])
        .map_err(|_| format!("there is no branch {branch:?} with a commit"))?;
    let head = target.head(repo, &branch)?;
    let fork = target.is_fork(&head);
    let known = details.base.as_deref();
    let default = known.unwrap_or(&target.default);
    if branch == default && !fork {
        let why = format!("{branch} is the base branch itself. Run: git switch -c <name>");
        return Err(why.into());
    }
    let open = find_open(repo, target, &head, &branch, known)?;
    let base = known
        .map(String::from)
        .or(open.as_ref().map(|o| o.base.clone()));
    let base = base.unwrap_or_else(|| target.default.clone());
    let base_sha = match earlier.iter().find(|s| s.branch == base) {
        Some(step) => step.sha.clone(),
        None => base_sha(repo, target, &base)?,
    };
    if repo.output(&["merge-base", &base_sha, &sha]).is_err() {
        return Err(
            format!("{branch} shares no history with {base}. Choose another --base").into(),
        );
    }
    let range = format!("{base_sha}..{sha}");
    let count = |range: &str| -> Result<usize, String> {
        let count = repo.output(&["rev-list", "--count", range])?;
        count.parse().map_err(|_| "git counted no commits".into())
    };
    if count(&range)? == 0 {
        return Err(format!("{branch} has no commits that {base} lacks").into());
    }
    let push = match remote_sha(repo, &head.remote, &branch)? {
        Some(there) if there == sha => None,
        Some(there)
            if repo
                .output(&["merge-base", "--is-ancestor", &there, &sha])
                .is_err() =>
        {
            return Err(format!(
                "{branch} on {} has commits this branch does not. Run: git pull --rebase {} {branch}",
                head.remote, head.remote
            )
            .into());
        }
        Some(there) => Some(count(&format!("{there}..{sha}"))?),
        None => Some(count(&range)?),
    };

    let mut found = scan::unpushed_from(repo, config, &sha)?;
    let facts = facts(repo, &range)?;
    let title = match (&details.title, &open, &facts.headers[..]) {
        (Some(title), ..) => Some(title.trim().to_string()),
        (None, Some(_), _) => None,
        (None, None, [header]) => Some(header.clone()),
        (None, None, headers) => {
            let count = headers.len();
            found.push(blocking(format!(
                "the branch has {count} commits, so give the title: --title \"<type>: <what>\""
            )));
            None
        }
    };
    let title = match title {
        Some(title) if title.contains('\n') => {
            found.push(blocking("the title must be one line".into()));
            None
        }
        Some(title) => match Message::parse(&title).map(|m| commit::prepare(config, &m)) {
            Ok(Ok((message, warnings))) => {
                found.extend(warnings);
                Some(message.header())
            }
            Ok(Err(Error::Rejected(why))) => {
                let why = why.into_iter();
                found.extend(why.map(|f| blocking(format!("title: {}", f.text))));
                None
            }
            Ok(Err(e)) => return Err(e),
            Err(why) => {
                found.push(blocking(format!("title: {why}")));
                None
            }
        },
        None => None,
    };
    let mut left_out = Vec::new();
    let body = if open.is_none() || details.describes() {
        let diff = ["diff", &format!("{base_sha}...{sha}")];
        let size = brief::size(&brief::changed(repo, &diff, &[])?);
        match body(repo, config, details, &facts, size) {
            Ok(filled) => {
                left_out = filled.left_out;
                Some(filled.body)
            }
            Err(why) => {
                found.extend(why.into_iter().map(blocking));
                None
            }
        }
    } else {
        None
    };
    let public = format!(
        "{}\n{}",
        title.as_deref().unwrap_or_default(),
        body.as_deref().unwrap_or_default()
    );
    found.extend(scan::text(repo, config, "pull request text", &public));
    let same = |new: &String, old: fn(&Open) -> &String| {
        let old = open.as_ref().map(|o| old(o).replace("\r\n", "\n"));
        old.is_some_and(|old| old.trim() == new.trim())
    };
    let step = Step {
        title: title.filter(|t| !same(t, |o| &o.title)),
        body: body.filter(|b| !same(b, |o| &o.body)),
        draft: details.draft,
        branch,
        base,
        sha,
        head,
        fork,
        push,
        left_out,
        open,
    };
    Ok((step, found))
}

fn base_sha(repo: &Repo, target: &Target, base: &str) -> Result<String, String> {
    let remote = &target.remote;
    let sha = repo
        .output(&["check-ref-format", "--branch", base])
        .and_then(|_| remote_sha(repo, remote, base))?
        .ok_or_else(|| {
            format!(
                "{} has no branch {base:?}. Choose another --base",
                target.slug
            )
        })?;
    if repo
        .output(&["cat-file", "-e", &format!("{sha}^{{commit}}")])
        .is_err()
    {
        let name = format!("refs/heads/{base}");
        gh::retry(|| repo.output(&["fetch", "--quiet", "--no-tags", remote, &name]))?;
    }
    Ok(sha)
}

/// The template a pull request starts from, with its path.
fn repo_template(repo: &Repo) -> Result<Option<(String, String)>, String> {
    let files = template::files(repo);
    // The order GitHub uses.
    let places = [".github/", "", "docs/"];
    let path = places.iter().find_map(|place| {
        files.iter().find(|file| {
            let file = file.to_lowercase();
            let name = file.strip_prefix(place);
            matches!(
                name,
                Some(
                    "pull_request_template.md"
                        | "pull_request_template.txt"
                        | "pull_request_template"
                )
            )
        })
    });
    let read = |path: &String| Ok((path.clone(), template::read(repo, path)?));
    path.map(read).transpose()
}

fn body(
    repo: &Repo,
    config: &Config,
    details: &Details,
    facts: &Facts,
    size: usize,
) -> Result<template::Filled, Vec<String>> {
    let mut missing = Vec::new();
    let from_commits = Some(facts.why.join("\n\n"));
    let why = details.why.as_ref().or(from_commits.as_ref());
    let why = why.cloned();
    if template::is_missing(&why) {
        missing.push("the pull request does not say why. Add --why \"<reason>\"".into());
    }
    if template::is_missing(&details.tested) {
        missing.push("say how it was tested: --tested \"<command and result>\". If it was not, say so and why".into());
    }
    let max = config.pr.max_lines;
    if size > max && template::is_missing(&details.size_reason) {
        missing.push(format!(
            "{size} changed lines, the limit is {max}. Split it, or say why not: --size-reason \"<reason>\""
        ));
    }
    let what = details.what.clone().unwrap_or_else(|| {
        let mut lines: Vec<_> = facts
            .headers
            .iter()
            .take(20)
            .map(|h| format!("- {h}"))
            .collect();
        if facts.headers.len() > 20 {
            lines.push(format!("- and {} more commits", facts.headers.len() - 20));
        }
        lines.extend(facts.breaking.iter().map(|b| format!("- Breaking: {b}")));
        lines.join("\n")
    });
    let mut closes: Vec<_> = details
        .closes
        .iter()
        .map(|issue| {
            let issue = issue.trim();
            let local = issue.chars().all(|c| c.is_ascii_digit());
            format!("Closes {}{issue}", if local { "#" } else { "" })
        })
        .collect();
    for line in &facts.closes {
        if !closes.contains(line) {
            closes.push(line.clone());
        }
    }
    let trim = |text: &Option<String>| text.as_deref().unwrap_or_default().trim().to_string();
    let answers = vec![
        Answer {
            name: "Why",
            words: &[
                "why",
                "motivation",
                "context",
                "problem",
                "reason",
                "background",
            ],
            or: &["summary", "description", "overview", "what", "change"],
            text: trim(&why),
        },
        Answer {
            name: "What",
            words: &["what", "change", "summary", "description", "overview"],
            text: what,
            ..Answer::default()
        },
        Answer {
            name: "How it was tested",
            words: &["test", "verif"],
            text: trim(&details.tested),
            ..Answer::default()
        },
        Answer {
            name: "Size",
            text: trim(&details.size_reason),
            ..Answer::default()
        },
        Answer {
            words: &["issue", "closes", "fixes", "ticket", "related"],
            text: closes.join("\n"),
            ..Answer::default()
        },
    ];
    let template = repo_template(repo).map_err(|e| vec![e])?;
    let (path, text) = template.unwrap_or_default();
    let filled = template::fill(
        &path,
        &template::markdown(&text),
        answers,
        &details.sections,
    );
    let filled = match filled {
        Ok(filled) if missing.is_empty() => filled,
        Ok(_) => return Err(missing),
        Err(why) => {
            missing.push(why);
            return Err(missing);
        }
    };
    let body = own_text(config, filled.body).map_err(|e| vec![e])?;
    Ok(template::Filled { body, ..filled })
}

/// Text as it will be published: without AI credit lines, and not longer than GitHub accepts.
pub(crate) fn own_text(config: &Config, text: String) -> Result<String, String> {
    let text = match config.strips_ai() {
        true => message::strip_ai(&text).trim().to_string(),
        false => text,
    };
    match text.chars().count() {
        count if count > MAX_BODY => Err(format!(
            "the text has {count} characters, GitHub accepts {MAX_BODY}"
        )),
        _ => Ok(text),
    }
}

/// Opens or updates one pull request per entry, pushing branches where needed.
///
/// Everything is checked before the first write, and a person approves all of it at once. An
/// entry may use the branch of an earlier one as its base. `merge` only adds the merge to what is
/// approved; `merge` below does it.
pub fn publish(
    repo: &Repo,
    config: &Config,
    wanted: &[Details],
    merge: Option<Merge>,
    person: Person,
) -> Result<Done, Error> {
    let target = Target::find(repo)?;
    let mut steps = Vec::new();
    let mut found = Vec::new();
    let changes = repo.output(&["status", "--porcelain", "--untracked-files=no"])?;
    if !changes.is_empty() {
        found.push(Finding {
            level: config.effective(Level::Warn),
            text: "uncommitted changes are not part of the pull request".into(),
        });
    }
    for details in wanted {
        let (step, more) = plan(repo, config, &target, details, &steps)?;
        found.extend(more);
        steps.push(step);
    }
    let warnings = commit::sort_out(found)?;
    let texts = steps.iter().map(|s| s.text(&target.slug));
    let mut texts: Vec<_> = texts.filter(|t| !t.is_empty()).collect();
    if let Some(how) = merge {
        for step in &steps {
            if step.draft || step.open.as_ref().is_some_and(|o| o.draft) {
                return Err("a draft cannot be merged. Run: gh pr ready"
                    .to_string()
                    .into());
            }
            texts.push(format!(
                "merge {} at {:.10} into {} on {} with {} after every check passed\n",
                step.branch,
                step.sha,
                step.base,
                target.slug,
                how.option()
            ));
        }
    }
    if !texts.is_empty() {
        approve::require(repo, config, texts.join("\n").trim_end(), person)?;
    }
    let mut prs: Vec<Published> = Vec::new();
    for step in steps {
        prs.push(apply(repo, &target, step).map_err(|e| {
            // Several can be asked for at once, so say what is public already.
            let done: String = prs
                .iter()
                .map(|p| format!("{} #{} {}\n", p.what, p.number, p.url))
                .collect();
            Error::Other(format!("{done}{e}"))
        })?);
    }
    Ok(Done {
        prs,
        warnings,
        merge,
        slug: target.slug,
    })
}

fn apply(repo: &Repo, target: &Target, step: Step) -> Result<Published, Error> {
    if step.push.is_some() {
        push(repo, &step)?;
    }
    let edits = step.edits();
    let base = format!("--base={}", step.base);
    let title = step.title.as_ref().map(|t| format!("--title={t}"));
    let body = step.body.as_deref().unwrap_or_default();
    let (what, number, url) = match &step.open {
        Some(open) => {
            if edits {
                let number = open.number.to_string();
                let mut args = vec!["pr", "edit", &number, "--repo", &target.slug];
                args.extend(title.as_deref());
                if step.new_base() {
                    args.push(&base);
                }
                if step.body.is_some() {
                    args.extend(["--body-file", "-"]);
                }
                // The same edit twice has the same result, so it is safe to repeat.
                gh::retry(|| gh::call(repo, &args, body, gh::LIMIT))?;
            }
            let changed = edits || step.push.is_some();
            let what = if changed { "updated" } else { "unchanged" };
            (what, open.number, open.url.clone())
        }
        None => {
            let (number, url) = create(repo, target, &step, &base, body)?;
            ("opened", number, url)
        }
    };
    Ok(Published {
        what,
        number,
        url,
        pushed: step.push.is_some(),
        branch: step.branch,
        base: step.base,
        sha: step.sha,
    })
}

fn push(repo: &Repo, step: &Step) -> Result<(), Error> {
    let remote = &step.head.remote;
    let refs = format!("{}:refs/heads/{}", step.sha, step.branch);
    // The approved commit, even if the branch has moved since.
    if let Err(why) = gh::retry(|| repo.output(&["push", "--quiet", remote, &refs])) {
        // The answer may have been lost after the push arrived.
        if remote_sha(repo, remote, &step.branch)
            .ok()
            .flatten()
            .as_ref()
            != Some(&step.sha)
        {
            return Err(format!("git push failed: {}", gh::clean(&why, 1500)).into());
        }
    }
    let upstream = format!("--set-upstream-to={remote}/{}", step.branch);
    // Only a convenience for later git commands.
    let _ = repo.output(&["branch", &upstream, &step.branch]);
    Ok(())
}

fn create(
    repo: &Repo,
    target: &Target,
    step: &Step,
    base: &str,
    body: &str,
) -> Result<(u64, String), Error> {
    let head = match step.fork {
        true => format!("--head={}:{}", step.head.owner, step.branch),
        false => format!("--head={}", step.branch),
    };
    let title = format!("--title={}", step.title.as_deref().unwrap_or_default());
    let mut args = vec!["pr", "create", "--repo", &target.slug, &head, base, &title];
    args.extend(["--body-file", "-"]);
    if step.draft {
        args.push("--draft");
    }
    let mut tries = 1;
    loop {
        let failed = match gh::call(repo, &args, body, gh::LIMIT) {
            Ok(text) => match created(&text) {
                Some(done) => return Ok(done),
                None => "gh did not print the address of the new pull request".into(),
            },
            Err(why) => why,
        };
        // It may exist all the same, so look before trying again.
        let open = find_open(repo, target, &step.head, &step.branch, Some(&step.base));
        let open = open.map_err(|e| {
            format!("{failed}. It is not known whether the pull request was opened ({e}). Run the command again, it looks first")
        })?;
        match open {
            Some(open) => return Ok((open.number, open.url)),
            None if tries == 1 && gh::is_network(&failed) => tries += 1,
            None => return Err(failed.into()),
        }
    }
}

/// Number and address from what `gh pr create` or `gh issue create` prints.
pub(crate) fn created(text: &str) -> Option<(u64, String)> {
    let url = text.lines().rev().find(|l| l.starts_with("https://"))?;
    let number = url.trim().rsplit('/').next()?.parse().ok()?;
    Some((number, gh::line(url, 200)))
}

/// Merges what `publish` got approval to merge, at exactly the approved commit. False when GitHub
/// accepted it but has not merged yet, as with a merge queue.
pub fn merge(repo: &Repo, done: &Done) -> Result<bool, Error> {
    let Some(how) = done.merge else {
        return Err("the merge was not approved".to_string().into());
    };
    let mut merged = true;
    for pr in &done.prs {
        let number = pr.number.to_string();
        let args = ["pr", "merge", &number, "--repo", &done.slug, how.option()];
        let result = gh::call(
            repo,
            &[&args[..], &["--match-head-commit", &pr.sha]].concat(),
            "",
            gh::LIMIT,
        );
        let view = [
            "pr", "view", &number, "--repo", &done.slug, "--json", "state",
        ];
        let done = gh::json(repo, &view).is_ok_and(|v| v["state"] == "MERGED");
        match result {
            Err(why) if !done => return Err(why.into()),
            _ => merged &= done,
        }
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t2_reads_the_address_of_what_was_created() {
        let text = "Warning: 1 uncommitted change\nhttps://github.com/a/b/pull/12\n";
        assert_eq!(
            created(text),
            Some((12, "https://github.com/a/b/pull/12".into()))
        );
        assert_eq!(created("https://github.com/a/b/tree/x"), None);
        assert_eq!(created(""), None);
    }
}
