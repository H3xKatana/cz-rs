//! Reverses the last action. The record is kept per worktree, so agents in other worktrees
//! never undo each other's work.

use crate::{
    flow::{
        self, current_branch, delete_branch, refuse_busy, remove_worktree, short, unsafe_to_remove,
        Discard,
    },
    git::at,
    setup,
    stack::{self, Stacks},
    Config, Error, Repo,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize, Deserialize)]
pub enum Action {
    Commit {
        branch: String,
        /// Empty for the first commit of a repository.
        before: String,
        after: String,
    },
    Start {
        branch: String,
        at: String,
        /// The branch or commit to go back to. `None` when the branch has its own worktree.
        before: Option<String>,
    },
    Sync {
        branch: String,
        before: String,
        after: String,
    },
    Finish {
        removed: Vec<Removed>,
        /// The branch the main worktree was on.
        left: Option<String>,
    },
}

/// A removed branch, with all it takes to bring it back.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Removed {
    /// Empty for a worktree without a branch.
    pub branch: String,
    pub tip: String,
    pub worktree: Option<PathBuf>,
    pub remote: Option<String>,
    pub merge: Option<String>,
    /// Its place in a stack.
    #[serde(default)]
    pub stack: Option<String>,
}

fn path(repo: &Repo) -> Result<PathBuf, String> {
    repo.git_path("CZ_LAST_ACTION")
}

pub(crate) fn remember(repo: &Repo, action: &Action) -> Result<(), String> {
    let path = path(repo)?;
    let json = serde_json::to_string(action).map_err(|e| e.to_string())?;
    setup::write(&path, Some(&json)).map_err(|e| at(&path, e))
}

/// The branches that one command removes. Each is written down before it goes, so that `undo`
/// also works after the command was killed.
pub(crate) struct Removals {
    home: Repo,
    /// The record that this one replaces.
    before: Option<String>,
    removed: Vec<Removed>,
    left: Option<String>,
}

impl Removals {
    pub(crate) fn new(home: &Repo) -> Result<Self, String> {
        Ok(Self {
            home: home.clone(),
            before: fs::read_to_string(path(home)?).ok(),
            removed: Vec::new(),
            left: None,
        })
    }

    /// Continues in another worktree, because this one goes too.
    pub(crate) fn move_to(&mut self, home: &Repo) -> Result<(), String> {
        let removed = std::mem::take(&mut self.removed);
        let left = self.left.take();
        *self = Self {
            removed,
            left,
            ..Self::new(home)?
        };
        Ok(())
    }

    /// `left` is the branch that the main worktree leaves for this.
    pub(crate) fn add(&mut self, gone: Removed, left: Option<String>) -> Result<(), String> {
        self.removed.push(gone);
        self.left = left.or(self.left.take());
        self.save()
    }

    /// The last one stays after all.
    pub(crate) fn take_back(&mut self) -> Result<(), String> {
        let stays = self.removed.pop().map(|r| r.branch);
        self.left = self.left.take().filter(|l| Some(l) != stays.as_ref());
        if !self.removed.is_empty() {
            return self.save();
        }
        let path = path(&self.home)?;
        match (&self.before, path.exists()) {
            (None, false) => Ok(()),
            (before, _) => setup::write(&path, before.as_deref()).map_err(|e| at(&path, e)),
        }
    }

    fn save(&self) -> Result<(), String> {
        let (removed, left) = (self.removed.clone(), self.left.clone());
        remember(&self.home, &Action::Finish { removed, left })
    }
}

pub(crate) fn remember_commit(repo: &Repo, before: &str) -> Result<(), String> {
    let action = Action::Commit {
        branch: current_branch(repo)?,
        before: before.into(),
        after: repo.head(),
    };
    remember(repo, &action)
}

pub(crate) fn forget(repo: &Repo) -> Result<(), String> {
    let _ = fs::remove_file(path(repo)?);
    Ok(())
}

/// Undoes the last action and says what is different now.
pub fn undo(repo: &Repo, config: &Config) -> Result<String, Error> {
    refuse_busy(repo)?;
    let action = fs::read_to_string(path(repo)?).ok();
    let action = action.and_then(|text| serde_json::from_str(&text).ok());
    let action = action.ok_or_else(|| "nothing to undo in this worktree".to_string())?;
    let (done, home) = match action {
        Action::Commit {
            branch,
            before,
            after,
        } => {
            let done = undo_commit(repo, &branch, &before, &after)?;
            (done + &restack_hint(repo, &branch)?, None)
        }
        Action::Start { branch, at, before } => undo_start(repo, config, &branch, &at, before)?,
        Action::Sync {
            branch,
            before,
            after,
        } => {
            let done = undo_sync(repo, &branch, &before, &after)?;
            (done + &restack_hint(repo, &branch)?, None)
        }
        Action::Finish { removed, left } => (undo_finish(repo, &removed, left)?, None),
    };
    // A removed worktree took its record with it.
    if home.is_none() {
        forget(repo)?;
    }
    Ok(done)
}

fn expect(repo: &Repo, branch: &str, commit: &str) -> Result<(), String> {
    if current_branch(repo)? != branch || repo.head() != commit {
        let next = match stack::has_restacked(repo) {
            true => ". If that was a restack, go back with: cz-rs stack undo",
            false => "",
        };
        return Err(format!(
            "something came after the last action, so undo could lose it{next}"
        ));
    }
    Ok(())
}

/// The next step when other branches still contain what was undone.
fn restack_hint(repo: &Repo, branch: &str) -> Result<String, Error> {
    let above = Stacks::load(repo)?.on_top(branch);
    Ok(above.map_or(String::new(), |above| {
        format!("\n{above} still has it. Next: cz-rs stack restack")
    }))
}

fn undo_commit(repo: &Repo, branch: &str, before: &str, after: &str) -> Result<String, String> {
    expect(repo, branch, after)?;
    let unpublished = repo.output(&["rev-list", "-n1", after, "--not", "--remotes"])?;
    if unpublished.is_empty() {
        return Err(format!(
            "the commit is published. Add one that reverses it: git revert {}",
            short(after)
        ));
    }
    if repo.has_ref(&format!("{after}^2")) {
        return Err("the commit is a merge, and undo would lose its second parent".into());
    }
    // Moves the branch only if it is still at `after`. Index and files are not touched.
    let update = ["update-ref", "-m", "cz-rs undo", "HEAD", before, after];
    match before {
        "" => repo.output(&["update-ref", "-d", "HEAD", after])?,
        _ => repo.output(&update)?,
    };
    Ok(format!(
        "commit {} undone, its changes are staged",
        short(after)
    ))
}

fn undo_start(
    repo: &Repo,
    config: &Config,
    branch: &str,
    at: &str,
    before: Option<String>,
) -> Result<(String, Option<PathBuf>), Error> {
    expect(repo, branch, at)?;
    let _lock = stack::lock_if_used(repo)?;
    if let Some(above) = Stacks::load(repo)?.on_top(branch) {
        let why = format!("{above} is stacked on {branch}, so it stays");
        return Err(Error::Other(why));
    }
    let main_path = flow::main_worktree(repo)?;
    let main = Repo::at(&main_path);
    let Some(before) = before else {
        let path = repo.root()?;
        unsafe_to_remove(&path, config, &Discard::Nothing)
            .map_err(|e| e.replace(", or pass --discard-ignored", ""))?;
        remove_worktree(&main, &path)?;
        delete_branch(&main, branch, at)?;
        let done = format!(
            "removed {branch} and {}. Next: cd {}",
            path.display(),
            main_path.display()
        );
        return Ok((done, Some(main_path)));
    };
    match repo.has_ref(&format!("refs/heads/{before}")) {
        true => flow::switch(repo, &[&before])?,
        false => flow::switch(repo, &["--detach", &before])?,
    };
    delete_branch(repo, branch, at)?;
    Ok((format!("removed {branch}, back on {before}"), None))
}

fn undo_sync(repo: &Repo, branch: &str, before: &str, after: &str) -> Result<String, String> {
    expect(repo, branch, after)?;
    let own = format!("refs/remotes/*/{branch}");
    let published = ["for-each-ref", "--contains", after, "--format=x", &own];
    if !repo.output(&published)?.is_empty() {
        return Err(format!("the merge is already pushed to {branch}"));
    }
    // Unlike --hard, --keep refuses when it would overwrite an uncommitted change.
    repo.output(&["reset", "--quiet", "--keep", before])?;
    Ok(format!("{branch} is back at {}", short(before)))
}

/// Checks out a branch, or a commit without one, and puts the folder in its place when it is
/// whole. What a killed undo left behind has another name, so it is not taken for the worktree.
fn open_again(repo: &Repo, path: &Path, what: &str) -> Result<(), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let new = path.with_file_name(format!(".{name}.undo-cz-rs-"));
    let new = new.to_str().ok_or("the folder name is not UTF-8")?;
    let to = path.to_str().ok_or("the folder name is not UTF-8")?;
    for half in flow::worktrees(repo)? {
        let (path, half) = (&half.path, half.path.to_string_lossy());
        if half.starts_with(new) {
            match fs::remove_dir_all(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(at(path, e)),
                _ => {}
            }
            // Twice, because git locks a worktree until it is whole.
            repo.output(&["worktree", "remove", "--force", "--force", "--", &half])?;
        }
    }
    let new = format!("{new}{}", std::process::id());
    let mut add = vec!["worktree", "add", "--quiet"];
    if !repo.has_ref(&format!("refs/heads/{what}")) {
        add.push("--detach");
    }
    add.extend(["--", &new, what]);
    let made = repo.output(&add);
    if Path::new(&new).exists() {
        repo.output(&["worktree", "move", "--", &new, to])?;
    }
    // A checkout hook may fail after all files are there.
    made.map(|_| ())
}

fn undo_finish(repo: &Repo, removed: &[Removed], left: Option<String>) -> Result<String, String> {
    for old in removed {
        if old.branch.is_empty() {
            if let Some(path) = old.worktree.as_ref().filter(|p| !p.exists()) {
                if flow::move_back(repo, path)? {
                    continue;
                }
                open_again(repo, path, &old.tip)?;
            }
            continue;
        }
        let name = format!("refs/heads/{}", old.branch);
        match repo.output(&["rev-parse", "--verify", "--quiet", &name]) {
            // An interrupted undo already brought it back.
            Ok(tip) if tip == old.tip => {}
            Ok(_) => return Err(format!("there is a new branch {} now", old.branch)),
            Err(_) => {
                repo.output(&["branch", "--no-track", &old.branch, &old.tip])?;
            }
        }
        for (key, value) in [("remote", &old.remote), ("merge", &old.merge)] {
            if let Some(value) = value {
                repo.output(&["config", &format!("branch.{}.{key}", old.branch), value])?;
            }
        }
        if old.stack.is_some() {
            stack::write_record(repo, &old.branch, old.stack.as_deref())?;
        }
        if let Some(path) = old.worktree.as_ref().filter(|p| !p.exists()) {
            if flow::move_back(repo, path)? {
                continue;
            }
            open_again(repo, path, &old.branch)?;
        }
    }
    if let Some(branch) = left {
        let main = Repo::at(flow::main_worktree(repo)?);
        flow::switch(&main, &[&branch])?;
    }
    let name = |r: &Removed| match (r.branch.as_str(), &r.worktree) {
        ("", Some(path)) => path.display().to_string(),
        (branch, _) => branch.into(),
    };
    let names: Vec<_> = removed.iter().map(name).collect();
    Ok(format!("restored {}", names.join(" ")))
}
