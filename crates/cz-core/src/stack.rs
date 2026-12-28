//! Stacks: a chain of small branches, each one the base of the next.
//! Definitions and requirements: `docs/specs/SPEC-stacks.md`.
//!
//! One git config value per branch, `branch.<name>.cz-stack = <base commit> <parent>`, holds all
//! stack data. Every worktree of a clone sees it, and git moves or deletes it with the branch.

use crate::{
    approve::{self, Person},
    config::Level,
    gh,
    git::at,
    pr::{self, Details},
    scan, Config, Error, Repo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, TryLockError},
    path::PathBuf,
    thread::sleep,
    time::Duration,
};

const KEY: &str = "cz-stack";
const UNDO_REFS: &str = "refs/worktree/cz-undo";

/// Lines to print. `complete` is false when a branch still needs work somewhere else.
#[derive(Debug)]
pub struct Report {
    pub lines: Vec<String>,
    pub complete: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Branch {
    pub(crate) name: String,
    pub(crate) tip: String,
    pub(crate) parent: String,
    /// The commit of the parent this branch was last placed on. Its own commits start after it.
    base: String,
    /// Another worktree that has this branch checked out.
    elsewhere: Option<PathBuf>,
}

pub(crate) struct Stacks<'a> {
    repo: &'a Repo,
    branches: BTreeMap<String, Branch>,
}

fn other(text: impl Into<String>) -> Error {
    Error::Other(text.into())
}

fn short(id: &str) -> &str {
    id.get(..9).unwrap_or(id)
}

fn ancestor(repo: &Repo, old: &str, new: &str) -> bool {
    let test = ["merge-base", "--is-ancestor", old, new];
    repo.output(&test).is_ok()
}

fn tip(repo: &Repo, name: &str) -> Result<String, String> {
    let name = format!("refs/heads/{name}^{{commit}}");
    repo.output(&["rev-parse", "--verify", "--quiet", &name])
}

fn count(repo: &Repo, args: &[&str]) -> Result<usize, String> {
    let n = repo.output(&[&["rev-list", "--count"], args].concat())?;
    n.parse().map_err(|_| format!("git counted {n:?} commits"))
}

pub(crate) fn current(repo: &Repo) -> Result<String, Error> {
    let name = repo.output(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
    name.map_err(|_| other("no branch is checked out here. Run: git switch <branch>"))
}

fn has_origin(repo: &Repo) -> bool {
    repo.output(&["config", "remote.origin.url"]).is_ok()
}

/// Remote branches are kept, so a branch GitHub deleted after merging can still be compared.
fn fetch(repo: &Repo) -> Result<(), String> {
    let done = repo.output(&["fetch", "--quiet", "--no-prune", "origin"]);
    done.map(|_| ())
        .map_err(|e| format!("cannot fetch from origin, nothing changed: {e}"))
}

/// The newest known commit of a trunk: what `origin` has, or the local branch without a remote.
fn trunk_tip(repo: &Repo, name: &str) -> Option<String> {
    let find = |kind| {
        let name = format!("refs/{kind}/{name}^{{commit}}");
        repo.output(&["rev-parse", "--verify", "--quiet", &name])
    };
    find("remotes/origin").or_else(|_| find("heads")).ok()
}

fn default_trunk(repo: &Repo) -> String {
    let head = ["symbolic-ref", "--short", "refs/remotes/origin/HEAD"];
    if let Ok(name) = repo.output(&head) {
        return name.trim_start_matches("origin/").into();
    }
    let known = ["main", "master"].map(String::from);
    let found = known.iter().find(|n| trunk_tip(repo, n).is_some());
    found.unwrap_or(&known[0]).clone()
}

/// Another program may hold git's config lock for a moment.
fn configure(repo: &Repo, args: &[&str]) -> Result<(), String> {
    let mut tries = 0;
    loop {
        match repo.output(&[&["config", "--local"], args].concat()) {
            Err(e) if e.contains("lock") && tries < 40 => tries += 1,
            done => return done.map(|_| ()),
        }
        sleep(Duration::from_millis(50));
    }
}

/// `None` takes the branch out of its stack.
fn write_record(repo: &Repo, name: &str, record: Option<&str>) -> Result<(), String> {
    let key = format!("branch.{name}.{KEY}");
    match record {
        Some(record) => configure(repo, &["--replace-all", &key, record]),
        None if repo
            .output(&["config", "--local", "--get-all", &key])
            .is_ok() =>
        {
            configure(repo, &["--unset-all", &key])
        }
        None => Ok(()),
    }
}

fn place(repo: &Repo, name: &str, base: &str, parent: &str) -> Result<(), String> {
    write_record(repo, name, Some(&format!("{base} {parent}")))
}

/// Held while a stack changes. The system releases it when the process ends, however it ends.
fn lock(repo: &Repo) -> Result<File, Error> {
    let dir = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let path = PathBuf::from(repo.output(&dir)?).join("cz-stack.lock");
    let file = File::create(&path).map_err(|e| at(&path, e))?;
    for _ in 0..300 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) => sleep(Duration::from_millis(100)),
            Err(TryLockError::Error(e)) => return Err(at(&path, e).into()),
        }
    }
    let why = "another cz-rs stack command has been running for 30 seconds. Try again later";
    Err(other(why))
}

fn in_progress(repo: &Repo) -> Result<bool, String> {
    let rebase = ["rebase-merge", "rebase-apply"];
    for name in rebase {
        if repo.git_path(name)?.exists() {
            return Ok(true);
        }
    }
    let states = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"];
    Ok(states.iter().any(|s| repo.has_ref(s)))
}

fn ensure_clean(repo: &Repo) -> Result<(), Error> {
    if in_progress(repo)? {
        return Err(other(
            "a merge, rebase or pick is not finished here. Finish or abort it first",
        ));
    }
    let status = ["status", "--porcelain", "--untracked-files=no"];
    if !repo.output(&status)?.is_empty() {
        return Err(other(
            "this worktree has uncommitted changes. Commit them, or run: git stash push",
        ));
    }
    Ok(())
}

impl<'a> Stacks<'a> {
    pub(crate) fn load(repo: &'a Repo) -> Result<Self, Error> {
        let heads = [
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(worktreepath)",
            "refs/heads",
        ];
        let heads = repo.output(&heads)?;
        let here = repo.root().ok().and_then(|p| p.canonicalize().ok());
        let mut tips = BTreeMap::new();
        for line in heads.lines() {
            let mut parts = line.split('\0');
            let name = parts.next().unwrap_or_default();
            let tip = parts.next().unwrap_or_default();
            let path = parts.next().filter(|p| !p.is_empty()).map(PathBuf::from);
            let elsewhere = path.filter(|p| p.canonicalize().ok() != here);
            tips.insert(name.trim_start_matches("refs/heads/"), (tip, elsewhere));
        }
        let pattern = format!(r"^branch\..*\.{KEY}$");
        let list = ["config", "--local", "-z", "--get-regexp", &pattern];
        // Fails when no branch has a record.
        let records = repo.output(&list).unwrap_or_default();
        let mut branches = BTreeMap::new();
        for record in records.split('\0') {
            let Some((key, value)) = record.split_once('\n') else {
                continue;
            };
            let name = &key["branch.".len()..key.len() - KEY.len() - 1];
            let (Some((base, parent)), Some((tip, elsewhere))) =
                (value.split_once(' '), tips.get(name))
            else {
                continue;
            };
            let branch = Branch {
                name: name.into(),
                tip: tip.to_string(),
                parent: parent.into(),
                base: base.into(),
                elsewhere: elsewhere.clone(),
            };
            branches.insert(branch.name.clone(), branch);
        }
        Ok(Self { repo, branches })
    }

    fn get(&self, name: &str) -> Result<&Branch, Error> {
        self.branches.get(name).ok_or_else(|| {
            other(format!(
                "{name} is not in a stack. Add it with: cz-rs stack track --parent <branch below it>"
            ))
        })
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.branches.contains_key(name)
    }

    fn children(&self, name: &str) -> impl Iterator<Item = &Branch> {
        let name = name.to_string();
        self.branches.values().filter(move |b| b.parent == name)
    }

    /// From the bottom of the stack up to `name`.
    pub(crate) fn below(&self, name: &str) -> Result<Vec<Branch>, Error> {
        let mut found = vec![self.get(name)?.clone()];
        while let Some(parent) = self.branches.get(&found[found.len() - 1].parent) {
            if found.iter().any(|b| b.name == parent.name) {
                let why = format!("{name} is above itself. Repair it with: cz-rs stack track --parent <branch below it>");
                return Err(other(why));
            }
            found.push(parent.clone());
        }
        found.reverse();
        Ok(found)
    }

    /// Everything above `name`, each branch after its parent.
    fn above(&self, name: &str) -> Vec<Branch> {
        let mut found: Vec<Branch> = Vec::new();
        for child in self.children(name) {
            found.push(child.clone());
            found.extend(self.above(&child.name));
        }
        found
    }

    /// The branches below `name`, itself, and everything above it. Siblings are left out: they
    /// belong to whoever works on them.
    pub(crate) fn whole(&self, name: &str) -> Result<Vec<Branch>, Error> {
        let mut found = self.below(name)?;
        found.extend(self.above(name));
        Ok(found)
    }

    fn parent_tip(&self, branch: &Branch) -> Result<String, Error> {
        if let Some(parent) = self.branches.get(&branch.parent) {
            return Ok(parent.tip.clone());
        }
        trunk_tip(self.repo, &branch.parent).ok_or_else(|| {
            other(format!(
                "{0} is on {1}, which does not exist. Run: git switch {0}, then cz-rs stack track --parent <branch below it>",
                branch.name, branch.parent
            ))
        })
    }

    /// The recorded base, unless someone moved the branch by hand since.
    fn base(&self, branch: &Branch, parent: &str) -> Result<String, String> {
        let shared = self.repo.output(&["merge-base", parent, &branch.tip])?;
        let valid = ancestor(self.repo, &branch.base, &branch.tip)
            && !ancestor(self.repo, &branch.base, &shared);
        Ok(if valid { branch.base.clone() } else { shared })
    }

    /// Whether the branch must move. A newer trunk alone is no reason, unless `latest` asks.
    fn is_behind(&self, branch: &Branch, base: &str, parent: &str, latest: bool) -> bool {
        let follows = latest || self.contains(&branch.parent);
        !ancestor(self.repo, base, parent) || (follows && !ancestor(self.repo, parent, &branch.tip))
    }
}

/// Starts a branch on top of the current one.
pub fn create(repo: &Repo, name: &str) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    let stacks = Stacks::load(repo)?;
    let parent = current(repo)?;
    let trunk = default_trunk(repo);
    let base = if stacks.contains(&parent) {
        repo.head()
    } else if parent == trunk {
        let trunk = trunk_tip(repo, &trunk).ok_or_else(|| other("make a first commit"))?;
        repo.output(&["merge-base", &trunk, "HEAD"])?
    } else {
        let why = format!("{parent} is not in a stack. Run: cz-rs stack track --parent {trunk}");
        return Err(other(why));
    };
    repo.output(&["switch", "--quiet", "--no-track", "-c", name])?;
    place(repo, name, &base, &parent)?;
    done(format!("ok {name} created on {parent}"))
}

fn done(line: String) -> Result<Report, Error> {
    Ok(Report {
        lines: vec![line],
        complete: true,
    })
}

/// Says which branch the current one is based on.
pub fn track(repo: &Repo, parent: &str) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    let stacks = Stacks::load(repo)?;
    let name = current(repo)?;
    if parent == name || stacks.above(&name).iter().any(|b| b.name == parent) {
        return Err(other(format!("{parent} cannot be below {name}")));
    }
    let new = match tip(repo, parent) {
        Ok(tip) if stacks.contains(parent) => tip,
        _ => trunk_tip(repo, parent)
            .ok_or_else(|| other(format!("there is no branch named {parent}")))?,
    };
    // A branch that changes place keeps its base: only its own commits move.
    let base = match stacks.branches.get(&name) {
        Some(branch) => match stacks.parent_tip(branch) {
            Ok(old) => stacks.base(branch, &old)?,
            Err(_) => branch.base.clone(),
        },
        None => repo.output(&["merge-base", &new, "HEAD"])?,
    };
    place(repo, &name, &base, parent)?;
    let stacks = Stacks::load(repo)?;
    let branch = stacks.get(&name)?;
    let base = stacks.base(branch, &new)?;
    let next = match stacks.is_behind(branch, &base, &new, false) {
        true => ". Next: cz-rs stack restack",
        false => "",
    };
    done(format!("ok {name} is on {parent}{next}"))
}

/// Rebuilds the stack of the current branch from the open PRs, for example in a new clone.
pub fn track_from_prs(repo: &Repo) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    let name = current(repo)?;
    fetch(repo)?;
    let fields = "headRefName,baseRefName,isCrossRepository";
    let list = [
        "pr", "list", "--state", "open", "--limit", "1000", "--json", fields,
    ];
    let prs = gh::json(repo, &list)?;
    let mut parents = BTreeMap::new();
    for pr in own(&prs) {
        parents.insert(text(pr, "headRefName"), text(pr, "baseRefName"));
    }
    if !parents.contains_key(&name) {
        let why = format!("{name} has no open PR. Run: cz-rs stack track --parent <branch>");
        return Err(other(why));
    }
    let mut chain = vec![name.clone()];
    while let Some(parent) = parents.get(&chain[chain.len() - 1]) {
        if !parents.contains_key(parent) || chain.contains(parent) {
            break;
        }
        chain.push(parent.clone());
    }
    chain.reverse();
    let mut at = chain.len() - 1;
    while at < chain.len() {
        for (head, parent) in &parents {
            if *parent == chain[at] && !chain.contains(head) {
                chain.push(head.clone());
            }
        }
        at += 1;
    }
    for name in &chain {
        if tip(repo, name).is_err() {
            let from = format!("origin/{name}");
            repo.output(&["branch", "--quiet", "--track", name, &from])?;
        }
        if Stacks::load(repo)?.contains(name) {
            continue;
        }
        let parent = &parents[name];
        let below = match chain.contains(parent) {
            true => tip(repo, parent).ok(),
            false => trunk_tip(repo, parent),
        };
        let below = below.ok_or_else(|| other(format!("origin has no branch {parent}")))?;
        let base = repo.output(&["merge-base", &below, &tip(repo, name)?])?;
        place(repo, name, &base, parent)?;
    }
    done(format!("ok tracking {}", chain.join(", ")))
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// Leaves out PRs from forks: their branches only share a name with ours.
fn own(prs: &Value) -> impl Iterator<Item = &Value> {
    let prs = prs.as_array().into_iter().flatten();
    prs.filter(|pr| pr["isCrossRepository"] != true)
}

pub fn show(repo: &Repo) -> Result<Report, Error> {
    let stacks = Stacks::load(repo)?;
    let here = current(repo)?;
    let list = match stacks.contains(&here) {
        true => stacks.whole(&here)?,
        false => stacks.above(&here),
    };
    let Some(first) = list.first() else {
        return done("no stack here. Start one with: cz-rs stack create <name>".into());
    };
    let mut lines = vec![format!("  {}", first.parent)];
    let mut previous = &first.parent;
    for branch in &list {
        let parent = stacks.parent_tip(branch)?;
        let base = stacks.base(branch, &parent)?;
        let mark = if branch.name == here { '>' } else { ' ' };
        let n = count(repo, &[&format!("{base}..{}", branch.tip)])?;
        let mut line = format!("{mark} {}: {}", branch.name, gh::count(n, "commit"));
        if branch.parent != *previous {
            line += &format!(", on {}", branch.parent);
        }
        let pushed = format!("refs/remotes/origin/{}", branch.name);
        line += match repo.output(&["rev-parse", "--verify", "--quiet", &pushed]) {
            Err(_) => ", not pushed",
            Ok(id) if id == branch.tip => ", pushed",
            Ok(_) => ", differs from origin",
        };
        if stacks.is_behind(branch, &base, &parent, false) {
            line += ", needs restack";
        }
        if let Some(path) = &branch.elsewhere {
            line += &format!(", checked out in {}", path.display());
        }
        lines.push(line);
        previous = &branch.name;
    }
    Ok(Report {
        lines,
        complete: true,
    })
}

#[derive(Serialize, Deserialize)]
struct Moved {
    branch: String,
    /// Its record before, or none when it had left the stack.
    record: Option<String>,
    old: String,
    /// Unknown while git is working on it.
    new: Option<String>,
    onto: String,
    parent: String,
}

/// What the last restack in this worktree did. It lives in the worktree's own git directory, so
/// two agents never share one.
#[derive(Serialize, Deserialize, Default)]
struct Journal {
    /// The branch to return to.
    start: String,
    merge: bool,
    latest: bool,
    done: bool,
    moved: Vec<Moved>,
}

impl Journal {
    fn path(repo: &Repo) -> Result<PathBuf, String> {
        repo.git_path("CZ_STACK_UNDO")
    }

    fn load(repo: &Repo) -> Result<Option<Self>, String> {
        let path = Self::path(repo)?;
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(None);
        };
        serde_json::from_str(&text).map(Some).map_err(|e| {
            let e = at(&path, e);
            format!("{e}. Old commits are still in `git reflog`. Delete this file to go on")
        })
    }

    /// Written aside and renamed, so an interruption leaves the old or the new one.
    fn save(&self, repo: &Repo) -> Result<(), String> {
        let path = Self::path(repo)?;
        let new = path.with_extension("new");
        let json = serde_json::to_string(self).expect("strings serialise");
        fs::write(&new, json).map_err(|e| at(&new, e))?;
        fs::rename(&new, &path).map_err(|e| at(&path, e))
    }

    fn clear(repo: &Repo) -> Result<(), String> {
        let _ = fs::remove_file(Self::path(repo)?);
        let list = ["for-each-ref", "--format=%(refname)", UNDO_REFS];
        for name in repo.output(&list)?.lines() {
            repo.output(&["update-ref", "-d", name])?;
        }
        Ok(())
    }

    /// Remembers a branch before anything touches it. The ref keeps its commits from cleanup.
    fn record(&mut self, repo: &Repo, branch: &Branch, onto: &str) -> Result<(), String> {
        let known = self.moved.iter().position(|m| m.branch == branch.name);
        let mut entry = match known {
            Some(at) => self.moved.remove(at),
            None => Moved {
                branch: branch.name.clone(),
                record: Some(format!("{} {}", branch.base, branch.parent)),
                old: branch.tip.clone(),
                new: Some(branch.tip.clone()),
                onto: String::new(),
                parent: String::new(),
            },
        };
        let ours = match &entry.new {
            Some(new) => *new == branch.tip,
            None => !ancestor(repo, &entry.old, &branch.tip),
        };
        if !ours {
            // New commits arrived since; going back must keep them.
            entry.old = branch.tip.clone();
        }
        entry.new = onto.is_empty().then(|| branch.tip.clone());
        entry.onto = onto.into();
        entry.parent = branch.parent.clone();
        let name = format!("{UNDO_REFS}/{}", branch.name);
        repo.output(&["update-ref", &name, &entry.old])?;
        self.moved.push(entry);
        self.save(repo)
    }

    /// The branch git was working on when the last run stopped.
    fn open(&mut self) -> Option<&mut Moved> {
        if self.done {
            return None;
        }
        self.moved.last_mut().filter(|m| m.new.is_none())
    }

    /// Notes that the open step is finished.
    fn close(&mut self, repo: &Repo) -> Result<(), String> {
        if let Some(entry) = self.open() {
            place(repo, &entry.branch, &entry.onto, &entry.parent)?;
            entry.new = Some(tip(repo, &entry.branch)?);
        }
        self.save(repo)
    }
}

/// The branch a stopped rebase or merge of ours is about.
fn stopped_at(repo: &Repo, journal: &mut Journal) -> Result<Option<String>, String> {
    let Some(entry) = journal.open() else {
        return Ok(None);
    };
    let head = repo.git_path("rebase-merge/head-name")?;
    let ours = match fs::read_to_string(head) {
        Ok(name) => name.trim() == format!("refs/heads/{}", entry.branch),
        Err(_) => {
            let merging = repo.output(&["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]);
            merging.is_ok_and(|id| id == entry.onto)
                && current(repo).is_ok_and(|name| name == entry.branch)
        }
    };
    Ok(ours.then(|| entry.branch.clone()))
}

fn conflict(repo: &Repo, name: &str, parent: &str) -> Result<Option<Error>, String> {
    let list = ["diff", "--name-only", "--diff-filter=U"];
    let files = Repo::at(repo.root()?).output(&list)?;
    if files.is_empty() {
        return Ok(None);
    }
    let files = files.replace('\n', ", ");
    Ok(Some(other(format!(
        "{name} conflicts with {parent} in: {files}\nEdit them, run `git add <files>`, then: cz-rs stack restack\nTo go back to the start: cz-rs stack undo"
    ))))
}

const QUIET: [&str; 8] = [
    "-c",
    "core.editor=true",
    "-c",
    "rebase.autoStash=false",
    "-c",
    "rebase.autoSquash=false",
    "-c",
    "rebase.updateRefs=false",
];

/// Turns a failed git step into the next thing to do.
fn step(repo: &Repo, name: &str, parent: &str, args: &[&str]) -> Result<(), Error> {
    let Err(e) = repo.output(&[&QUIET, args].concat()) else {
        return Ok(());
    };
    if let Some(conflict) = conflict(repo, name, parent)? {
        return Err(conflict);
    }
    let next = match in_progress(repo)? {
        true => "\nFix it, then: cz-rs stack restack\nTo go back to the start: cz-rs stack undo",
        false => "",
    };
    Err(other(format!("git could not move {name}: {e}{next}")))
}

/// Brings the parent into the branch with a merge commit, so no published commit is replaced.
/// The base is given, not searched: after a squash merge, git's own choice would conflict.
fn merge_step(repo: &Repo, branch: &Branch, base: &str, onto: &str) -> Result<(), Error> {
    repo.output(&["switch", "--quiet", &branch.name])?;
    let args = ["merge-recursive", base, "--", "HEAD", onto];
    let merged = repo.output(&args);
    let conflict = conflict(repo, &branch.name, &branch.parent)?;
    if let (Err(e), None) = (merged, &conflict) {
        return Err(other(format!("git could not merge {}: {e}", branch.name)));
    }
    let write = |name: &str, text: String| {
        let path = repo.git_path(name)?;
        fs::write(&path, text).map_err(|e| at(&path, e))
    };
    let message = format!("Merge {} into {}\n", branch.parent, branch.name);
    write("MERGE_MSG", message)?;
    write("MERGE_HEAD", format!("{onto}\n"))?;
    match conflict {
        Some(conflict) => Err(conflict),
        None => finish_merge(repo, &branch.name, &branch.parent),
    }
}

fn finish_merge(repo: &Repo, name: &str, parent: &str) -> Result<(), Error> {
    step(repo, name, parent, &["commit", "--quiet", "--no-edit"])
}

enum Landed {
    No,
    /// Everything up to this commit is in the trunk; later commits are not.
    Upto(String),
    Whole,
}

fn landed(repo: &Repo, branch: &Branch, base: &str, trunk: &str) -> Result<Landed, String> {
    if branch.base == branch.tip {
        return Ok(Landed::No);
    }
    if ancestor(repo, &branch.tip, trunk) {
        return Ok(Landed::Whole);
    }
    if base == branch.tip {
        return Ok(Landed::No);
    }
    // `git cherry` marks a commit with `-` when the trunk has the same change.
    let applied = |tip: &str| {
        let list = repo.output(&["cherry", trunk, tip, base])?;
        Ok::<_, String>(!list.is_empty() && list.lines().all(|l| l.starts_with('-')))
    };
    let merges = count(repo, &["--merges", &format!("{base}..{}", branch.tip)])?;
    if merges == 0 && applied(&branch.tip)? {
        return Ok(Landed::Whole);
    }
    // The branch as one commit, which is what a squash merge makes of it.
    let tree = format!("{}^{{tree}}", branch.tip);
    if let Ok(one) = repo.output(&["commit-tree", &tree, "-p", base, "-m", "squash"]) {
        if applied(&one)? {
            return Ok(Landed::Whole);
        }
    }
    if !has_origin(repo) {
        return Ok(Landed::No);
    }
    // The squash may differ from the branch, so ask GitHub. Without `gh` the answer is no.
    let fields = "headRefOid,mergeCommit,isCrossRepository";
    let list = [
        "pr",
        "list",
        "--head",
        &branch.name,
        "--state",
        "merged",
        "--json",
        fields,
    ];
    let prs = gh::json(repo, &list).unwrap_or_default();
    for pr in own(&prs) {
        let head = text(pr, "headRefOid");
        if !ancestor(repo, &text(&pr["mergeCommit"], "oid"), trunk) {
            continue;
        }
        if head == branch.tip {
            return Ok(Landed::Whole);
        }
        if ancestor(repo, &head, &branch.tip) && !ancestor(repo, &head, base) {
            return Ok(Landed::Upto(head));
        }
    }
    Ok(Landed::No)
}

/// Puts every branch back on top of its parent, or continues after a conflict.
pub fn restack(repo: &Repo, merge: bool, latest: bool) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    let mut journal = Journal::load(repo)?.unwrap_or_default();
    if let Some(name) = stopped_at(repo, &mut journal)? {
        let parent = Stacks::load(repo)?.get(&name)?.parent.clone();
        if let Some(conflict) = conflict(repo, &name, &parent)? {
            return Err(conflict);
        }
        match repo.has_ref("MERGE_HEAD") {
            true => finish_merge(repo, &name, &parent)?,
            false => step(repo, &name, &parent, &["rebase", "--continue"])?,
        }
        journal.close(repo)?;
        // Siblings above the stopped branch stay out of it.
        let start = journal.start.clone();
        return run(repo, journal, &start, None);
    }
    ensure_clean(repo)?;
    let name = current(repo)?;
    Stacks::load(repo)?.get(&name)?;
    if has_origin(repo) {
        fetch(repo)?;
    }
    if journal.done || journal.moved.is_empty() {
        Journal::clear(repo)?;
        journal = Journal::default();
    }
    journal.start = name.clone();
    (journal.merge, journal.latest) = (merge, latest);
    run(repo, journal, &name, None)
}

fn run(
    repo: &Repo,
    mut journal: Journal,
    from: &str,
    merged: Option<&str>,
) -> Result<Report, Error> {
    let (merge, latest) = (journal.merge, journal.latest);
    let (mut lines, mut left) = (Vec::new(), Vec::new());
    let mut waiting = BTreeSet::new();
    let mut moved = 0;
    for branch in Stacks::load(repo)?.whole(from)? {
        // Read again: the steps before this one moved its parent.
        let stacks = Stacks::load(repo)?;
        let Some(branch) = stacks.branches.get(&branch.name) else {
            continue;
        };
        if waiting.contains(&branch.parent) {
            waiting.insert(branch.name.clone());
            continue;
        }
        let onto = stacks.parent_tip(branch)?;
        let mut base = stacks.base(branch, &onto)?;
        if !stacks.contains(&branch.parent) {
            let state = match merged {
                Some(name) if name == branch.name => Landed::Whole,
                _ => landed(repo, branch, &base, &onto)?,
            };
            match state {
                Landed::No => {}
                Landed::Upto(id) => base = id,
                Landed::Whole => {
                    for child in stacks.children(&branch.name) {
                        let base = stacks.base(child, &branch.tip)?;
                        journal.record(repo, child, "")?;
                        place(repo, &child.name, &base, &branch.parent)?;
                    }
                    journal.record(repo, branch, "")?;
                    write_record(repo, &branch.name, None)?;
                    lines.push(format!("{} has landed in {}", branch.name, branch.parent));
                    continue;
                }
            }
        }
        if !stacks.is_behind(branch, &base, &onto, latest) {
            if stacks.contains(&branch.parent) && branch.base != onto {
                place(repo, &branch.name, &onto, &branch.parent)?;
            }
            continue;
        }
        if let Some(path) = &branch.elsewhere {
            left.push(format!(
                "{} is checked out in another worktree and was left alone. Next: cz-rs -C {} stack restack",
                branch.name,
                path.display()
            ));
            waiting.insert(branch.name.clone());
            continue;
        }
        journal.record(repo, branch, &onto)?;
        // A rebase would drop the merge commits of a branch that was updated by merge.
        let merges = count(repo, &["--merges", &format!("{base}..{}", branch.tip)])? > 0;
        let how = if merge || merges {
            merge_step(repo, branch, &base, &onto)?;
            "merged"
        } else {
            let args = ["rebase", "--quiet", "--merge", "--onto", &onto, &base];
            let args = [&args[..], &[&branch.name]].concat();
            step(repo, &branch.name, &branch.parent, &args)?;
            "rebased"
        };
        journal.close(repo)?;
        moved += 1;
        lines.push(match how {
            "merged" => format!("{} now includes {}", branch.name, branch.parent),
            _ => format!("{} rebased onto {}", branch.name, branch.parent),
        });
    }
    if current(repo).ok().as_ref() != Some(&journal.start) && tip(repo, &journal.start).is_ok() {
        repo.output(&["switch", "--quiet", &journal.start])?;
    }
    journal.done = true;
    if journal.moved.is_empty() {
        Journal::clear(repo)?;
    } else {
        journal.save(repo)?;
    }
    let complete = left.is_empty();
    lines.extend(left);
    if complete && lines.is_empty() {
        lines.push("ok every branch is on top of its parent".into());
    } else if moved > 0 {
        lines.push("To go back: cz-rs stack undo".into());
    }
    Ok(Report { lines, complete })
}

/// Puts every branch back where it was before the last restack in this worktree.
pub fn undo(repo: &Repo) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    let Some(mut journal) = Journal::load(repo)? else {
        return Err(other("there is no restack to undo in this worktree"));
    };
    if stopped_at(repo, &mut journal)?.is_some() {
        let what = match repo.has_ref("MERGE_HEAD") {
            true => "merge",
            false => "rebase",
        };
        repo.output(&[what, "--abort"])?;
    }
    ensure_clean(repo)?;
    let heads = Stacks::load(repo)?;
    // Everything is checked before the first change.
    for entry in &journal.moved {
        let now = tip(repo, &entry.branch)
            .map_err(|_| other(format!("{} no longer exists", entry.branch)))?;
        if now == entry.old {
            continue;
        }
        let elsewhere = heads.branches.get(&entry.branch);
        if let Some(path) = elsewhere.and_then(|b| b.elsewhere.as_ref()) {
            let why = format!(
                "{} is now checked out in {}. Nothing was undone",
                entry.branch,
                path.display()
            );
            return Err(other(why));
        }
        if entry.new.as_ref().is_some_and(|new| *new != now) {
            let why = format!(
                "{} changed after the restack. Nothing was undone. Its commit from before is {}",
                entry.branch, entry.old
            );
            return Err(other(why));
        }
    }
    let here = current(repo)?;
    let mut names = Vec::new();
    for entry in &journal.moved {
        let now = tip(repo, &entry.branch)?;
        if now != entry.old {
            if entry.branch == here {
                repo.output(&["reset", "--quiet", "--keep", &entry.old])?;
            } else {
                let name = format!("refs/heads/{}", entry.branch);
                let why = "cz-rs stack undo";
                repo.output(&["update-ref", "-m", why, &name, &entry.old, &now])?;
            }
            names.push(format!("{} (was {})", entry.branch, short(&now)));
        }
        write_record(repo, &entry.branch, entry.record.as_deref())?;
    }
    if here != journal.start && tip(repo, &journal.start).is_ok() {
        repo.output(&["switch", "--quiet", &journal.start])?;
    }
    Journal::clear(repo)?;
    done(match names.is_empty() {
        true => "ok back to the state before the restack".into(),
        false => format!("ok restored {}", names.join(", ")),
    })
}

struct Pull {
    number: u64,
    base: String,
    data: Value,
}

fn open_pull(repo: &Repo, name: &str, fields: &str) -> Result<Option<Pull>, String> {
    let fields = format!("number,baseRefName,headRefOid,isCrossRepository{fields}");
    let list = [
        "pr", "list", "--head", name, "--state", "open", "--json", &fields,
    ];
    let prs = gh::json(repo, &list)?;
    let pull = own(&prs).next().map(|pr| Pull {
        number: pr["number"].as_u64().unwrap_or_default(),
        base: text(pr, "baseRefName"),
        data: pr.clone(),
    });
    Ok(pull)
}

/// Commits on origin that this branch never had in this clone and does not contain now, oldest
/// first. Replacing the remote branch would lose them. Commits of the trunk are safe there.
fn foreign(repo: &Repo, branch: &Branch, theirs: &str, trunk: &str) -> Result<Vec<String>, String> {
    let name = format!("refs/heads/{}", branch.name);
    let past = ["log", "-g", "-n", "1000", "--format=%H", &name];
    let past = repo.output(&past).unwrap_or_default();
    let mut args = vec!["rev-list", "--reverse", theirs, "--not", &branch.tip, trunk];
    args.extend(past.lines());
    let unknown = repo.output(&args)?;
    // GitHub rebases the rest of a stack after a merge: new commits, same changes.
    let same = repo.output(&["cherry", &branch.tip, theirs])?;
    let same: BTreeSet<_> = same.lines().filter_map(|l| l.strip_prefix("- ")).collect();
    let lost = unknown.lines().filter(|id| !same.contains(id));
    Ok(lost.map(String::from).collect())
}

fn remote_tips(repo: &Repo, list: &[Branch]) -> Result<BTreeMap<String, String>, String> {
    let names: Vec<_> = list
        .iter()
        .map(|b| format!("refs/heads/{}", b.name))
        .collect();
    let mut args = vec!["ls-remote", "origin"];
    args.extend(names.iter().map(String::as_str));
    let found = repo.output(&args)?;
    let pairs = found.lines().filter_map(|line| {
        let (id, name) = line.split_once('\t')?;
        Some((name.strip_prefix("refs/heads/")?.into(), id.into()))
    });
    Ok(pairs.collect())
}

/// Pushes the stack and gives every branch a pull request with the right base. `new` says what
/// only the author knows about the pull requests that do not exist yet.
pub fn submit(
    repo: &Repo,
    config: &Config,
    new: &Details,
    person: Person,
) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    let here = current(repo)?;
    Stacks::load(repo)?.get(&here)?;
    fetch(repo)?;
    let stacks = Stacks::load(repo)?;
    let mut list = stacks.whole(&here)?;
    let trunk = stacks.parent_tip(&list[0])?;
    let remote = remote_tips(repo, &list)?;
    let mut left = Vec::new();
    list.retain(|b| {
        let Some(path) = &b.elsewhere else {
            return true;
        };
        left.push(format!(
            "{} is checked out in another worktree and was left alone. Next: cz-rs -C {} stack submit",
            b.name,
            path.display()
        ));
        false
    });

    let mut wanted: Vec<Details> = Vec::new();
    let mut update = Update::default();
    for branch in &list {
        let name = &branch.name;
        let parent = stacks.parent_tip(branch)?;
        let base = stacks.base(branch, &parent)?;
        let bottom = !stacks.contains(&branch.parent);
        if bottom && matches!(landed(repo, branch, &base, &parent)?, Landed::Whole) {
            let why = format!("{name} has landed. Run: cz-rs stack restack");
            return Err(other(why));
        }
        if stacks.is_behind(branch, &base, &parent, false) {
            let why = format!(
                "{name} is not on top of {}. Run: cz-rs stack restack",
                branch.parent
            );
            return Err(other(why));
        }
        let range = format!("{base}..{}", branch.tip);
        if count(repo, &[&range])? == 0 {
            left.push(format!("{name} has no commits yet and was left out"));
            continue;
        }
        let sent = wanted
            .iter()
            .any(|d| d.branch.as_ref() == Some(&branch.parent));
        if !bottom && !sent && !remote.contains_key(&branch.parent) {
            let why = format!(
                "{name} is on {}, which is not on origin. Submit that one first",
                branch.parent
            );
            return Err(other(why));
        }
        if let Some(old) = remote.get(name) {
            update.branch(repo, branch, old, &trunk)?;
        }
        let mut details = Details {
            branch: Some(name.clone()),
            base: Some(branch.parent.clone()),
            ..Details::default()
        };
        match open_pull(repo, name, "")? {
            Some(pull) if pull.base == branch.parent => {}
            // Before the push when possible, so checks run against the right base.
            Some(pull) if bottom || remote.contains_key(&branch.parent) => {
                update.plan.push(format!(
                    "change the base of #{} ({name}) from {} to {}",
                    pull.number, pull.base, branch.parent
                ));
                let edit = (pull.number.to_string(), branch.parent.clone());
                update.bases.push(edit);
            }
            Some(_) => {}
            None => {
                let headers = ["log", "--reverse", "--no-merges", "--format=%s", &range];
                let headers = repo.output(&headers)?;
                details = Details {
                    title: headers.lines().next().map(String::from),
                    ..details
                };
                details.why.clone_from(&new.why);
                details.tested.clone_from(&new.tested);
                details.size_reason.clone_from(&new.size_reason);
                details.draft = new.draft;
            }
        }
        wanted.push(details);
    }
    let mut lines = Vec::new();
    if update.rewrites {
        let tips = list.iter().map(|b| b.tip.as_str());
        update.send(repo, config, tips, person)?;
        lines.push(format!("ok updated {} on origin", update.names.join(", ")));
    }
    // Opens what is missing, and makes every change that replaces nothing.
    let done = pr::publish(repo, config, &wanted, None, person).map_err(|e| match e {
        Error::NeedsApproval(why) if update.rewrites => Error::NeedsApproval(format!(
            "{}. The rest needs its own approval: {why}",
            lines[0]
        )),
        e => e,
    })?;
    lines.extend(done.warnings.iter().map(|w| format!("warning: {}", w.text)));
    let changed = done.prs.iter().filter(|pr| pr.what != "unchanged");
    lines.extend(changed.map(|pr| {
        format!(
            "ok {} #{} {} ({} into {})",
            pr.what, pr.number, pr.url, pr.branch, pr.base
        )
    }));
    if lines.is_empty() {
        lines.push("ok nothing to submit".into());
    }
    let complete = left.is_empty();
    lines.extend(left);
    Ok(Report { lines, complete })
}

/// Changes to branches that origin already has. Sent here only when one of them replaces
/// published commits, because `pr::publish` never does that.
#[derive(Default)]
struct Update {
    rewrites: bool,
    plan: Vec<String>,
    names: Vec<String>,
    leases: Vec<String>,
    push: Vec<String>,
    /// PR number and its new base.
    bases: Vec<(String, String)>,
}

impl Update {
    fn branch(
        &mut self,
        repo: &Repo,
        branch: &Branch,
        old: &str,
        trunk: &str,
    ) -> Result<(), Error> {
        let name = &branch.name;
        if old == branch.tip {
            return Ok(());
        }
        let new = short(&branch.tip);
        if ancestor(repo, old, &branch.tip) {
            self.plan
                .push(format!("push {name} to origin, adds {}..{new}", short(old)));
        } else {
            let lost = foreign(repo, branch, old, trunk)?;
            if !lost.is_empty() {
                let why = format!(
                    "{name} on origin has changes that this clone never had. Nothing was pushed.\nSee them: git log {name}..origin/{name}\nAdd them: git switch {name}, then git cherry-pick {}",
                    lost.join(" ")
                );
                return Err(other(why));
            }
            self.rewrites = true;
            self.plan.push(format!(
                "push {name} to origin, REWRITES PUBLISHED HISTORY: {} is replaced by {new}. Anyone who has {name} must reset it. To update without rewriting, refuse this, then: cz-rs stack undo, cz-rs stack restack --merge",
                short(old)
            ));
        }
        self.names.push(name.clone());
        self.leases
            .push(format!("--force-with-lease=refs/heads/{name}:{old}"));
        self.push.push(format!("{}:refs/heads/{name}", branch.tip));
        Ok(())
    }

    fn send<'a>(
        &self,
        repo: &Repo,
        config: &Config,
        tips: impl Iterator<Item = &'a str>,
        person: Person,
    ) -> Result<(), Error> {
        for tip in tips {
            let mut found = scan::unpushed_from(repo, config, tip)?;
            found.retain(|f| f.level == Level::Block);
            if !found.is_empty() {
                return Err(Error::Rejected(found));
            }
        }
        let plan = format!("cz-rs stack submit\n{}", self.plan.join("\n"));
        approve::require(repo, config, &plan, person)?;
        for (number, base) in &self.bases {
            gh::run(repo, &["pr", "edit", number, "--base", base])?;
        }
        let mut args = vec!["push", "--quiet", "--atomic"];
        args.extend(self.leases.iter().map(String::as_str));
        args.push("origin");
        args.extend(self.push.iter().map(String::as_str));
        let pushed = repo.output(&args);
        pushed.map_err(|e| format!("nothing was pushed: {e}"))?;
        Ok(())
    }
}

/// The number of the open PR that shows exactly this commit on this parent.
pub(crate) fn submitted(repo: &Repo, branch: &Branch, fields: &str) -> Result<(u64, Value), Error> {
    let name = &branch.name;
    let next = "Run: cz-rs stack submit";
    let Some(pull) = open_pull(repo, name, fields)? else {
        return Err(other(format!("{name} has no open PR. {next}")));
    };
    if pull.base != branch.parent || text(&pull.data, "headRefOid") != branch.tip {
        let why = format!("#{} is not up to date with {name}. {next}", pull.number);
        return Err(other(why));
    }
    Ok((pull.number, pull.data))
}

/// Checks that failed and checks that are not finished.
fn checks(pull: &Value) -> (Vec<String>, Vec<String>, usize) {
    let (mut failed, mut waiting) = (Vec::new(), Vec::new());
    let list = pull["statusCheckRollup"].as_array();
    let list = list.map(Vec::as_slice).unwrap_or_default();
    for check in list {
        // Check runs have a name and a conclusion, commit statuses a context and a state.
        let name = check["name"].as_str().or_else(|| check["context"].as_str());
        let name = name.unwrap_or("unnamed").to_string();
        let result = check["conclusion"].as_str().filter(|c| !c.is_empty());
        match result.or_else(|| check["state"].as_str()) {
            Some("SUCCESS" | "NEUTRAL" | "SKIPPED") => {}
            None | Some("PENDING" | "EXPECTED") => waiting.push(name),
            Some(_) => failed.push(name),
        }
    }
    (failed, waiting, list.len())
}

/// Asks GitHub to merge and waits for the answer. Returns its status and details.
pub(crate) fn merge_request(
    repo: &Repo,
    number: u64,
    options: &[&str],
) -> Result<(String, Value), Error> {
    let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/merge-async");
    let mut args = vec!["api", "--method", "PUT", &path];
    for option in options {
        args.extend(["-f", option]);
    }
    // Sent once: a second request after a lost answer could meet a merged PR.
    let mut answer = gh::parse(&gh::call(repo, &args, "", gh::LIMIT)?)?;
    let id = text(&answer["details"], "uuid");
    let result = format!("{path}/{id}");
    for _ in 0..120 {
        let status = text(&answer, "status");
        match status.as_str() {
            "pending" => sleep(Duration::from_secs(1)),
            "merged" | "enqueued" => return Ok((status, answer["details"].clone())),
            _ => {
                let why = text(&answer["details"], "message");
                return Err(other(format!("GitHub did not merge #{number}: {why}")));
            }
        }
        answer = gh::json(repo, &["api", &result])?;
    }
    Err(other(format!(
        "GitHub is still working on #{number}. Look at it with: gh pr view {number}"
    )))
}

/// Merges the lowest PR of the stack, then moves the rest onto the result.
pub fn land(repo: &Repo, config: &Config, method: &str, person: Person) -> Result<Report, Error> {
    let _lock = lock(repo)?;
    ensure_clean(repo)?;
    let here = current(repo)?;
    Stacks::load(repo)?.get(&here)?;
    fetch(repo)?;
    let stacks = Stacks::load(repo)?;
    let list = stacks.below(&here)?;
    let bottom = &list[0];
    let (name, trunk) = (&bottom.name, &bottom.parent);
    let (number, pull) = submitted(repo, bottom, ",isDraft,statusCheckRollup")?;
    if pull["isDraft"] == true {
        let why = format!("#{number} is a draft. When it is ready: gh pr ready {number}");
        return Err(other(why));
    }
    // What lands must be what was tested: this commit, with the newest trunk below it.
    if !ancestor(repo, &stacks.parent_tip(bottom)?, &bottom.tip) {
        let why = format!("{trunk} has moved since {name} was tested. Run: cz-rs stack restack --latest, then cz-rs stack submit, and land when its checks pass");
        return Err(other(why));
    }
    let (failed, waiting, total) = checks(&pull);
    if !failed.is_empty() {
        let why = format!("checks failed on #{number}: {}", failed.join(", "));
        return Err(other(why));
    }
    if !waiting.is_empty() {
        let why = format!("#{number} still waits for: {}", waiting.join(", "));
        return Err(other(why));
    }
    let tested = match total {
        0 => "NO CHECKS RAN on it".into(),
        n => format!("all checks passed ({n})"),
    };
    let plan = format!(
        "cz-rs stack land\nmerge #{number} ({name}, {}) into {trunk} on GitHub, method {method}. {tested}",
        short(&bottom.tip)
    );
    approve::require(repo, config, &plan, person)?;
    let sha = format!("sha={}", bottom.tip);
    let method = format!("merge_method={method}");
    let (status, details) = merge_request(repo, number, &[&method, &sha])?;
    if status == "enqueued" {
        let line = format!("ok #{number} is in the merge queue. Follow it with: cz-rs queue");
        return done(line);
    }
    let landed = format!("ok #{number} ({name}) landed in {trunk}");
    let after = |e: &dyn std::fmt::Display| other(format!("{landed}, then this stopped:\n{e}"));
    fetch(repo).map_err(|e| after(&e))?;
    let seen = trunk_tip(repo, trunk).is_some_and(|t| ancestor(repo, &text(&details, "sha"), &t));
    if !seen {
        let next = "origin does not show the merge yet. Run: cz-rs stack restack";
        return Err(after(&next));
    }
    Journal::clear(repo)?;
    let journal = Journal {
        start: here.clone(),
        ..Journal::default()
    };
    let mut report = run(repo, journal, &here, Some(name)).map_err(|e| after(&e))?;
    report.lines[0] = landed;
    if !stacks.above(name).is_empty() {
        report.lines.push("Next: cz-rs stack submit".into());
    }
    Ok(report)
}
