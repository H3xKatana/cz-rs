//! Hooks in the user's own agent settings, which apply to every repo of this user.
//! Nothing here runs without `setup --global`.

use crate::{
    git::at,
    setup::{self, Agent, Source},
    Error, Repo,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The files to write, or to delete when the content is `None`.
pub type Changes = Vec<(PathBuf, Option<String>)>;

/// The agents installed on this machine.
pub fn detect() -> Vec<Agent> {
    let agents = Agent::ALL.into_iter();
    agents.filter(|a| setup::on_path(a.name())).collect()
}

/// What undo does not remove.
#[derive(Default)]
pub struct Left {
    /// Our plugins that were edited.
    pub edited: Vec<PathBuf>,
    /// Settings that still run our hook, which the user has to take out.
    pub by_hand: Vec<PathBuf>,
}

/// What `apply` would change, and what undo leaves.
pub fn plan(agents: &[Agent], undo: bool) -> Result<(Changes, Left), Error> {
    if !undo && !setup::on_path("cz-rs") {
        return Err(Error::Other(setup::not_on_path()));
    }
    let (mut changes, mut left) = (Vec::new(), Left::default());
    for agent in agents {
        let path = agent.user_file().ok_or("HOME is not set".to_string())?;
        changes.extend(agent.plan(&path, Source::User, Path::new(""), undo)?);
        if undo {
            let stays = |p: &PathBuf| changes.iter().all(|(c, _)| c != p);
            left.edited
                .extend(agent.left(&path).into_iter().filter(stays));
            left.by_hand.extend(agent.stays(&path).filter(stays));
        }
    }
    Ok((changes, left))
}

/// Writes every change, or none: an error puts back what was already written.
pub fn apply(changes: &Changes) -> Result<(), Error> {
    let before: Result<Vec<_>, _> = changes.iter().map(|(path, _)| setup::read(path)).collect();
    let before = before?;
    for (done, (path, content)) in changes.iter().enumerate() {
        let Err(error) = setup::write(path, content.as_deref()) else {
            continue;
        };
        let mut why = at(path, error);
        for ((path, _), old) in changes.iter().zip(&before).take(done + 1) {
            let same = setup::read(path).is_ok_and(|now| now == *old);
            if let (false, Err(e)) = (same, setup::write(path, old.as_deref())) {
                why += &format!("\n{} could not be put back: {e}", path.display());
            }
        }
        return Err(Error::Other(why));
    }
    Ok(())
}

pub fn is_installed() -> bool {
    let files = Agent::ALL.iter().filter_map(|a| a.user_file());
    files.into_iter().any(|path| setup::is_ours(&path))
}

/// Whether only the user's own setup applies here. Such a repo never chose our message format.
pub(crate) fn applies_alone(repo: &Repo) -> bool {
    // First, because it starts no git process.
    if !is_installed() {
        return false;
    }
    let Ok(root) = repo.root() else {
        return false;
    };
    !root.join("cz.toml").exists()
        && !repo.has_ref("HEAD:cz.toml")
        && !Agent::ALL.iter().any(|a| setup::is_ours(&a.file(&root)))
        && !setup::GIT_HOOKS.iter().any(|(name, call)| {
            let hook = setup::plan_git_hook(repo, name, call, false);
            matches!(hook, Ok((None, None)))
        })
}

/// Whether Codex also runs our hook from the user's settings for this command. It runs only once
/// the user trusted it, and Codex keeps that in `config.toml`.
pub(crate) fn answers_for_codex() -> bool {
    codex_trust().unwrap_or(false)
}

fn codex_trust() -> Option<bool> {
    let path = Agent::Codex.user_file()?;
    let hooks: Value = serde_json::from_str(&setup::read(&path).ok()??).ok()?;
    let groups = hooks["hooks"]["PreToolUse"].as_array()?;
    let (group, handler) = groups.iter().enumerate().find_map(|(at, group)| {
        let mut handlers = group["hooks"].as_array()?.iter();
        let found = handlers.position(|h| h["command"] == setup::GLOBAL_COMMAND)?;
        Some((at, found))
    })?;
    let config = setup::read(&path.with_file_name("config.toml")).ok()??;
    let config: toml::Table = config.parse().ok()?;
    let states = config.get("hooks")?.get("state")?;
    let real = path.canonicalize().ok()?;
    let state = [path, real].iter().find_map(|path| {
        let key = format!("{}:pre_tool_use:{group}:{handler}", path.display());
        states.get(key)
    })?;
    let off = state.get("enabled").and_then(toml::Value::as_bool) == Some(false);
    Some(!off && state.get("trusted_hash").is_some())
}
