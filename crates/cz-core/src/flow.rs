//! Branches and worktrees: start one, keep it up to date, remove it once it is merged.

use crate::{
    approve::{self, Person},
    git::at,
    host::line,
    scan, setup,
    stack::{self, Stacks},
    trees,
    undo::{self, Action, Removals, Removed},
    Config, Error, Level, Repo,
};
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

const TRUNKS: [&str; 3] = ["main", "master", "develop"];
/// What follows these is a version, or was chosen by a tool.
const FREE_PREFIXES: [&str; 4] = ["release", "hotfix", "dependabot", "renovate"];
const SHOWN_IGNORED: usize = 20;
/// How many file names of one worktree a person is asked about by name.
const SHOWN_LOST: usize = 100;
/// How far back `finish` looks for the commit that merged a branch.
const MAX_MERGES: &str = "--max-count=200";
/// Folders a build creates again, when git ignores all of them. `scan` knows dependency folders
/// and caches.
const BUILD_FOLDERS: [&str; 4] = ["target", "dist", "build", "coverage"];

/// The branch that work starts from and returns to.
#[derive(Clone, Debug)]
pub struct Base {
    pub remote: Option<String>,
    pub branch: String,
}

impl Base {
    pub fn find(repo: &Repo, config: &Config) -> Result<Self, String> {
        let remotes = repo.output(&["remote"])?;
        let remotes: Vec<&str> = remotes.lines().collect();
        let known = ["upstream", "origin"];
        let remote = match known.into_iter().find(|r| remotes.contains(r)) {
            None if remotes.len() == 1 => Some(remotes[0]),
            found => found,
        };
        let exists = |name: &str| repo.has_ref(&format!("refs/{name}"));
        let mut branch = config.branch.base.clone();
        if let (true, Some(remote)) = (branch.is_empty(), remote) {
            let head = format!("refs/remotes/{remote}/HEAD");
            let head = repo.output(&["symbolic-ref", "--quiet", &head]);
            let prefix = format!("refs/remotes/{remote}/");
            branch = match head
                .ok()
                .and_then(|h| h.strip_prefix(&prefix).map(String::from))
            {
                Some(name) => name,
                None => {
                    let found = |t: &&&str| exists(&format!("remotes/{remote}/{t}"));
                    TRUNKS.iter().find(found).copied().unwrap_or("").into()
                }
            };
        }
        if branch.is_empty() {
            let found = |t: &&&str| exists(&format!("heads/{t}"));
            branch = TRUNKS.iter().find(found).copied().unwrap_or("").into();
        }
        if branch.is_empty() {
            return Err(
                "no base branch found. Name it in cz-rs.toml: [branch] base = \"<name>\"".into(),
            );
        }
        Ok(Self {
            remote: remote.map(String::from),
            branch,
        })
    }

    /// As people write it: `origin/main`, or `main` without a remote.
    pub fn name(&self) -> String {
        match &self.remote {
            Some(remote) => format!("{remote}/{}", self.branch),
            None => self.branch.clone(),
        }
    }

    pub(crate) fn full_ref(&self) -> String {
        match &self.remote {
            Some(remote) => format!("refs/remotes/{remote}/{}", self.branch),
            None => format!("refs/heads/{}", self.branch),
        }
    }

    /// Finds the base and brings its remote state up to date.
    pub fn fetch(repo: &Repo, config: &Config, offline: bool) -> Result<Self, String> {
        let mut base = Self::find(repo, config)?;
        let Some(remote) = base.remote.clone() else {
            return base.check(repo);
        };
        if !offline {
            let branch = format!("refs/heads/{}", base.branch);
            let spec = format!("+{branch}:{}", base.full_ref());
            let fetch = ["fetch", "--quiet", "--no-tags", &remote, &spec];
            if let Err(e) = retry_locked(|| repo.output(&fetch)) {
                let there = repo.output(&["ls-remote", &remote, &branch]);
                if there.as_deref() != Ok("") {
                    return Err(format!(
                        "could not fetch {}: {e}\nTry again, or use the last known state with --offline",
                        base.name()
                    ));
                }
                // The remote answers but has no base yet, as in a new project.
                base.remote = None;
            }
        }
        if base.remote.is_some() && !repo.has_ref(&base.full_ref()) {
            base.remote = None;
        }
        base.check(repo)
    }

    fn check(self, repo: &Repo) -> Result<Self, String> {
        match repo.has_ref(&self.full_ref()) {
            true => Ok(self),
            false => Err(format!("base branch {:?} has no commits here", self.name())),
        }
    }
}

/// Parallel calls compete for git's lock files. The loser only has to try again.
pub(crate) fn retry_locked(
    mut run: impl FnMut() -> Result<String, String>,
) -> Result<String, String> {
    // Git's messages may be translated, but they always name the ref or the file.
    let signs = ["'refs/", ".lock"];
    let mut left = 50;
    loop {
        match run() {
            Err(e) if left > 0 && signs.iter().any(|s| e.contains(s)) => {
                left -= 1;
                thread::sleep(Duration::from_millis(40));
            }
            done => return done,
        }
    }
}

/// Whether an ignored file or folder comes back with the next build or install.
fn is_rebuildable(file: &str) -> bool {
    let mut folders = file.trim_end_matches('/').split('/');
    let is_file = !file.ends_with('/');
    // Something else can be ignored inside a `build` folder that git tracks.
    let built = folders.any(|f| f == "target" || (!is_file && BUILD_FOLDERS.contains(&f)));
    let kept = [".log", ".orig", ".swp"]
        .iter()
        .any(|end| file.ends_with(end));
    built || (!kept && scan::junk_file(file).is_some())
}

pub(crate) fn current_branch(repo: &Repo) -> Result<String, String> {
    repo.output(&["branch", "--show-current"])
}

fn commit_of(repo: &Repo, name: &str) -> Result<String, String> {
    repo.output(&["rev-parse", "--verify", &format!("{name}^{{commit}}")])
}

pub fn short(id: &str) -> &str {
    id.get(..9).unwrap_or(id)
}

/// The operation git is in the middle of, if any.
pub(crate) fn busy(repo: &Repo) -> Result<Option<&'static str>, String> {
    for (file, what) in [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
        ("BISECT_LOG", "bisect"),
    ] {
        if repo.git_path(file)?.exists() {
            return Ok(Some(what));
        }
    }
    Ok(None)
}

pub(crate) fn refuse_busy(repo: &Repo) -> Result<(), String> {
    match busy(repo)? {
        Some("bisect") => Err("a bisect is in progress. End it: git bisect reset".into()),
        Some(what) => Err(format!(
            "a {what} is in progress. Finish it, or go back: git {what} --abort"
        )),
        None => Ok(()),
    }
}

/// Uncommitted files, from the top of the repository.
#[derive(Default)]
pub(crate) struct Changes {
    pub files: Vec<String>,
    /// Files whose only change is our own agent hook, and whether git tracks them.
    hooks: Vec<(String, bool)>,
}

/// Takes no lock and writes nothing, so it never gets in the way of a running agent.
pub(crate) fn changes(repo: &Repo, tracked_only: bool) -> Result<Changes, String> {
    let root = repo.root()?;
    let repo = Repo::at(&root);
    let untracked = match tracked_only {
        true => "--untracked-files=no",
        false => "--untracked-files=normal",
    };
    let status = ["--no-optional-locks", "status", "--porcelain", "-z"];
    let list = repo.output(&[&status[..], &["--no-renames", untracked]].concat())?;
    let mut found = Changes::default();
    for (state, file) in list.split('\0').filter_map(|e| e.split_at_checked(3)) {
        let is_agent = [".claude/", ".codex/", ".opencode/", ".pi/"];
        let is_agent = is_agent.iter().any(|f| file.starts_with(f));
        // Git shows a new folder as one entry, so its files are looked up.
        let files = match state == "?? " && is_agent {
            true => {
                let list = [
                    "ls-files",
                    "--others",
                    "--exclude-standard",
                    "-z",
                    "--",
                    file,
                ];
                repo.output(&list)?
            }
            false => file.into(),
        };
        for file in files.split('\0').filter(|f| !f.is_empty()) {
            let tracked = state == " M ";
            let unstaged = tracked || state == "?? ";
            if is_agent && unstaged && setup::is_only_ours(&repo, &root, file, tracked) {
                found.hooks.push((file.into(), tracked));
            } else {
                found.files.push(file.into());
            }
        }
    }
    Ok(found)
}

// Branch names

fn is_words(text: &str) -> bool {
    let separator = |c: char| c == '-' || c == '.';
    text.split(separator).all(|word| {
        !word.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

/// Commit types and branch names follow one list, with a few prefixes only branches have.
fn is_type(config: &Config, kind: &str) -> bool {
    config.types.contains_key(kind) || config.branch.types.iter().any(|t| t == kind)
}

fn type_list(config: &Config) -> String {
    let own = config.types.keys().map(String::as_str);
    let own: Vec<_> = own
        .chain(config.branch.types.iter().map(String::as_str))
        .collect();
    own.join(" ")
}

/// `123-login`, `issue-12`, `fix/ABC-123-login`: trackers make such names, and they lead back.
fn has_issue(branch: &str) -> bool {
    let is_number = |word: &str| {
        let word = word.trim_start_matches('#');
        !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit())
    };
    let is_tracker = |word: &str| {
        let known = ["issue", "issues"].contains(&word.to_lowercase().as_str());
        known || (word.len() > 1 && word.bytes().all(|b| b.is_ascii_uppercase()))
    };
    let mut parts = branch.split('/').map(|part| part.split(['-', '_']));
    parts.any(|words| {
        let words: Vec<_> = words.collect();
        is_number(words[0])
            || words
                .windows(2)
                .any(|w| is_tracker(w[0]) && is_number(w[1]))
    })
}

/// Whether a commit was made on this branch, as its reflog tells.
fn has_worked(repo: &Repo, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    let log = repo.output(&["reflog", "show", "--format=%gs", &name]);
    let made = ["commit", "cherry-pick", "am:"];
    let is_made = |line: &str| made.iter().any(|m| line.starts_with(m));
    log.is_ok_and(|log| log.lines().any(is_made))
}

/// Others may already use the name: it is on a remote, or it came from one, such as a fork.
fn is_shared(repo: &Repo, base: Option<&Base>, branch: &str) -> bool {
    let copies = format!("refs/remotes/*/{branch}");
    if repo
        .output(&["for-each-ref", "--count=1", &copies])
        .is_ok_and(|found| !found.is_empty())
    {
        return true;
    }
    let setting = |key| {
        repo.output(&["config", &format!("branch.{branch}.{key}")])
            .ok()
    };
    // Git also records the branch that a new one started from, usually the base.
    let from = setting("merge").filter(|_| setting("remote").as_deref() != Some("."));
    from.is_some_and(|name| !is_trunk(base, name.trim_start_matches("refs/heads/")))
}

/// Why a branch name breaks Conventional Branch, and how to rename it. `None` also when a
/// rename would cost more than it gives. The new name has the type of the commit, when known.
pub fn name_problem(
    repo: &Repo,
    config: &Config,
    branch: &str,
    commit: Option<&str>,
) -> Option<String> {
    let level = config.rules.branch_name;
    let fits = |(kind, words): (&str, &str)| {
        FREE_PREFIXES.contains(&kind) || (is_type(config, kind) && is_words(words))
    };
    let is_fine = branch.is_empty() || branch.split_once('/').is_some_and(fits);
    if level == Level::Off || is_fine || has_issue(branch) {
        return None;
    }
    let base = Base::find(repo, config).ok();
    // A warning is worth one line, at the first commit. A project that blocks wants every one.
    let said = || level == Level::Warn && has_worked(repo, branch);
    if is_trunk(base.as_ref(), branch) || said() || is_shared(repo, base.as_ref(), branch) {
        return None;
    }
    let words = to_words(branch.rsplit('/').next().unwrap_or(branch));
    let all = to_words(branch);
    // `Fix_login` and `fix/Login` say the type already.
    let own = all
        .split_once('-')
        .filter(|(kind, _)| is_type(config, kind));
    let mut known = commit.into_iter().chain(["feat"]);
    let known = known.find(|kind| is_type(config, kind));
    let first = known.or(config.types.keys().next().map(String::as_str));
    let (kind, words) = own.unwrap_or((first.unwrap_or("feat"), &words));
    Some(format!(
        "branch {branch:?} is not <type>/<lowercase-words>. Rename it: git branch -m {kind}/{words}"
    ))
}

fn to_words(text: &str) -> String {
    let mut words = String::new();
    for c in text.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_alphanumeric() {
            words.push(c);
        } else if !words.is_empty() && !words.ends_with(['-', '.']) {
            words.push(if c == '.' { '.' } else { '-' });
        }
    }
    words.trim_end_matches(['-', '.']).into()
}

fn new_name(config: &Config, name: &str, issue: Option<&str>) -> Result<String, String> {
    let types = type_list(config);
    let (kind, words) = name
        .split_once('/')
        .ok_or_else(|| format!("name it <type>/<what-it-does>, type is one of: {types}"))?;
    if !is_type(config, kind) {
        return Err(format!("unknown branch type {kind:?}, use one of: {types}"));
    }
    let words = match issue {
        Some(issue) => to_words(&format!("issue {issue} {words}")),
        None => to_words(words),
    };
    if words.is_empty() {
        return Err("say what the branch does after the slash".into());
    }
    Ok(format!("{kind}/{words}"))
}

// Worktrees

#[derive(Debug)]
pub(crate) struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: String,
    /// The reason, which may be empty.
    pub locked: Option<String>,
    pub main: bool,
    pub bare: bool,
}

pub(crate) fn worktrees(repo: &Repo) -> Result<Vec<Worktree>, String> {
    let list = repo.output(&["worktree", "list", "--porcelain", "-z"])?;
    let mut found: Vec<Worktree> = Vec::new();
    for line in list.split('\0') {
        if let Some(path) = line.strip_prefix("worktree ") {
            found.push(Worktree {
                path: path.into(),
                branch: None,
                head: String::new(),
                locked: None,
                main: found.is_empty(),
                bare: false,
            });
        } else if let Some(last) = found.last_mut() {
            if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                last.branch = Some(branch.into());
            }
            if let Some(head) = line.strip_prefix("HEAD ") {
                last.head = head.into();
            }
            if let Some(why) = line.strip_prefix("locked") {
                last.locked = Some(why.trim().into());
            }
            last.bare |= line == "bare";
        }
    }
    Ok(found)
}

pub(crate) fn find_worktree(repo: &Repo, branch: &str) -> Result<Option<Worktree>, String> {
    let mut all = worktrees(repo)?.into_iter();
    Ok(all.find(|w| w.branch.as_deref() == Some(branch)))
}

/// The first worktree. It outlives the linked ones.
pub(crate) fn main_worktree(repo: &Repo) -> Result<PathBuf, String> {
    let mut all = worktrees(repo)?.into_iter();
    all.next()
        .map(|w| w.path)
        .ok_or("git lists no worktree".into())
}

/// What to do with ignored files that git cannot restore.
#[derive(Clone, Debug, Default)]
pub enum Discard {
    /// They keep their worktree.
    #[default]
    Nothing,
    /// Remove them once a person agreed to the list.
    Ask,
    /// A person agreed to lose exactly these files of these worktrees.
    Agreed(BTreeMap<PathBuf, BTreeSet<String>>),
}

/// The ignored files and folders that are lost with this worktree. Git names a folder that is
/// ignored as a whole only once.
fn lost(repo: &Repo, path: &Path, config: &Config) -> Result<Vec<String>, String> {
    let list = ["--no-optional-locks", "status", "--porcelain", "-z"];
    let list = [&list[..], &["--ignored=matching"]].concat();
    let list = repo.output(&list)?;
    let entries = list.split('\0').filter_map(|e| e.strip_prefix("!! "));
    let main = main_worktree(repo)?;
    let mut found = Vec::new();
    for entry in entries.filter(|f| !trees::is_brought(&main, path, config, f)) {
        match is_rebuildable(entry) {
            false => found.push(entry.into()),
            true => work_in(repo, path, entry, &mut found)?,
        }
    }
    Ok(found)
}

/// Finds what no build or install makes again inside a folder of theirs: secrets, and other
/// repositories and worktrees with work in them.
fn work_in(repo: &Repo, path: &Path, entry: &str, found: &mut Vec<String>) -> Result<(), String> {
    // Packages bring keys and data for their own tests, and many files, so only the top counts.
    let is_package = scan::junk_file(entry).is_some();
    let mut open = vec![(entry.to_string(), 0)];
    while let Some((name, depth)) = open.pop() {
        let Some(folder) = name.strip_suffix('/') else {
            if (!is_package || depth < 2) && scan::risky_file(&name).is_some() {
                found.push(name);
            }
            continue;
        };
        let place = path.join(folder);
        if depth > 0 && place.join(".git").exists() && holds_work(repo, &place) {
            found.push(name);
            continue;
        }
        if is_package && depth > 2 {
            continue;
        }
        for (own, is_folder) in entries_of(&place)? {
            let end = if is_folder { "/" } else { "" };
            if own != ".git" {
                open.push((format!("{folder}/{own}{end}"), depth + 1));
            }
        }
    }
    Ok(())
}

/// Whether a repository inside a build folder has something that its remote does not have.
fn holds_work(outer: &Repo, place: &Path) -> bool {
    let repo = Repo::at(place);
    let common = |repo: &Repo| setup::common_dir(repo).ok();
    // A worktree of the outer repo: someone may work there.
    if common(&repo).is_none() || common(&repo) == common(outer) {
        return true;
    }
    let own = ["rev-list", "-n1", "HEAD", "--branches", "--not"];
    let own = repo.output(&[&own[..], &["--remotes", "--tags"]].concat());
    let changed = repo.output(&["--no-optional-locks", "status", "--porcelain"]);
    let nothing = |answer: Result<String, String>| answer.is_ok_and(|a| a.is_empty());
    !nothing(own) || !nothing(changed) || repo.has_ref("refs/stash")
}

/// The names in a folder, and which of them are folders. Links are not followed.
fn entries_of(place: &Path) -> Result<Vec<(String, bool)>, String> {
    let read = || -> std::io::Result<Vec<_>> {
        let mut all = Vec::new();
        for entry in fs::read_dir(place)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into();
            all.push((name, entry.file_type()?.is_dir()));
        }
        Ok(all)
    };
    read().map_err(|e| at(place, e))
}

/// `lost`, with every file inside the folders.
fn lost_files(repo: &Repo, path: &Path, config: &Config) -> Result<BTreeSet<String>, String> {
    let (mut open, mut files) = (lost(repo, path, config)?, BTreeSet::new());
    while let Some(name) = open.pop() {
        let Some(folder) = name.strip_suffix('/') else {
            files.insert(name);
            continue;
        };
        for (own, is_folder) in entries_of(&path.join(folder))? {
            let end = if is_folder { "/" } else { "" };
            open.push(format!("{folder}/{own}{end}"));
        }
    }
    Ok(files)
}

/// Asks a person before files are lost for good, and allows exactly the files in the question.
/// Asks nothing when these worktrees hold none.
pub(crate) fn agree_to_lose<'a>(
    repo: &Repo,
    config: &Config,
    worktrees: impl Iterator<Item = &'a PathBuf>,
    person: Person,
) -> Result<Discard, Error> {
    let mut agreed = BTreeMap::new();
    let mut text = "delete files that git cannot restore, with their worktrees".to_string();
    for path in worktrees.filter(|p| p.exists()) {
        let files = lost_files(&Repo::at(path), path, config)?;
        if files.is_empty() {
            continue;
        }
        let _ = write!(text, "\n{}", path.display());
        // Loose files first, so that a large folder does not hide them.
        let mut names: Vec<_> = files.iter().collect();
        names.sort_by_key(|f| f.matches('/').count());
        let shown = names.iter().take(SHOWN_LOST).map(|f| line(f, 200));
        let shown: Vec<_> = shown.collect();
        for name in &shown {
            let _ = write!(text, "\n  {name}");
        }
        if !shown.iter().eq(names.iter().copied()) {
            // The yes is for this text, so it has to change with the names that are not in it.
            let mut id = DefaultHasher::new();
            files.hash(&mut id);
            let (all, id) = (files.len(), id.finish());
            let _ = write!(text, "\n  {all} files in all, list {id:016x}");
        }
        agreed.insert(path.clone(), files);
    }
    if !agreed.is_empty() {
        approve::require(repo, config, &text, person)?;
    }
    Ok(Discard::Agreed(agreed))
}

/// Why removing this linked worktree would lose something.
pub(crate) fn unsafe_to_remove(
    path: &Path,
    config: &Config,
    discard: &Discard,
) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let repo = Repo::at(path);
    if let Some(what) = busy(&repo)? {
        return Err(format!("a {what} is in progress in {}", path.display()));
    }
    if !changes(&repo, false)?.files.is_empty() {
        let place = path.display();
        return Err(format!("uncommitted or untracked files in {place}"));
    }
    let mut ignored = match discard {
        Discard::Nothing => lost(&repo, path, config)?,
        Discard::Ask => Vec::new(),
        Discard::Agreed(files) => {
            let mut found = lost_files(&repo, path, config)?;
            let agreed = files.get(path);
            found.retain(|f| agreed.is_none_or(|a| !a.contains(f)));
            found.into_iter().collect()
        }
    };
    if !ignored.is_empty() {
        let more = match ignored.len().saturating_sub(SHOWN_IGNORED) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        ignored.truncate(SHOWN_IGNORED);
        let ignored: Vec<_> = ignored.iter().map(|f| line(f, 200)).collect();
        return Err(format!(
            "{} has ignored files that git cannot restore: {}{more}. Save them, or pass --discard-ignored",
            path.display(),
            ignored.join(", ")
        ));
    }
    // `git status` does not show edits to files marked skip-worktree or assume-unchanged.
    let marked = repo.output(&["ls-files", "-v", "-z"])?;
    let hidden = marked
        .split('\0')
        .filter_map(|line| line.split_once(' '))
        .find(|(mark, file)| {
            (*mark == "S" || mark.starts_with(|c: char| c.is_ascii_lowercase()))
                && path.join(file).exists()
        });
    match hidden {
        Some((_, file)) => Err(format!(
            "{file} is hidden from git status, check it by hand"
        )),
        None => Ok(()),
    }
}

// Start

#[derive(Debug, Default)]
pub struct StartOptions {
    pub issue: Option<String>,
    /// `Some(None)` picks the folder: next to the main worktree.
    pub worktree: Option<Option<PathBuf>>,
    /// Take uncommitted changes along to the new branch.
    pub carry: bool,
    pub offline: bool,
}

pub struct Started {
    pub branch: String,
    pub base: String,
    pub hash: String,
    pub worktree: Option<PathBuf>,
    /// What else was set up in the new worktree, or why not.
    pub notes: Vec<String>,
}

/// Gives a new worktree what git does not: the ignored files the config names, and the agent
/// hooks the other folders have.
pub(crate) fn equip(repo: &Repo, config: &Config, path: &Path) -> Vec<String> {
    let from = [main_worktree(repo).ok(), repo.root().ok()];
    let from: Vec<_> = from.into_iter().flatten().collect();
    let mut notes = match from.first() {
        Some(main) => trees::bring(main, path, config),
        None => Vec::new(),
    };
    match setup::follow(&from, &Repo::at(path)) {
        Ok(names) if names.is_empty() => {}
        Ok(names) => notes.push(format!("agent hooks installed there: {}", names.join(" "))),
        Err(e) => {
            let why = format!("agent hooks are missing there, agents run unchecked: {e}");
            notes.push(why);
        }
    }
    let steps = setup::trust_steps(path);
    if !steps.is_empty() {
        notes.push(format!("{}. The hook is off until then", steps.join("; ")));
    }
    notes
}

/// `git switch`, but an ignored file is not replaced by one that the other branch tracks.
pub(crate) fn switch(repo: &Repo, to: &[&str]) -> Result<(), String> {
    let args = [&["switch", "--quiet", "--no-overwrite-ignore"], to].concat();
    let done = repo.output(&args).map(|_| ());
    done.map_err(|e| {
        // Git puts each file in a line of its own, in every language.
        let files: Vec<_> = e.lines().filter_map(|l| l.strip_prefix('\t')).collect();
        if files.is_empty() {
            return e;
        }
        let files = files.join(", ");
        format!("the switch would overwrite these files here: {files}. Move or commit them, then repeat this")
    })
}

pub fn start(
    repo: &Repo,
    config: &Config,
    name: &str,
    options: &StartOptions,
) -> Result<Started, Error> {
    let branch = new_name(config, name, options.issue.as_deref())?;
    if options.worktree.is_none() {
        refuse_busy(repo)?;
        if !options.carry && !changes(repo, false)?.files.is_empty() {
            let why = "uncommitted changes would move to the new branch. Leave them here with --worktree, or take them along with --carry";
            return Err(Error::Other(why.into()));
        }
    }
    let base = Base::fetch(repo, config, options.offline)?;
    let local = format!("refs/heads/{branch}");
    let on_remote = base.remote.as_ref();
    let on_remote = on_remote.is_some_and(|r| repo.has_ref(&format!("refs/remotes/{r}/{branch}")));
    if on_remote || repo.has_ref(&local) {
        let open = find_worktree(repo, &branch)?.map(|w| w.path);
        let next = match open {
            Some(path) => format!("It is open in {}", path.display()),
            None => format!("Pick another name, or continue it: git switch {branch}"),
        };
        return Err(Error::Other(format!(
            "branch {branch} exists already. {next}"
        )));
    }
    let at = commit_of(repo, &base.full_ref())?;
    let before = match current_branch(repo)? {
        name if name.is_empty() => repo.head(),
        name => name,
    };
    let worktree = match &options.worktree {
        None => {
            switch(repo, &["--no-track", "-c", &branch, &at])?;
            None
        }
        Some(path) => Some(add_worktree(repo, &branch, &at, path.as_deref())?),
    };
    let action = Action::Start {
        branch: branch.clone(),
        at: at.clone(),
        before: worktree.is_none().then_some(before),
    };
    let home = worktree.as_ref().map_or(repo.clone(), Repo::at);
    undo::remember(&home, &action)?;
    let notes = worktree.as_ref().map(|path| equip(repo, config, path));
    Ok(Started {
        branch,
        base: base.name(),
        hash: short(&at).into(),
        worktree,
        notes: notes.unwrap_or_default(),
    })
}

fn add_worktree(
    repo: &Repo,
    branch: &str,
    at: &str,
    path: Option<&Path>,
) -> Result<PathBuf, String> {
    let chosen = path.map_or_else(|| default_folder(repo, branch), |p| Ok(p.to_path_buf()))?;
    if path.is_none() {
        claim(&chosen).map_err(|e| {
            format!("{e}. Another agent may be creating it. If none is, remove that empty folder")
        })?;
    }
    // Creating a branch is atomic too, so exactly one of two equal calls wins.
    let made = retry_locked(|| repo.output(&["branch", "--no-track", branch, at]));
    if let Err(e) = made {
        let _ = path.is_none().then(|| fs::remove_dir(&chosen));
        return Err(e);
    }
    place_worktree(repo, branch, &chosen).or_else(|e| {
        // A failing checkout hook leaves the folder. The branch is ours, so it is too.
        let made = find_worktree(repo, branch)?.map(|w| w.path);
        if let Some(path) = &made {
            remove_worktree(repo, path).map_err(|why| {
                format!(
                    "{e}\n{branch} and {} stay, look at them first: {why}",
                    path.display()
                )
            })?;
        } else if path.is_none() {
            let _ = fs::remove_dir(&chosen);
        }
        delete_branch(repo, branch, at)?;
        Err(e)
    })
}

/// Where a worktree goes by default: next to the main one.
pub(crate) fn default_folder(repo: &Repo, branch: &str) -> Result<PathBuf, String> {
    let main = main_worktree(repo)?;
    let name = main.file_name().unwrap_or_default().to_string_lossy();
    let folder = format!("{}-worktrees", name.trim_end_matches(".git"));
    Ok(main.with_file_name(folder).join(branch.replace('/', "-")))
}

/// Creates the empty folder. That is atomic, so only one agent goes on to fill it.
pub(crate) fn claim(path: &Path) -> Result<(), String> {
    loop {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| at(parent, e))?;
        }
        match fs::create_dir(path) {
            // Another agent removed the shared parent with its last worktree. Again.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            done => return done.map_err(|e| at(path, e)),
        }
    }
}

/// Checks out an existing branch in this folder.
pub(crate) fn place_worktree(repo: &Repo, branch: &str, path: &Path) -> Result<PathBuf, String> {
    let text = path.to_str().ok_or("the folder name is not UTF-8")?;
    let add = ["worktree", "add", "--quiet", "--", text, branch];
    retry_locked(|| repo.output(&add))?;
    let made = find_worktree(repo, branch)?.map(|w| w.path);
    made.ok_or("git made no worktree".into())
}

// Sync

pub struct Synced {
    pub base: String,
    pub branch: String,
    /// How many commits came in.
    pub commits: usize,
}

pub(crate) fn count(repo: &Repo, from: &str, to: &str) -> Result<usize, String> {
    let n = repo.output(&["rev-list", "--count", &format!("{from}..{to}")])?;
    n.parse().map_err(|_| format!("git counted {n:?} commits"))
}

pub fn sync(repo: &Repo, config: &Config, offline: bool) -> Result<Synced, Error> {
    let branch = current_branch(repo)?;
    if branch.is_empty() {
        let why = "HEAD is detached. Switch to a branch first: git switch <branch>";
        return Err(Error::Other(why.into()));
    }
    refuse_busy(repo)?;
    if !changes(repo, true)?.files.is_empty() {
        let why = "there are uncommitted changes. Commit them first, then sync";
        return Err(Error::Other(why.into()));
    }
    let stacks = Stacks::load(repo)?;
    if stacks.contains(&branch) && stacks.whole(&branch)?.len() > 1 {
        let why = "is part of a stack, and a merge here would not reach the other branches. Update all of it: cz-rs stack restack --latest\nAdd --merge to replace no commits";
        return Err(Error::Other(format!("{branch} {why}")));
    }
    let base = Base::fetch(repo, config, offline)?;
    let from = base.full_ref();
    let before = repo.head();
    let commits = count(repo, "HEAD", &from)?;
    let done = Synced {
        base: base.name(),
        branch: branch.clone(),
        commits,
    };
    if commits == 0 {
        return Ok(done);
    }
    let mode = if branch == base.branch {
        let own = count(repo, &from, "HEAD")?;
        if own > 0 {
            return Err(Error::Other(format!(
                "{branch} has {own} commits that {} does not have. Move them to a branch: git switch -c feat/<name>",
                base.name()
            )));
        }
        "--ff-only"
    } else {
        "--ff"
    };
    undo::forget(repo)?;
    if let Err(e) = repo.output(&["merge", "--quiet", "--no-edit", mode, &from]) {
        let conflicts = ["diff", "--name-only", "--diff-filter=U"];
        let files = repo.output(&conflicts)?;
        if files.is_empty() && busy(repo)?.is_none() {
            return Err(Error::Other(e));
        }
        let files = match files.is_empty() {
            true => e,
            false => format!(
                "conflicts in: {}",
                files.lines().collect::<Vec<_>>().join(" ")
            ),
        };
        return Err(Error::Other(format!(
            "{files}\nResolve them, `git add` them, then run: git commit --no-edit\nOr go back: git merge --abort"
        )));
    }
    let after = repo.head();
    undo::remember(
        repo,
        &Action::Sync {
            branch,
            before,
            after,
        },
    )?;
    Ok(done)
}

// Finish

#[derive(Clone, Debug, Default)]
pub struct FinishOptions {
    pub branches: Vec<String>,
    pub all: bool,
    pub dry_run: bool,
    pub discard: Discard,
    /// Also branches without commits of their own.
    pub unused: bool,
    pub offline: bool,
}

pub struct Outcome {
    pub branch: String,
    /// What was removed, or why the branch is kept.
    pub result: Result<Finished, String>,
}

pub struct Finished {
    pub tip: String,
    /// It is checked out in the main worktree, which stays.
    pub main: bool,
    pub worktree: Option<PathBuf>,
    /// The commit in the base that has all of its changes. `None` when it has no commits.
    pub merged_in: Option<String>,
    /// For a worktree without a branch: a branch that has its commit.
    pub kept_on: Option<String>,
}

impl Finished {
    /// The commands that bring it back.
    pub fn restore(&self, branch: &str) -> String {
        if let (Some(_), Some(path)) = (&self.kept_on, &self.worktree) {
            let tip = short(&self.tip);
            return format!("git worktree add --detach '{}' {tip}", path.display());
        }
        let mut commands = format!("git branch {branch} {}", short(&self.tip));
        if let Some(path) = &self.worktree {
            commands += &format!(" && git worktree add '{}' {branch}", path.display());
        }
        commands
    }
}

pub struct FinishReport {
    pub base: String,
    pub outcomes: Vec<Outcome>,
    /// Where to go when the caller's own worktree was removed.
    pub go_to: Option<PathBuf>,
}

pub(crate) enum Merge {
    /// The commit in the base that proves it.
    Into(String),
    /// It never had a commit of its own.
    Unused,
    /// Not proven, and why.
    No(String),
}

pub(crate) fn is_trunk(base: Option<&Base>, branch: &str) -> bool {
    TRUNKS.contains(&branch) || base.is_some_and(|b| b.branch == branch)
}

/// Whether the base has everything of a branch. Only a proof counts as merged.
pub(crate) fn merge_state(
    repo: &Repo,
    base: &Base,
    branch: &str,
    tip: &str,
) -> Result<Merge, String> {
    let base_ref = base.full_ref();
    let Ok(fork) = repo.output(&["merge-base", &base_ref, tip]) else {
        return Ok(Merge::No(format!("shares no history with {}", base.name())));
    };
    if fork == tip {
        // A merge commit leaves the branch beside the first-parent line of the base.
        let line = [
            "rev-list",
            "--first-parent",
            &base_ref,
            &format!("^{tip}^@"),
        ];
        let beside = || Ok::<_, String>(!repo.output(&line)?.lines().any(|c| c == tip));
        return match has_worked(repo, branch) || beside()? {
            true => Ok(Merge::Into(tip.into())),
            false => Ok(Merge::Unused),
        };
    }
    let not_merged = || {
        let own = count(repo, &base_ref, tip).unwrap_or_default();
        format!("{own} commits are not merged into {}", base.name())
    };
    let changed = repo.output(&["diff", "--name-only", "-z", "--no-renames", &fork, tip])?;
    if changed.is_empty() {
        let why = "its commits change nothing overall, so a merge cannot be proven";
        return Ok(Merge::No(why.into()));
    }
    let paths = changed.split('\0').filter(|p| !p.is_empty()).take(100);
    let paths: Vec<_> = paths.map(|p| format!(":(top,literal){p}")).collect();
    let range = format!("{fork}..{base_ref}");
    let mut log = vec![
        "log",
        "--first-parent",
        "--format=%H %T",
        MAX_MERGES,
        &range,
        "--",
    ];
    log.extend(paths.iter().map(String::as_str));
    // Later commits in the base may change the same lines, so each state of the base is asked:
    // when merging the branch into it changes nothing, it already had all of it.
    let trial = Trial::new(repo)?;
    let mut states = None;
    for line in repo.output(&log)?.lines() {
        let (commit, tree) = line.split_once(' ').ok_or_else(not_merged)?;
        if trial.merge(commit, tip).as_deref() != Some(tree) {
            continue;
        }
        let states = match &states {
            Some(states) => states,
            None => states.insert(trial.states(&fork, tip)?),
        };
        // That compares only where the branch started and ended. A line that it changed and then
        // changed back is not in there, and an earlier merge may have brought the first change.
        if states
            .iter()
            .all(|s| trial.has_all_since(s, commit, tree, tip))
        {
            return Ok(Merge::Into(commit.into()));
        }
    }
    Ok(Merge::No(not_merged()))
}

/// Merges that touch neither the index nor any file.
struct Trial<'a> {
    repo: &'a Repo,
    /// Options for git before the command.
    options: Vec<String>,
}

impl<'a> Trial<'a> {
    fn new(repo: &'a Repo) -> Result<Self, String> {
        // `commit-tree` needs a name, and nobody ever sees these commits.
        let mut options = vec![
            "user.name=cz-rs".into(),
            "user.email=cz-rs@localhost".into(),
        ];
        // A merge driver may throw away one side. When all of them fail, so does the merge, and
        // the branch counts as not merged.
        let drivers = [
            "config",
            "--name-only",
            "--get-regexp",
            r"^merge\..*\.driver$",
        ];
        let drivers = repo.output(&drivers).unwrap_or_default();
        options.extend(drivers.lines().map(|key| format!("{key}=false")));
        let options = options.into_iter().flat_map(|o| ["-c".into(), o]).collect();
        Ok(Self { repo, options })
    }

    fn git(&self, args: &[&str]) -> Option<String> {
        let options = self.options.iter().map(String::as_str);
        let args: Vec<_> = options.chain(args.iter().copied()).collect();
        self.repo.output(&args).ok()
    }

    /// The tree of this merge, or `None` when it has conflicts.
    fn merge(&self, ours: &str, theirs: &str) -> Option<String> {
        self.git(&["merge-tree", "--write-tree", ours, theirs])
    }

    /// A commit with this content, based on another commit.
    fn commit(&self, tree: &str, parent: &str) -> Option<String> {
        self.git(&["commit-tree", tree, "-p", parent, "-m", "trial"])
    }

    /// Every state the branch had before its last one, as commits. A state from before the base
    /// was merged into the branch gets that part of the base too, so that only the branch's own
    /// work differs from `tip`.
    fn states(&self, fork: &str, tip: &str) -> Result<Vec<String>, String> {
        let own = self.repo.output(&["rev-list", tip, &format!("^{fork}")])?;
        let after = format!("{fork}..{tip}");
        let after = self.repo.output(&["rev-list", "--ancestry-path", &after])?;
        let after: BTreeSet<_> = after.lines().collect();
        let updated = |state: &str| {
            let tree = self.merge(fork, state)?;
            self.commit(&tree, fork)
        };
        let own = own.lines().filter(|c| *c != tip);
        Ok(own
            .map(|state| match after.contains(state) {
                true => state.into(),
                false => updated(state).unwrap_or(state.into()),
            })
            .collect())
    }

    /// Whether this commit of the base already has what the branch changed since `state`.
    fn has_all_since(&self, state: &str, commit: &str, tree: &str, tip: &str) -> bool {
        // Both sides get `state` as their only common ancestor.
        let side = |commit: &str| self.commit(&format!("{commit}^{{tree}}"), state);
        let sides = side(commit).zip(side(tip));
        let merged = sides.and_then(|(base, branch)| self.merge(&base, &branch));
        merged.as_deref() == Some(tree)
    }
}

pub fn finish(
    repo: &Repo,
    config: &Config,
    options: &FinishOptions,
    person: Person,
) -> Result<FinishReport, Error> {
    if options.dry_run || !matches!(options.discard, Discard::Ask) {
        return finish_now(repo, config, options);
    }
    // Looks first, so that nothing is locked or half done while a person reads.
    let look = FinishOptions {
        dry_run: true,
        ..options.clone()
    };
    let plan = finish_now(repo, config, &look)?;
    let going = plan.outcomes.iter().filter_map(|o| o.result.as_ref().ok());
    let going = going.filter_map(|f| f.worktree.as_ref());
    let agreed = FinishOptions {
        discard: agree_to_lose(repo, config, going, person)?,
        offline: true,
        ..options.clone()
    };
    finish_now(repo, config, &agreed)
}

fn finish_now(
    repo: &Repo,
    config: &Config,
    options: &FinishOptions,
) -> Result<FinishReport, Error> {
    let current = current_branch(repo)?;
    let names = match (options.all, options.branches.is_empty()) {
        (true, _) => {
            let list = ["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"];
            let list = repo.output(&list)?;
            list.lines().map(String::from).collect()
        }
        (false, false) => options.branches.clone(),
        (false, true) if current.is_empty() => {
            let why = "HEAD is detached. Name a branch, or pass --all";
            return Err(Error::Other(why.into()));
        }
        (false, true) => vec![current.clone()],
    };
    let base = Base::fetch(repo, config, options.offline)?;
    let here = repo.root().ok();
    let main = Repo::at(main_worktree(repo)?);
    let _lock = stack::lock_if_used(&main)?;
    let stacks = Stacks::load(&main)?;
    let (mut outcomes, mut go_to) = (Vec::new(), None);
    let mut record = Removals::new(repo)?;
    for mut branch in names {
        if options.all && is_trunk(Some(&base), &branch) {
            continue;
        }
        let all = worktrees(&main)?;
        let mut tree = all.iter().find(|w| w.branch.as_deref() == Some(&branch));
        if tree.is_none() && !main.has_ref(&format!("refs/heads/{branch}")) {
            let folder = repo.dir().join(&branch).canonicalize().ok();
            let is_there = |w: &&Worktree| folder.is_some() && w.path.canonicalize().ok() == folder;
            tree = all.iter().find(is_there);
            branch = match tree.map(|w| (&w.branch, &w.path)) {
                Some((Some(name), _)) => name.clone(),
                Some((None, path)) => path.display().to_string(),
                None => branch,
            };
        }
        let own = tree.is_some_and(|w| Some(&w.path) == here.as_ref());
        // Only a person who names the branch knows that nobody works there any more.
        let in_use = |found: &Finished| match (options.all, &found.worktree) {
            (false, _) => None,
            (true, _) if own || tree.is_some_and(|w| w.main) => Some("in use here".into()),
            (true, path) => path.as_deref().and_then(trees::in_use),
        };
        let result =
            judge(&main, &base, &stacks, config, &branch, tree, options).and_then(|found| {
                if let Some(why) = in_use(&found) {
                    let next = format!("Remove it anyway: cz-rs finish {branch}");
                    return Err(format!("merged, but {why}. {next}"));
                }
                if options.dry_run {
                    return Ok(found);
                }
                let own = own && !found.main;
                if own {
                    record.move_to(&main)?;
                }
                remove(&main, &base, config, &branch, &found, options, &mut record)?;
                if own {
                    go_to = Some(all[0].path.clone());
                }
                Ok(found)
            });
        outcomes.push(Outcome { branch, result });
    }
    Ok(FinishReport {
        base: base.name(),
        outcomes,
        go_to,
    })
}

pub(crate) fn judge(
    main: &Repo,
    base: &Base,
    stacks: &Stacks,
    config: &Config,
    branch: &str,
    tree: Option<&Worktree>,
    options: &FinishOptions,
) -> Result<Finished, String> {
    if let Some(tree) = tree.filter(|t| t.branch.is_none() && !t.main) {
        return judge_detached(main, config, tree, options);
    }
    let name = format!("refs/heads/{branch}");
    if !main.has_ref(&name) {
        return Err("no such branch".into());
    }
    if is_trunk(Some(base), branch) {
        return Err("this is a main branch. Name the branch to finish, or pass --all".into());
    }
    let tip = commit_of(main, &name)?;
    let state = match merge_state(main, base, branch, &tip)? {
        // It stands where its merged parent ended, so it only looks merged.
        Merge::Into(_) if stacks.is_unused(branch) => Merge::Unused,
        state => state,
    };
    let merged_in = match state {
        Merge::Into(commit) => Some(commit),
        Merge::Unused if options.unused => None,
        Merge::Unused => return Err("no commits of its own yet".into()),
        Merge::No(why) => return Err(why),
    };
    if let Some(above) = stacks.on_top(branch) {
        return Err(format!(
            "{above} is stacked on it. Go to that branch and run: cz-rs stack restack"
        ));
    }
    if let Some(tree) = tree {
        if tree.locked.is_some() {
            return Err(format!("{} is locked", tree.path.display()));
        }
        if tree.main {
            refuse_busy(main)?;
            if !changes(main, false)?.files.is_empty() {
                return Err("there are uncommitted or untracked files".into());
            }
        } else {
            unsafe_to_remove(&tree.path, config, &options.discard)?;
        }
    }
    let worktree = tree.filter(|t| !t.main).map(|t| t.path.clone());
    Ok(Finished {
        tip,
        main: tree.is_some_and(|t| t.main),
        worktree,
        merged_in,
        kept_on: None,
    })
}

/// A worktree without a branch can go when a branch has its commit.
fn judge_detached(
    main: &Repo,
    config: &Config,
    tree: &Worktree,
    options: &FinishOptions,
) -> Result<Finished, String> {
    let list = ["for-each-ref", "--count=1", "--format=%(refname:short)"];
    let list = [&list[..], &["--contains", &tree.head]].concat();
    let on = main.output(&[&list[..], &["refs/heads", "refs/remotes"]].concat())?;
    if on.is_empty() {
        return Err(format!(
            "no branch, so its commits may exist nowhere else. Name them: git branch <name> {}",
            short(&tree.head)
        ));
    }
    if tree.locked.is_some() {
        return Err(format!("{} is locked", tree.path.display()));
    }
    unsafe_to_remove(&tree.path, config, &options.discard)?;
    Ok(Finished {
        tip: tree.head.clone(),
        main: false,
        worktree: Some(tree.path.clone()),
        merged_in: None,
        kept_on: Some(on),
    })
}

pub(crate) fn remove(
    main: &Repo,
    base: &Base,
    config: &Config,
    branch: &str,
    found: &Finished,
    options: &FinishOptions,
    record: &mut Removals,
) -> Result<(), String> {
    // Without a branch there is only the worktree to remove.
    let branch = if found.kept_on.is_some() { "" } else { branch };
    let setting = |key| {
        main.output(&["config", &format!("branch.{branch}.{key}")])
            .ok()
    };
    let gone = Removed {
        branch: branch.into(),
        tip: found.tip.clone(),
        worktree: found.worktree.clone(),
        remote: setting("remote"),
        merge: setting("merge"),
        stack: setting(stack::KEY),
    };
    record.add(gone, found.main.then(|| branch.into()))?;
    let remove = || {
        if found.main {
            switch(main, &[&base.branch])?;
        }
        if let Some(path) = &found.worktree {
            remove_if_safe(main, path, &found.tip, config, options)?;
        }
        match branch {
            "" => Ok(()),
            branch => delete_branch(main, branch, &found.tip),
        }
    };
    remove().or_else(|e| {
        let is_whole = found.worktree.as_ref().is_none_or(|p| p.exists());
        let is_there = current_branch(main).is_ok_and(|b| b == branch) || !found.main;
        if is_whole && is_there {
            record.take_back()?;
        }
        Err(e)
    })
}

/// Where a worktree waits to be deleted, without the process number at the end.
fn aside_of(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.cz-rs-"))
}

/// Moves a worktree back that a killed `finish` left aside. False when there is none.
pub(crate) fn move_back(repo: &Repo, path: &Path) -> Result<bool, String> {
    let aside = aside_of(path);
    let aside = aside.to_string_lossy();
    let all = worktrees(repo)?;
    let mut left = all.iter().map(|w| w.path.to_string_lossy());
    let Some(from) = left.find(|p| p.starts_with(aside.as_ref())) else {
        return Ok(false);
    };
    let to = path.to_string_lossy();
    repo.output(&["worktree", "move", "--", &from, &to])?;
    Ok(true)
}

/// Moves the worktree away, looks at it again and deletes it. A program that writes to its path
/// meanwhile finds nothing there, so no file is deleted that nobody looked at. One that stands
/// in the folder can no longer commit.
fn remove_if_safe(
    main: &Repo,
    path: &Path,
    tip: &str,
    config: &Config,
    options: &FinishOptions,
) -> Result<(), String> {
    if !path.exists() {
        return remove_worktree(main, path);
    }
    let mut aside = aside_of(path).into_os_string();
    aside.push(std::process::id().to_string());
    let aside = PathBuf::from(aside);
    let discard = match &options.discard {
        // Nobody agreed yet.
        Discard::Ask | Discard::Nothing => Discard::Nothing,
        Discard::Agreed(files) => {
            let files = files.get(path).cloned().unwrap_or_default();
            Discard::Agreed(BTreeMap::from([(aside.clone(), files)]))
        }
    };
    let utf8 = |path: &Path| {
        path.to_str()
            .map(String::from)
            .ok_or("the folder name is not UTF-8")
    };
    let (here, there) = (utf8(path)?, utf8(&aside)?);
    // Git refuses to move a worktree that is locked or has submodules.
    let go = |from: &str, to: &str| main.output(&["worktree", "move", "--", from, to]);
    go(&here, &there)?;
    let remove = || {
        let repo = Repo::at(&aside);
        let _held =
            main.hold_head(&repo.own_file("")?, tip)
                .map_err(|e| match repo.head() == tip {
                    true => e,
                    false => "a commit arrived meanwhile. Look again".into(),
                })?;
        unsafe_to_remove(&aside, config, &discard)?;
        remove_worktree(main, &aside)
    };
    let done = remove();
    done.map_err(|e| {
        let e = e.replace(&there, &here);
        match go(&there, &here) {
            Ok(_) => e,
            Err(why) => format!("{e}. It is now in {there}, because it could not go back: {why}"),
        }
    })
}

pub(crate) fn remove_worktree(main: &Repo, path: &Path) -> Result<(), String> {
    let text = path.to_str().ok_or("the folder name is not UTF-8")?;
    let repo = Repo::at(path);
    if path.exists() {
        // Git refuses changed files, and our own agent hooks count as such.
        for (file, tracked) in changes(&repo, false)?.hooks {
            match tracked {
                true => drop(repo.output(&["checkout", "--quiet", "--", &file])?),
                false => fs::remove_file(path.join(&file)).map_err(|e| at(path, e))?,
            }
        }
    }
    if let Err(e) = main.output(&["worktree", "remove", "--", text]) {
        if !path.exists() && worktrees(main)?.iter().all(|w| w.path != path) {
            // Another call removed it at the same moment.
            return Ok(());
        }
        // It stays in use, so it gets its hooks back.
        let _ = setup::follow(&[main_worktree(main)?], &repo);
        return Err(e);
    }
    // Only succeeds when it is empty: the shared folder goes with its last worktree.
    let is_shared = |p: &&Path| p.to_string_lossy().ends_with("-worktrees");
    if let Some(folder) = path.parent().filter(is_shared) {
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

/// Deletes a branch only while it still points at `tip`.
pub(crate) fn delete_branch(main: &Repo, branch: &str, tip: &str) -> Result<(), String> {
    if commit_of(main, &format!("refs/heads/{branch}"))? != tip {
        return Err("it changed in the meantime. Look again".into());
    }
    if let Some(tree) = find_worktree(main, branch)? {
        return Err(format!("it is open in {}", tree.path.display()));
    }
    let name = format!("refs/heads/{branch}");
    if is_rebased(main, &name)? {
        return Err("a rebase of it is in progress".into());
    }
    // `git branch -D` would also delete a commit that arrived since the check above.
    let delete = ["update-ref", "--no-deref", "-d", &name, tip];
    retry_locked(|| main.output(&delete))?;
    let settings = main.output(&["config", "--local", "--name-only", "--list"])?;
    let section = format!("branch.{branch}");
    if settings
        .lines()
        .any(|key| key.starts_with(&format!("{section}.")))
    {
        stack::configure(main, &["--remove-section", &section])?;
    }
    Ok(())
}

/// Whether a worktree is rebasing this branch. Its `HEAD` is detached meanwhile.
fn is_rebased(repo: &Repo, name: &str) -> Result<bool, String> {
    let common = setup::common_dir(repo)?;
    let linked = fs::read_dir(common.join("worktrees")).into_iter().flatten();
    let mut all = linked.flatten().map(|d| d.path()).chain([common]);
    Ok(all.any(|dir| {
        ["rebase-merge", "rebase-apply"].iter().any(|kind| {
            let head = fs::read_to_string(dir.join(kind).join("head-name"));
            head.is_ok_and(|head| head.trim() == name)
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f13_a_branch_goes_only_at_the_commit_that_was_shown() {
        let dir = tempfile::TempDir::new().unwrap();
        let repo = Repo::at(dir.path());
        let git = |args: &[&str]| repo.output(args).unwrap();
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "T"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let shown = repo.head();
        git(&["commit", "-q", "--allow-empty", "-m", "two"]);
        git(&["branch", "x"]);
        git(&["config", "branch.x.cz-stack", "a main"]);
        assert!(delete_branch(&repo, "x", &shown).is_err());
        assert!(
            delete_branch(&repo, "main", &repo.head()).is_err(),
            "in use"
        );
        assert!(repo.has_ref("refs/heads/x"));
        delete_branch(&repo, "x", &repo.head()).unwrap();
        assert!(!repo.has_ref("refs/heads/x"));
        assert!(repo.output(&["config", "branch.x.cz-stack"]).is_err());
    }

    #[test]
    fn f12_only_what_a_build_makes_is_rebuildable() {
        for name in [
            "target/",
            "a/node_modules/",
            "target/x.json",
            "dist/",
            "x/__pycache__/",
            "a.pyc",
        ] {
            assert!(is_rebuildable(name), "{name}");
        }
        for name in [
            ".env",
            "build/.env",
            "app.db",
            "data/",
            "debug.log",
            "a.orig",
            "dist",
        ] {
            assert!(!is_rebuildable(name), "{name}");
        }
    }
}
