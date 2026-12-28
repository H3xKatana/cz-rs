use crate::{git::at, Error, Repo};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// Git hooks, and the call each one makes.
const GIT_HOOKS: [(&str, &str); 2] = [
    ("commit-msg", "cz-rs commit-msg \"$1\""),
    ("pre-commit", "cz-rs pre-commit"),
];

fn hook_text(call: &str) -> String {
    format!("#!/bin/sh\n# installed by cz-rs\nexec {call}\n")
}
const AGENT_COMMAND: &str = "cz-rs agent-hook";

/// A file to write, or to delete when the content is `None`.
type Change = Option<(PathBuf, Option<String>)>;

#[derive(Debug, Default)]
pub struct Report {
    pub wrote: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    /// Files `undo` left in place, and why.
    pub kept: Vec<(PathBuf, &'static str)>,
    /// Hooks that aren't ours, and the line the user has to add or remove.
    pub by_hand: Vec<(PathBuf, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Opencode,
    Pi,
}

impl Agent {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Opencode, Self::Pi];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
            Self::Pi => "pi",
        }
    }

    /// The agents installed on this machine or already configured in this repo.
    pub fn detect(repo: &Repo) -> Result<Vec<Self>, Error> {
        let root = repo.root()?;
        let used = |a: &Self| on_path(a.name()) || root.join(format!(".{}", a.name())).is_dir();
        Ok(Self::ALL.into_iter().filter(used).collect())
    }

    /// The plugin file for agents that get one, instead of an entry in their settings.
    fn plugin(self, root: &Path) -> Option<PathBuf> {
        match self {
            Self::Claude | Self::Codex => None,
            Self::Opencode => Some(root.join(".opencode/plugins/cz-rs.js")),
            Self::Pi => Some(root.join(".pi/extensions/cz-rs.ts")),
        }
    }

    fn plan(self, root: &Path, undo: bool) -> Result<Change, String> {
        match self {
            Self::Claude => plan_settings(&root.join(".claude/settings.json"), undo),
            Self::Codex => plan_settings(&root.join(".codex/hooks.json"), undo),
            Self::Opencode => {
                let text = include_str!("../plugins/opencode.js");
                plan_plugin(&root.join(".opencode/plugins/cz-rs.js"), text, undo)
            }
            Self::Pi => {
                let text = include_str!("../plugins/pi.ts");
                plan_plugin(&root.join(".pi/extensions/cz-rs.ts"), text, undo)
            }
        }
    }
}

impl std::str::FromStr for Agent {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        let known = Self::ALL.map(Self::name).join(", ");
        let found = Self::ALL.into_iter().find(|a| a.name() == name);
        found.ok_or(format!("unknown agent, use one of: {known}"))
    }
}

/// Installs the git hook and the hooks of these agents, or removes them.
/// Hooks in `by_hand` still need their line added or removed.
pub fn run(repo: &Repo, agents: &[Agent], undo: bool) -> Result<Report, Error> {
    if !undo && !on_path("cz-rs") {
        let why = "cz-rs is not on your PATH, so the hooks could not run it";
        return Err(Error::Other(why.into()));
    }
    // Plan everything before writing, so a refusal leaves nothing half installed.
    let root = repo.root()?;
    let plans: Result<Vec<_>, _> = agents.iter().map(|a| a.plan(&root, undo)).collect();
    let mut plans = plans?;
    let mut report = Report::default();
    for (name, call) in GIT_HOOKS {
        let (hook, by_hand) = plan_git_hook(repo, name, call, undo)?;
        plans.push(hook);
        let line = format!("{call} || exit 1");
        report.by_hand.extend(by_hand.map(|path| (path, line)));
    }
    for (path, content) in plans.into_iter().flatten() {
        write(&path, content.as_deref()).map_err(|e| at(&path, e))?;
        match content {
            Some(_) => report.wrote.push(path),
            None => report.removed.push(path),
        }
    }
    if undo {
        for path in agents.iter().filter_map(|a| a.plugin(&root)) {
            if path.exists() {
                report.kept.push((path, "it was edited"));
            }
        }
        for (name, call) in GIT_HOOKS
            .iter()
            .filter(|_| is_linked(repo).unwrap_or(false))
        {
            let shared = common_dir(repo)?.join("hooks").join(name);
            if read(&shared)?.is_some_and(|text| text == hook_text(call)) {
                let why = "all worktrees share it, undo in the main one removes it";
                report.kept.push((shared, why));
            }
        }
    }
    Ok(report)
}

fn common_dir(repo: &Repo) -> Result<PathBuf, String> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    repo.output(&args).map(PathBuf::from)
}

fn is_linked(repo: &Repo) -> Result<bool, String> {
    let own = repo.output(&["rev-parse", "--path-format=absolute", "--git-dir"])?;
    Ok(common_dir(repo)? != Path::new(&own))
}

/// A file that is entirely ours. An edited copy is never overwritten or removed.
fn plan_plugin(path: &Path, text: &str, undo: bool) -> Result<Change, String> {
    match read(path)? {
        Some(current) if current == text => Ok(undo.then_some((path.into(), None))),
        Some(_) if undo => Ok(None),
        Some(_) => Err(at(
            path,
            "differs from the cz-rs version. Move it away and run setup again",
        )),
        None => Ok((!undo).then(|| (path.into(), Some(text.into())))),
    }
}

fn on_path(program: &str) -> bool {
    let name = format!("{program}{}", env::consts::EXE_SUFFIX);
    env::var_os("PATH").is_some_and(|p| env::split_paths(&p).any(|d| d.join(&name).is_file()))
}

/// Returns the change to make, and a hook the user has to edit instead, if any.
fn plan_git_hook(
    repo: &Repo,
    name: &str,
    call: &str,
    undo: bool,
) -> Result<(Change, Option<PathBuf>), String> {
    let common = common_dir(repo)?;
    let own = common.join("hooks").join(name);
    let redirected = repo.output(&["config", "core.hooksPath"]).is_ok();
    let active = if redirected {
        let dir = repo.git_path("hooks")?;
        // Husky 9 generates `.husky/_`; the hooks people edit are one level up.
        let dir = match dir.parent() {
            Some(parent) if dir.ends_with("_") => parent.to_path_buf(),
            _ => dir,
        };
        dir.join(name)
    } else {
        own.clone()
    };
    let current = read(&active)?;
    let calls_us = current.as_ref().is_some_and(|text| {
        text.lines()
            .any(|l| !l.trim_start().starts_with('#') && l.contains(&format!("cz-rs {name}")))
    });
    if undo {
        let ours = read(&own)?.as_ref() == Some(&hook_text(call));
        let by_hand = calls_us && !(ours && active == own);
        let bare = repo
            .output(&["config", "core.bare"])
            .is_ok_and(|b| b == "true");
        let remove = ours && (bare || !is_linked(repo)?);
        return Ok((remove.then_some((own, None)), by_hand.then_some(active)));
    }
    if calls_us {
        return Ok((None, None));
    }
    let hooks = common.join("hooks");
    let inside = match (fs::canonicalize(&hooks), fs::canonicalize(&common)) {
        (Ok(hooks), Ok(common)) => hooks.starts_with(common),
        _ => !hooks.is_symlink(),
    };
    if redirected || current.is_some() || own.is_symlink() || !inside {
        return Ok((None, Some(active)));
    }
    Ok((Some((own, Some(hook_text(call)))), None))
}

/// Claude Code and Codex share this format.
fn plan_settings(path: &Path, undo: bool) -> Result<Change, String> {
    let bad = |why: &str| format!("{}: {why}, left unchanged", path.display());
    let current = read(path)?;
    let mut settings: Value = match &current {
        Some(text) => serde_json::from_str(text).map_err(|e| bad(&e.to_string()))?,
        None => json!({}),
    };
    let object = settings
        .as_object_mut()
        .ok_or_else(|| bad("not a JSON object"))?;
    let hooks = object
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| bad("hooks is not an object"))?;
    let groups = hooks
        .entry("PreToolUse")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| bad("PreToolUse is not a list"))?;
    let is_ours = |h: &Value| h["command"] == AGENT_COMMAND;
    let installed = groups.iter().any(|g| {
        g["hooks"]
            .as_array()
            .is_some_and(|hs| hs.iter().any(is_ours))
    });
    if undo != installed {
        return Ok(None);
    }
    if undo {
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = list.len();
            list.retain(|h| !is_ours(h));
            list.len() == before || !list.is_empty()
        });
        if groups.is_empty() {
            hooks.shift_remove("PreToolUse");
        }
        if hooks.is_empty() {
            object.shift_remove("hooks");
        }
    } else {
        groups.push(json!({
            "matcher": "Bash",
            "hooks": [{"type": "command", "command": AGENT_COMMAND}],
        }));
    }
    let empty = settings.as_object().is_some_and(|o| o.is_empty());
    let text = pretty(&settings, current.as_deref().unwrap_or_default());
    // A linked settings file is shared with something else, so it is emptied, not removed.
    let remove = undo && empty && !path.is_symlink();
    Ok(Some((path.into(), (!remove).then_some(text))))
}

/// Formats with the indentation the file already uses, so the diff shows only our lines.
fn pretty(value: &Value, like: &str) -> String {
    let indent = like
        .lines()
        .map(|l| &l[..l.len() - l.trim_start().len()])
        .find(|i| !i.is_empty())
        .unwrap_or("  ");
    let mut out = Vec::new();
    let format = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, format);
    value
        .serialize(&mut serializer)
        .expect("JSON values serialise");
    String::from_utf8(out).expect("JSON is UTF-8") + "\n"
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(path, e)),
    }
}

fn write(path: &Path, content: Option<&str>) -> std::io::Result<()> {
    let Some(content) = content else {
        return fs::remove_file(path);
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, content)?;
    #[cfg(unix)]
    if content.starts_with("#!") {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
