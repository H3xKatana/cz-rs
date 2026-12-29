//! All worktrees of a repository: what each one holds, opening one, and cleaning up old ones.

use crate::{
    approve::Person,
    flow::{self, Base, Discard, FinishOptions, Merge, Worktree},
    git::at,
    stack::{self, Stacks},
    undo::Removals,
    Config, Error, Repo,
};
use serde::Serialize;
use std::{
    fs,
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Git locks a worktree with this reason while it is still writing the files.
const BEING_MADE: &str = "initializing";
const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The base, or another long-lived branch.
    Base,
    Merged,
    /// No commits of its own yet.
    Unused,
    Unmerged,
    Detached,
    /// There is no base to compare with.
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct Tree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: String,
    pub state: State,
    /// Files with uncommitted changes. `None` when the folder is missing.
    pub changed: Option<usize>,
    /// The merge, rebase or other operation in progress.
    pub operation: Option<&'static str>,
    /// Commits the base does not have, and commits of the base it does not have.
    pub ahead: Option<usize>,
    pub behind: Option<usize>,
    /// Unix time of the last commit, switch or edit of a changed file.
    pub last_activity: Option<u64>,
    /// The reason given for the lock, which may be empty.
    pub locked: Option<String>,
    pub missing: bool,
    /// The main checkout, which is never removed.
    pub main: bool,
    /// The one this runs in.
    pub here: bool,
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn changed_at(path: &Path) -> Option<u64> {
    let time = fs::symlink_metadata(path).ok()?.modified().ok()?;
    time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

fn last_activity(path: &Path, files: &[String]) -> Option<u64> {
    let repo = Repo::at(path);
    let own = ["logs/HEAD", "HEAD"].map(|name| repo.git_path(name).ok());
    let own = own.into_iter().flatten().filter_map(|p| changed_at(&p));
    let edited = files.iter().take(1000);
    own.chain(edited.filter_map(|f| changed_at(&path.join(f))))
        .max()
}

/// Why an agent may still be working in this worktree.
pub(crate) fn in_use(path: &Path) -> Option<String> {
    if let Some(id) = process_in(path) {
        return Some(format!("process {id} is running there"));
    }
    let idle = now().saturating_sub(last_activity(path, &[])?);
    (idle < DAY).then(|| format!("used {}", ago(idle)))
}

/// A process whose working folder is inside. The system shows only processes of the same user.
#[cfg(target_os = "linux")]
fn process_in(path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    let mut all = fs::read_dir("/proc").ok()?.flatten();
    let found = all.find(|process| {
        let dir = fs::read_link(process.path().join("cwd"));
        dir.is_ok_and(|dir| dir.starts_with(&path))
    })?;
    Some(found.file_name().to_string_lossy().into())
}

/// Not known without another program.
#[cfg(not(target_os = "linux"))]
fn process_in(_: &Path) -> Option<String> {
    None
}

/// Every worktree, the main checkout first. Compares with the base as it was last fetched.
pub fn list(repo: &Repo, config: &Config) -> Result<Vec<Tree>, Error> {
    let base = Base::fetch(repo, config, true).ok();
    let here = repo.root().ok();
    let all = flow::worktrees(repo)?;
    let main = Repo::at(&all[0].path);
    let mut trees = Vec::new();
    for tree in all.into_iter().filter(|t| !t.bare) {
        let mut left = 5;
        loop {
            match look(&main, base.as_ref(), here.as_ref(), &tree) {
                Ok(found) => trees.push(found),
                // Another call removed it since the list was made.
                Err(_) if !tree.path.exists() => {}
                Err(_) if left > 0 => {
                    left -= 1;
                    thread::sleep(Duration::from_millis(40));
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
            break;
        }
    }
    Ok(trees)
}

/// The same facts as one JSON array.
pub fn json(trees: &[Tree]) -> String {
    let text = serde_json::json!(trees);
    text.to_string()
}

fn look(
    main: &Repo,
    base: Option<&Base>,
    here: Option<&PathBuf>,
    tree: &Worktree,
) -> Result<Tree, String> {
    let missing = !tree.path.exists();
    let repo = Repo::at(&tree.path);
    let (mut changed, mut operation, mut activity) = (None, None, None);
    // While git is still writing the files, all of them look changed.
    if !missing && tree.locked.as_deref() != Some(BEING_MADE) {
        let files = flow::changes(&repo, false)?.files;
        changed = Some(files.len());
        operation = flow::busy(&repo)?;
        activity = last_activity(&tree.path, &files);
    }
    let compare = base.filter(|_| main.has_ref(&tree.head));
    let counted = |from: &str, to: &str| flow::count(main, from, to).ok();
    let state = match (&tree.branch, compare) {
        (None, _) => State::Detached,
        (Some(branch), base) if flow::is_trunk(base, branch) => State::Base,
        (_, None) => State::Unknown,
        (Some(branch), Some(base)) => match flow::merge_state(main, base, branch, &tree.head)? {
            Merge::Into(_) => State::Merged,
            Merge::Unused => State::Unused,
            Merge::No(_) => State::Unmerged,
        },
    };
    Ok(Tree {
        ahead: compare.and_then(|b| counted(&b.full_ref(), &tree.head)),
        behind: compare.and_then(|b| counted(&tree.head, &b.full_ref())),
        here: here == Some(&tree.path),
        path: tree.path.clone(),
        branch: tree.branch.clone(),
        head: tree.head.clone(),
        state,
        changed,
        operation,
        last_activity: activity,
        locked: tree.locked.clone(),
        missing,
        main: tree.main,
    })
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "just now".into(),
        60..3_600 => format!("{} min ago", seconds / 60),
        3_600..DAY => format!("{} h ago", seconds / 3_600),
        _ => format!("{} days ago", seconds / DAY),
    }
}

impl std::fmt::Display for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        let being_made = self.locked.as_deref() == Some(BEING_MADE);
        match self.changed {
            _ if self.missing => parts.push("FOLDER MISSING".to_string()),
            _ if being_made => parts.push("being created".into()),
            Some(0) => parts.push("clean".into()),
            Some(n) => parts.push(format!("{n} changed")),
            None => {}
        }
        parts.extend(self.operation.map(|what| format!("{what} in progress")));
        for (n, what) in [(self.ahead, "ahead"), (self.behind, "behind")] {
            parts.extend(n.filter(|n| *n > 0).map(|n| format!("{n} {what}")));
        }
        let state = match self.state {
            State::Base => "base branch",
            State::Merged => "merged",
            State::Unused => "no commits yet",
            State::Unmerged => "not merged",
            State::Detached => "no branch",
            State::Unknown => "no base to compare with",
        };
        parts.push(state.into());
        let since = |t: u64| ago(now().saturating_sub(t));
        parts.extend(self.last_activity.map(since));
        match self.locked.as_deref() {
            None => {}
            Some(_) if being_made => {}
            Some("") => parts.push("locked".into()),
            Some(why) => parts.push(format!("locked ({why})")),
        }
        let mark = if self.here { "* " } else { "" };
        let name = self.branch.as_deref().unwrap_or(flow::short(&self.head));
        write!(
            f,
            "{mark}{name}: {}, {}",
            parts.join(", "),
            self.path.display()
        )
    }
}

// Open

pub struct Opened {
    pub path: PathBuf,
    /// What was set up, when the worktree is new.
    pub notes: Vec<String>,
}

/// Finds the worktree of a branch, or makes one for a branch that has none.
pub fn open(repo: &Repo, config: &Config, branch: &str) -> Result<Opened, Error> {
    let folder = flow::default_folder(repo, branch)?;
    // Turns of 100 ms to wait: for a folder nobody fills, and for git to write all files.
    let (mut empty, mut unfinished) = (50, 600);
    loop {
        if let Some(tree) = flow::find_worktree(repo, branch)? {
            let being_made = tree.locked.as_deref() == Some(BEING_MADE);
            if tree.path.exists() && !being_made {
                let (path, notes) = (tree.path, Vec::new());
                return Ok(Opened { path, notes });
            }
            let place = tree.path.display();
            if being_made && unfinished == 0 {
                return Err(Error::Other(format!("{place} was not finished. If nothing is creating it, finish it: git worktree unlock '{place}' && git -C '{place}' restore --source=HEAD --staged --worktree :/")));
            }
            if being_made {
                unfinished -= 1;
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            if tree.locked.is_some() {
                return Err(Error::Other(format!("{place} is locked and not there now")));
            }
            // Only git's record of the deleted folder is left.
            flow::remove_worktree(&Repo::at(flow::main_worktree(repo)?), &tree.path)?;
        }
        ensure_branch(repo, config, branch)?;
        if folder.exists() {
            if empty > 0 {
                empty -= 1;
                thread::sleep(Duration::from_millis(100));
            } else {
                // Left by a call that was killed. This fails when there is anything in it.
                fs::remove_dir(&folder).map_err(|e| at(&folder, e))?;
            }
            continue;
        }
        match flow::claim(&folder) {
            Err(e) if empty == 0 => return Err(Error::Other(e)),
            // Another agent was faster.
            Err(_) => {
                empty -= 1;
                continue;
            }
            Ok(()) => {}
        }
        if flow::find_worktree(repo, branch)?.is_some() {
            // It appeared somewhere else in the meantime.
            let _ = fs::remove_dir(&folder);
            continue;
        }
        let path = flow::place_worktree(repo, branch, &folder).inspect_err(|_| {
            let _ = fs::remove_dir(&folder);
        })?;
        let notes = flow::equip(repo, config, &path);
        return Ok(Opened { path, notes });
    }
}

/// Makes sure the branch exists here. One that is only on the remote is fetched and followed.
fn ensure_branch(repo: &Repo, config: &Config, branch: &str) -> Result<(), Error> {
    let local = format!("refs/heads/{branch}");
    if repo.has_ref(&local) {
        return Ok(());
    }
    let unknown = format!("there is no branch {branch}. Start it: cz-rs start {branch} --worktree");
    let base = Base::find(repo, config)?;
    let remotes = repo.output(&["remote"])?;
    let remotes = base
        .remote
        .iter()
        .map(String::as_str)
        .chain(remotes.lines());
    for remote in remotes {
        let follow = format!("refs/remotes/{remote}/{branch}");
        let spec = format!("+{local}:{follow}");
        let fetch = ["fetch", "--quiet", "--no-tags", remote, &spec];
        // Without a connection, the last known state is still good enough to continue from.
        let _ = flow::retry_locked(|| repo.output(&fetch));
        if repo.has_ref(&follow) {
            let made = repo.output(&["branch", "--quiet", "--track", branch, &follow]);
            return match made {
                Err(e) if !repo.has_ref(&local) => Err(Error::Other(e)),
                _ => Ok(()),
            };
        }
    }
    Err(Error::Other(unknown))
}

// Files that git does not carry

/// Whether the config names this ignored file and the main checkout still has the same content.
pub(crate) fn is_brought(main: &Path, tree: &Path, config: &Config, file: &str) -> bool {
    let file = file.trim_end_matches('/');
    let named = config.trees.copy.iter().chain(&config.trees.link);
    if !named.into_iter().any(|n| n.trim_end_matches('/') == file) {
        return false;
    }
    let (source, copy) = (main.join(file), tree.join(file));
    if copy.is_symlink() {
        return fs::read_link(&copy).is_ok_and(|to| to == source);
    }
    matches!((fs::read(source), fs::read(copy)), (Ok(a), Ok(b)) if a == b)
}

/// Copies or links the ignored files that the config names. Reports how many, never what is in
/// them.
pub(crate) fn bring(main: &Path, tree: &Path, config: &Config) -> Vec<String> {
    let (mut notes, mut done) = (Vec::new(), 0);
    let copy = config.trees.copy.iter().map(|n| (n, false));
    let link = config.trees.link.iter().map(|n| (n, true));
    for (name, is_link) in copy.chain(link) {
        match bring_one(main, tree, name.trim_end_matches('/'), is_link) {
            Ok(brought) => done += usize::from(brought),
            Err(why) => notes.push(format!("{name} is not in the new worktree: {why}")),
        }
    }
    if done > 0 {
        notes.push(format!("{done} files or folders from [trees] are there"));
    }
    notes
}

fn bring_one(main: &Path, tree: &Path, name: &str, is_link: bool) -> Result<bool, String> {
    let inside = |c: Component| matches!(c, Component::Normal(_));
    if name.is_empty() || !Path::new(name).components().all(inside) {
        return Err("it must be a path inside the repository".into());
    }
    let (from, to) = (main.join(name), tree.join(name));
    if from.symlink_metadata().is_err() || to.symlink_metadata().is_ok() {
        return Ok(false);
    }
    // Git also answers no for tracked files and for paths that leave through a link.
    let is_ignored = |dir: &Path| {
        let check = ["check-ignore", "--quiet", "--", name];
        Repo::at(dir).output(&check).is_ok()
    };
    if !is_ignored(main) || !is_ignored(tree) {
        return Err("git does not ignore it, so it could be committed by accident".into());
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(|e| at(folder, e))?;
    }
    if is_link {
        symlink(&from, &to).map_err(|e| at(&to, e))?;
    } else if from.is_dir() {
        return Err("it is a folder. Name it under link instead of copy".into());
    } else {
        fs::copy(&from, &to).map_err(|e| at(&to, e))?;
    }
    Ok(true)
}

#[cfg(unix)]
fn symlink(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(windows)]
fn symlink(from: &Path, to: &Path) -> std::io::Result<()> {
    match from.is_dir() {
        true => std::os::windows::fs::symlink_dir(from, to),
        false => std::os::windows::fs::symlink_file(from, to),
    }
}

// Clean

#[derive(Clone)]
pub struct CleanOptions {
    /// Without it, only shows what would go.
    pub apply: bool,
    /// Days without activity before a worktree can go.
    pub idle_days: u64,
    pub discard: Discard,
    pub offline: bool,
}

pub struct Cleaned {
    pub name: String,
    pub path: PathBuf,
    /// Why it goes and how to get it back, or why it stays.
    pub result: Result<(String, String), String>,
}

/// Removes linked worktrees that hold nothing that would be missed.
pub fn clean(
    repo: &Repo,
    config: &Config,
    options: &CleanOptions,
    person: Person,
) -> Result<Vec<Cleaned>, Error> {
    if !options.apply || !matches!(options.discard, Discard::Ask) {
        return clean_now(repo, config, options);
    }
    let look = CleanOptions {
        apply: false,
        ..options.clone()
    };
    let plan = clean_now(repo, config, &look)?;
    let going = plan.iter().filter(|t| t.result.is_ok()).map(|t| &t.path);
    let agreed = CleanOptions {
        discard: flow::agree_to_lose(repo, config, going, person)?,
        offline: true,
        ..options.clone()
    };
    clean_now(repo, config, &agreed)
}

fn clean_now(repo: &Repo, config: &Config, options: &CleanOptions) -> Result<Vec<Cleaned>, Error> {
    let base = Base::fetch(repo, config, options.offline)?;
    let here = repo.root().ok();
    let all = flow::worktrees(repo)?;
    // Changes when another call removes the worktree or makes it anew.
    let made = |t: &Worktree| fs::metadata(t.path.join(".git"))?.modified();
    let before: Vec<_> = all.iter().map(|t| made(t).ok()).collect();
    let main = Repo::at(&all[0].path);
    let _lock = stack::lock_if_used(&main)?;
    let stacks = Stacks::load(&main)?;
    let mut report = Vec::new();
    let mut record = Removals::new(repo)?;
    for (tree, before) in all.iter().zip(before).filter(|(t, _)| !t.main) {
        let result = match here.as_ref() == Some(&tree.path) {
            true => Err("in use here".into()),
            false if before.is_none() && tree.path.exists() => {
                Err("its .git file is missing".into())
            }
            false => clean_one(&main, &base, &stacks, config, tree, options, &mut record),
        };
        if result.is_err() && made(tree).ok() != before {
            continue;
        }
        let name = tree.branch.as_deref().unwrap_or(flow::short(&tree.head));
        report.push(Cleaned {
            name: name.into(),
            path: tree.path.clone(),
            result,
        });
    }
    Ok(report)
}

fn clean_one(
    main: &Repo,
    base: &Base,
    stacks: &Stacks,
    config: &Config,
    tree: &Worktree,
    options: &CleanOptions,
    record: &mut Removals,
) -> Result<(String, String), String> {
    if let Some(id) = process_in(&tree.path) {
        return Err(format!("process {id} is running there"));
    }
    match tree.locked.as_deref() {
        Some(BEING_MADE) => return Err("being created".into()),
        Some(why) => return Err(format!("locked {why}").trim_end().into()),
        // Git knows the folder already and not yet its commit.
        None if tree.head.bytes().all(|b| b == b'0') => return Err("being created".into()),
        None => {}
    }
    let branch = tree.branch.as_deref().unwrap_or_default();
    if !tree.path.exists() && tree.branch.is_none() {
        return Err("its folder is gone. Run: git worktree prune".into());
    }
    if !tree.path.exists() {
        // The branch stays, whatever is in it.
        if options.apply {
            flow::remove_worktree(main, &tree.path)?;
        }
        let why = "its folder is gone, the branch stays".to_string();
        return Ok((why, format!("cz-rs trees open {branch}")));
    }
    let finish = FinishOptions {
        discard: options.discard.clone(),
        unused: true,
        ..FinishOptions::default()
    };
    let found = flow::judge(main, base, stacks, config, branch, Some(tree), &finish)?;
    let why = match (&found.merged_in, &found.kept_on) {
        (Some(commit), _) => format!("merged in {} {}", base.name(), flow::short(commit)),
        (_, Some(branch)) => format!("its commit is on {branch}"),
        _ => "never used".into(),
    };
    // An agent may still stand in a worktree that was merged a moment ago.
    let idle = now().saturating_sub(last_activity(&tree.path, &[]).unwrap_or_else(now));
    if idle < options.idle_days * DAY {
        let what = if found.merged_in.is_some() || found.kept_on.is_some() {
            "used"
        } else {
            "made"
        };
        return Err(format!("{why}, but {what} {}", ago(idle)));
    }
    let restore = found.restore(branch);
    if options.apply {
        flow::remove(main, base, config, branch, &found, &finish, record)?;
    }
    Ok((why, restore))
}
