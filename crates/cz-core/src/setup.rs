use crate::{config, doctor, git::at, jobs, lefthook, protect, Config, Error, Repo};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Git hooks, and the call each one makes.
pub(crate) const GIT_HOOKS: [(&str, &str); 2] = [
    ("commit-msg", "cz-rs commit-msg \"$1\""),
    ("pre-commit", "cz-rs pre-commit"),
];

/// Installed only when the configuration asks for a check of pushes, or a job or lefthook runs there.
const PRE_PUSH: (&str, &str) = ("pre-push", "cz-rs pre-push \"$@\"");
pub(crate) const ALL_HOOKS: [(&str, &str); 3] = [GIT_HOOKS[0], GIT_HOOKS[1], PRE_PUSH];
/// The line for someone else's hook. It hands on what git wrote to the hook, because another tool
/// such as Git LFS reads that too.
const PRE_PUSH_BY_HAND: &str = "t=$(mktemp) && cat >\"$t\" && cz-rs pre-push \"$@\" <\"$t\" || { rm -f \"$t\"; exit 1; }; exec <\"$t\"; rm \"$t\"";

/// The git hooks this repo needs.
pub(crate) fn git_hooks(repo: &Repo) -> Vec<(&'static str, &'static str)> {
    let mut hooks = GIT_HOOKS.to_vec();
    // `doctor` reports a configuration that does not load.
    let has_job = |c: &Config| c.jobs.values().any(|job| job.on == jobs::Hook::PrePush);
    if config::load(repo).is_ok_and(|c| protect::is_on(&c) || has_job(&c))
        || lefthook::uses(repo, PRE_PUSH.0)
    {
        hooks.push(PRE_PUSH);
    }
    hooks
}

fn hook_text(call: &str) -> String {
    format!("#!/bin/sh\n# installed by cz-rs\nexec {call}\n")
}
const AGENT_COMMAND: &str = "cz-rs agent-hook";
/// Codex runs the user's hook and the repo's hook for one command, so they need different names.
pub(crate) const GLOBAL_COMMAND: &str = "cz-rs agent-hook --global";

/// The plugins, then what version 0.1.0 installed.
const OPENCODE: [&str; 2] = [
    include_str!("../plugins/opencode.ts"),
    include_str!("../plugins/opencode-0.1.0.js"),
];
const PI: [&str; 2] = [
    include_str!("../plugins/pi.ts"),
    include_str!("../plugins/pi-0.1.0.ts"),
];

/// One file to install: the shared part, then the plugin without its import of that part.
fn plugin(source: &str) -> String {
    let own = source.split_once('\n').map_or("", |(_, own)| own);
    format!("{}{own}", include_str!("../plugins/core.ts"))
}

/// A file to write, or to delete when the content is `None`.
pub(crate) type Change = Option<(PathBuf, Option<String>)>;

#[derive(Debug, Default)]
pub struct Report {
    pub wrote: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    /// Files `undo` left in place, and why.
    pub kept: Vec<(PathBuf, &'static str)>,
    /// What is not ours and still calls us after undo, and what to say about it.
    pub by_hand: Vec<(PathBuf, String)>,
    /// Why git would not run our checks after setup, each with its fix.
    pub problems: Vec<String>,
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

    /// Our plugin file, or the settings file our entry goes in.
    pub(crate) fn file(self, root: &Path) -> PathBuf {
        root.join(match self {
            Self::Claude => ".claude/settings.json",
            Self::Codex => ".codex/hooks.json",
            Self::Opencode => ".opencode/plugins/cz-rs.ts",
            Self::Pi => ".pi/extensions/cz-rs.ts",
        })
    }

    /// The same file in the user's own configuration, which applies to every repo.
    pub(crate) fn user_file(self) -> Option<PathBuf> {
        let dir = |key: &str| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = dir("HOME").or_else(|| dir("USERPROFILE"))?;
        Some(match self {
            Self::Claude => {
                let own = dir("CLAUDE_CONFIG_DIR").unwrap_or(home.join(".claude"));
                own.join("settings.json")
            }
            Self::Codex => {
                let own = dir("CODEX_HOME").unwrap_or(home.join(".codex"));
                own.join("hooks.json")
            }
            Self::Opencode => {
                let own = dir("XDG_CONFIG_HOME").unwrap_or(home.join(".config"));
                own.join("opencode/plugins/cz-rs.ts")
            }
            Self::Pi => {
                let own = dir("PI_CODING_AGENT_DIR").unwrap_or(home.join(".pi/agent"));
                own.join("extensions/cz-rs.ts")
            }
        })
    }

    /// The changes that install or remove our part of `path`. `source` says whose file it is,
    /// `saved` where the settings from before setup are kept.
    pub(crate) fn plan(
        self,
        path: &Path,
        source: Source,
        saved: &Path,
        undo: bool,
    ) -> Result<Vec<(PathBuf, Option<String>)>, String> {
        let change = match self {
            Self::Claude => plan_settings(path, saved, AGENT_COMMAND, "Bash|PowerShell", undo)?,
            Self::Codex if source == Source::User => {
                plan_settings(path, saved, GLOBAL_COMMAND, "Bash", undo)?
            }
            Self::Codex => plan_settings(path, saved, AGENT_COMMAND, "Bash", undo)?,
            Self::Opencode => plan_plugin(path, &[&plugin(OPENCODE[0])], undo)?,
            Self::Pi => plan_plugin(path, &[&plugin(PI[0]), PI[1]], undo)?,
        };
        let mut changes = Vec::from_iter(change);
        if self == Self::Opencode {
            // Version 0.1.0 installed JavaScript. With both files opencode loads only one.
            let old = path.with_extension("js");
            changes.extend(plan_plugin(&old, &[OPENCODE[1]], true)?);
            if changes.iter().all(|(p, _)| *p != old) && old.exists() && !undo {
                return Err(at(&old, DIFFERS));
            }
        }
        Ok(changes)
    }

    /// Our plugin files that `undo` left, because they were edited.
    pub(crate) fn left(self, path: &Path) -> Vec<PathBuf> {
        let files = match self {
            Self::Claude | Self::Codex => vec![],
            Self::Opencode => vec![path.into(), path.with_extension("js")],
            Self::Pi => vec![path.into()],
        };
        files.into_iter().filter(|p| p.exists()).collect()
    }

    /// The settings file that still runs our hook, because `undo` cannot take only that out, and
    /// what to tell the user about the copy from before setup.
    pub(crate) fn stays(self, path: &Path, saved: &Path) -> Option<(PathBuf, String)> {
        let text = match self {
            Self::Claude | Self::Codex => read(path).ok()??,
            Self::Opencode | Self::Pi => return None,
        };
        let ours = [AGENT_COMMAND, GLOBAL_COMMAND].iter();
        ours.into_iter().any(|c| names(&text, c)).then(|| {
            let copy = format!("Your settings from before setup are in {}", saved.display());
            let copy = saved.exists().then_some(copy);
            (path.into(), copy.unwrap_or_default())
        })
    }

    /// The settings file that gets our entry.
    pub(crate) fn settings(self, root: &Path) -> Option<PathBuf> {
        matches!(self, Self::Claude | Self::Codex).then(|| self.file(root))
    }

    /// Where a current hook is installed, if anywhere. Changes nothing.
    pub(crate) fn installed(self, root: &Path) -> Result<Option<Source>, String> {
        let none = Path::new("");
        let plan = |path: &Path, source| self.plan(path, source, none, false);
        if plan(&self.file(root), Source::Repo)?.is_empty() {
            return Ok(Some(Source::Repo));
        }
        let user = self.user_file().map(|path| plan(&path, Source::User));
        Ok(matches!(user, Some(Ok(changes)) if changes.is_empty()).then_some(Source::User))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Repo,
    User,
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
/// `problems` says which git hooks would not run our checks.
pub fn run(repo: &Repo, agents: &[Agent], undo: bool) -> Result<Report, Error> {
    if !undo && !on_path("cz-rs") {
        return Err(Error::Other(not_on_path()));
    }
    // Plan everything before writing, so a refusal leaves nothing half installed.
    let root = repo.root()?;
    let (mut plans, mut settings) = (Vec::new(), Vec::new());
    for agent in agents {
        let path = agent.file(&root);
        let saved = repo.git_path(&format!("CZ_SETTINGS_{}", agent.name()))?;
        let changes = agent.plan(&path, Source::Repo, &saved, undo)?;
        // Upgrading our entry keeps the copy from before the first setup.
        if undo || (!changes.is_empty() && !is_ours(&path)) {
            settings.extend(agent.settings(&root).map(|path| (path, saved)));
        }
        plans.extend(changes);
    }
    let mut report = Report::default();
    let hooks = match undo {
        true => ALL_HOOKS.to_vec(),
        false => git_hooks(repo),
    };
    let lefthook_first = !undo && lefthook_came_first(repo)?;
    for (name, call) in hooks.iter().copied() {
        let (hook, by_hand) = plan_git_hook(repo, name, call, undo)?;
        if hook.is_some() {
            plans.extend(plan_lefthook(repo, name, call, undo)?);
        }
        plans.extend(hook);
        if undo {
            report
                .by_hand
                .extend(by_hand.map(|path| (path, String::new())));
        } else if let Some(text) = ours_but_ignored(repo, name, call)? {
            plans.push(text);
        }
    }
    for (path, saved) in settings.iter().filter(|_| !undo) {
        let _ = fs::remove_file(saved);
        keep_copy(path, saved)?;
    }
    for (path, content) in plans {
        write(&path, content.as_deref()).map_err(|e| at(&path, e))?;
        match content {
            Some(_) => report.wrote.push(path),
            None => report.removed.push(path),
        }
    }
    if lefthook_first {
        jobs::accept(repo, &[lefthook::CAME_FIRST.to_string()])?;
    }
    if undo {
        for agent in agents {
            let left = agent.left(&agent.file(&root)).into_iter();
            report.kept.extend(left.map(|path| (path, "it was edited")));
        }
        for (path, saved) in &settings {
            let stays = agents.iter().find_map(|a| a.stays(path, saved));
            if stays.is_none() {
                let _ = fs::remove_file(saved);
            }
            report.by_hand.extend(stays);
        }
        for (name, call) in hooks.iter().filter(|_| is_linked(repo).unwrap_or(false)) {
            let shared = own_hook(repo, name)?;
            if read(&shared)?.is_some_and(|text| text == hook_text(call)) {
                let why = "all worktrees share it, undo in the main one removes it";
                report.kept.push((shared, why));
            }
        }
    } else {
        let hooks = hooks.iter();
        report.problems = hooks
            .filter_map(|(name, call)| doctor::git_hook(repo, name, call))
            .collect();
    }
    Ok(report)
}

/// Keeps the settings from before setup, so undo can bring back the exact file.
pub(crate) fn keep_copy(path: &Path, saved: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let copy = || {
        fs::create_dir_all(saved.parent().unwrap_or(saved))?;
        fs::copy(path, saved)?;
        // Settings can hold a key.
        #[cfg(unix)]
        fs::set_permissions(saved, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        Ok(())
    };
    copy().map_err(|e: std::io::Error| {
        let _ = fs::remove_file(saved);
        at(saved, e)
    })
}

/// Our own hook file, when somebody took its permission to run.
fn ours_but_ignored(
    repo: &Repo,
    name: &str,
    call: &str,
) -> Result<Option<(PathBuf, Option<String>)>, String> {
    let own = own_hook(repo, name)?;
    let text = read(&own)?.filter(|text| *text == hook_text(call) && !doctor::is_executable(&own));
    Ok(text.map(|text| (own, Some(text))))
}

/// The line that a hook of somebody else has to start with.
fn by_hand_line(name: &str, call: &str) -> String {
    match name == PRE_PUSH.0 {
        true => PRE_PUSH_BY_HAND.into(),
        false => format!("{call} || exit 1"),
    }
}

/// How to get our call into a hook that setup does not edit.
pub(crate) fn by_hand_step(path: &Path, name: &str, call: &str) -> String {
    let line = by_hand_line(name, call);
    let shown = path.display();
    let quoted = |path: &Path| lefthook::quote(&path.display().to_string());
    let file = quoted(path);
    let create = |more: &str| {
        let dir = quoted(path.parent().unwrap_or(path));
        format!("mkdir -p {dir} && printf '%s\\n' '#!/bin/sh' '{line}'{more} > {file} && chmod +x {file}")
    };
    let Ok(Some(text)) = read(path) else {
        return format!(
            "{shown} does not exist, and setup writes only to .git/hooks. Run: {}",
            create("")
        );
    };
    let not_first = "is not ours to edit, and does not call cz-rs first";
    if !is_shell(&text) {
        let next = format!(" 'exec \"$(dirname \"$0\")/{name}.own\" \"$@\"'");
        return format!("{shown} {not_first}. It is not a shell script, so put one in front of it. Run: mv {file} {file}.own && {}", create(&next));
    }
    let place = match text.starts_with("#!") {
        true => "directly below its first line",
        false => "as its first line",
    };
    format!("{shown} {not_first}. Add this line {place}, then run setup again: {line}")
}

fn has_hook(agent: Agent, root: &Path) -> bool {
    let path = agent.file(root);
    let current = agent.plan(&path, Source::Repo, Path::new(""), false);
    current.is_ok_and(|changes| changes.is_empty()) || !agent.left(&path).is_empty()
}

/// Installs in a new worktree the agent hooks that the other folders have and it lacks.
pub(crate) fn follow(from: &[PathBuf], to: &Repo) -> Result<Vec<&'static str>, Error> {
    let root = to.root()?;
    let missing = |a: &Agent| from.iter().any(|f| has_hook(*a, f)) && !has_hook(*a, &root);
    let agents: Vec<_> = Agent::ALL.into_iter().filter(missing).collect();
    if !agents.is_empty() {
        run(to, &agents, false)?;
    }
    Ok(agents.into_iter().map(Agent::name).collect())
}

/// What a person has to do once in this folder before the hooks there run.
pub(crate) fn trust_steps(root: &Path) -> Vec<&'static str> {
    let steps = [
        (Agent::Codex, "codex: approve the hook there with /hooks"),
        (Agent::Pi, "pi: trust the new folder when asked"),
    ];
    let present = steps.into_iter().filter(|(a, _)| has_hook(*a, root));
    present.map(|(_, step)| step).collect()
}

/// Whether the only uncommitted change in this file is our hook, so removing it loses nothing.
pub(crate) fn is_only_ours(repo: &Repo, root: &Path, file: &str, tracked: bool) -> bool {
    let plans = Agent::ALL
        .into_iter()
        .filter_map(|a| {
            a.plan(&a.file(root), Source::Repo, Path::new(""), true)
                .ok()
        })
        .flatten();
    let Some((_, rest)) = plans.into_iter().find(|(path, _)| *path == root.join(file)) else {
        return false;
    };
    if !tracked {
        return rest.is_none();
    }
    let read = |text: &str| serde_json::from_str::<Value>(text).ok();
    let before = repo.output(&["show", &format!("HEAD:{file}")]).ok();
    let before = before.and_then(|text| read(&text));
    before.is_some() && before == read(rest.as_deref().unwrap_or("{}"))
}

/// Only in hooks that lefthook wrote. It looks for this word itself.
const LEFTHOOK: &str = "LEFTHOOK";

/// Where lefthook's own hook waits behind ours. `lefthook uninstall` finds it there too.
pub(crate) fn saved_hook(repo: &Repo, name: &str) -> Result<PathBuf, String> {
    Ok(common_dir(repo)?
        .join("hooks")
        .join(format!("{name}.lefthook")))
}

/// Moves lefthook's hook behind ours, or forgets it on undo, when `plan_git_hook` put it back.
/// Also drops our own hook that lefthook moved to `<name>.old`, or its next install would fail.
fn plan_lefthook(
    repo: &Repo,
    name: &str,
    call: &str,
    undo: bool,
) -> Result<impl Iterator<Item = (PathBuf, Option<String>)>, String> {
    let own = common_dir(repo)?.join("hooks").join(name);
    let saved = saved_hook(repo, name)?;
    let theirs = read(&own)?.filter(|text| text.contains(LEFTHOOK));
    let moved = own.with_extension("old");
    let stale = read(&moved)?.is_some_and(|text| text == hook_text(call));
    let save = match undo {
        true => saved.is_file().then_some((saved, None)),
        false => theirs.map(|text| (saved, Some(text))),
    };
    Ok(save.into_iter().chain(stale.then_some((moved, None))))
}

/// Puts our hooks in front again where lefthook wrote its own.
pub(crate) fn take_over(repo: &Repo) -> Result<(), String> {
    let hooks = common_dir(repo)?.join("hooks");
    for (name, call) in git_hooks(repo) {
        if !read(&hooks.join(name))?.is_some_and(|text| text.contains(LEFTHOOK)) {
            continue;
        }
        if let (Some(ours), _) = plan_git_hook(repo, name, call, false)? {
            let saved = plan_lefthook(repo, name, call, false)?;
            for (path, text) in saved.chain([ours]) {
                write(&path, text.as_deref()).map_err(|e| at(&path, e))?;
            }
        }
    }
    Ok(())
}

/// Whether git runs our own hook file for this hook.
pub(crate) fn runs_ours(repo: &Repo, name: &str) -> Result<bool, String> {
    let path = repo.git_path("hooks")?.join(name);
    let call = ALL_HOOKS.iter().find(|(n, _)| *n == name);
    Ok(call.is_some() && read(&path)? == call.map(|(_, call)| hook_text(call)))
}

/// Whether lefthook's hooks are here and ours were not.
fn lefthook_came_first(repo: &Repo) -> Result<bool, String> {
    let hooks = common_dir(repo)?.join("hooks");
    let mut found = false;
    for (name, call) in ALL_HOOKS {
        let ours = |text: &String| *text == hook_text(call);
        let own = read(&hooks.join(name))?;
        if own.as_ref().is_some_and(ours)
            || read(&hooks.join(name).with_extension("old"))?
                .as_ref()
                .is_some_and(ours)
        {
            return Ok(false);
        }
        found |= own.is_some_and(|text| text.contains(LEFTHOOK));
    }
    Ok(found)
}

pub(crate) fn common_dir(repo: &Repo) -> Result<PathBuf, String> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    repo.output(&args).map(PathBuf::from)
}

fn is_linked(repo: &Repo) -> Result<bool, String> {
    let own = repo.output(&["rev-parse", "--path-format=absolute", "--git-dir"])?;
    Ok(common_dir(repo)? != Path::new(&own))
}

const DIFFERS: &str = "differs from the cz-rs version. Move it away and run setup again";

/// A file that is entirely ours. `texts` holds this version, then what earlier ones installed.
/// An edited copy is never overwritten or removed.
fn plan_plugin(path: &Path, texts: &[&str], undo: bool) -> Result<Change, String> {
    // A checkout on Windows can change the line ends, of the source as well.
    let plain = |text: &str| text.replace("\r\n", "\n");
    let text = plain(texts[0]);
    let current = read(path)?.map(|c| plain(&c));
    let is_ours = |c: &String| texts.iter().any(|t| plain(t) == *c);
    match current {
        Some(c) if undo => Ok(is_ours(&c).then(|| (path.into(), None))),
        Some(c) if c == text => Ok(None),
        Some(c) if is_ours(&c) => Ok(Some((path.into(), Some(text)))),
        Some(_) => Err(at(path, DIFFERS)),
        None => Ok((!undo).then(|| (path.into(), Some(text)))),
    }
}

/// Hooks call `cz-rs` by name, so they keep working when it is moved or upgraded.
pub(crate) fn not_on_path() -> String {
    let own = env::current_exe().unwrap_or_default();
    let dir = own.parent().unwrap_or(Path::new("")).display();
    let line = if cfg!(windows) {
        format!("$env:Path = \"{dir};$env:Path\"")
    } else {
        format!("export PATH=\"{dir}:$PATH\"")
    };
    format!("cz-rs is not on your PATH, so the hooks could not run it. Run: {line}")
}

/// The file that runs when a hook calls `program`.
pub(crate) fn find(program: &str) -> Option<PathBuf> {
    // npm installs agents as `.cmd` files on Windows.
    let ends: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    let names: Vec<_> = ends.iter().map(|e| format!("{program}{e}")).collect();
    let path = env::var_os("PATH")?;
    let mut files = env::split_paths(&path).flat_map(|d| names.iter().map(move |n| d.join(n)));
    files.find(|f| f.is_file())
}

pub(crate) fn on_path(program: &str) -> bool {
    find(program).is_some()
}

/// Where our hook file goes. The hook of the pre-commit framework runs the file with `.legacy`
/// before its own checks, and stops the commit when that fails.
pub(crate) fn own_hook(repo: &Repo, name: &str) -> Result<PathBuf, String> {
    let main = common_dir(repo)?.join("hooks").join(name);
    let theirs = |text: String| {
        text.contains("File generated by pre-commit: https://pre-commit.com")
            && text.contains("hook-impl")
            && !has_first(&text, name)
    };
    Ok(match read(&main)?.is_some_and(theirs) {
        true => main.with_extension("legacy"),
        false => main,
    })
}

/// The file people edit for this hook.
fn active_hook(repo: &Repo, name: &str) -> Result<PathBuf, String> {
    if repo.output(&["config", "core.hooksPath"]).is_err() {
        return own_hook(repo, name);
    }
    let dir = repo.git_path("hooks")?;
    // Husky 9 generates `.husky/_`; the hooks people edit are one level up.
    let dir = match dir.parent() {
        Some(parent) if dir.ends_with("_") => parent.to_path_buf(),
        _ => dir,
    };
    Ok(dir.join(name))
}

/// Whether the shell runs this file. Without a first line that names a program, it does.
fn is_shell(text: &str) -> bool {
    let Some(program) = text.lines().next().and_then(|l| l.strip_prefix("#!")) else {
        return true;
    };
    let mut words = program
        .split_whitespace()
        .filter_map(|w| w.rsplit('/').next());
    words.any(|word| ["sh", "bash", "dash", "ksh", "zsh"].contains(&word))
}

/// Whether the hook calls us before anything else. A line further down may never run.
fn has_first(text: &str, name: &str) -> bool {
    let mut lines = text.lines().map(str::trim);
    let first = lines.find(|l| !l.is_empty() && !l.starts_with('#'));
    let call = ALL_HOOKS.iter().find(|(hook, _)| *hook == name);
    let ours = |(_, call): &(&str, &str)| {
        first == Some(&by_hand_line(name, call)) || first == Some(&format!("exec {call}"))
    };
    is_shell(text) && call.is_some_and(ours)
}

/// Whether the hook file mentions a call of ours, wherever it is.
pub(crate) fn calls_us(repo: &Repo, name: &str) -> bool {
    let text = active_hook(repo, name).and_then(|path| read(&path));
    matches!(text, Ok(Some(text)) if has_call(&text, name))
}

fn has_call(text: &str, name: &str) -> bool {
    let call = format!("cz-rs {name}");
    let mut lines = text.lines();
    lines.any(|l| !l.trim_start().starts_with('#') && l.contains(&call))
}

/// Returns the change to make, and a hook the user has to edit instead, if any.
pub(crate) fn plan_git_hook(
    repo: &Repo,
    name: &str,
    call: &str,
    undo: bool,
) -> Result<(Change, Option<PathBuf>), String> {
    let common = common_dir(repo)?;
    let own = own_hook(repo, name)?;
    let redirected = repo.output(&["config", "core.hooksPath"]).is_ok();
    let active = active_hook(repo, name)?;
    let current = read(&active)?;
    if undo {
        let ours = read(&own)?.as_ref() == Some(&hook_text(call));
        let calls_us = current.is_some_and(|text| has_call(&text, name));
        let by_hand = calls_us && !(ours && active == own);
        let bare = repo
            .output(&["config", "core.bare"])
            .is_ok_and(|b| b == "true");
        let remove = ours && (bare || !is_linked(repo)?);
        // Hooks that lefthook wrote after ours were not there before.
        let before = match jobs::accepted(repo)?.contains(lefthook::CAME_FIRST) {
            true => read(&saved_hook(repo, name)?)?,
            false => None,
        };
        return Ok((remove.then_some((own, before)), by_hand.then_some(active)));
    }
    if current.as_ref().is_some_and(|text| has_first(text, name)) {
        return Ok((None, None));
    }
    let hooks = common.join("hooks");
    let inside = match (fs::canonicalize(&hooks), fs::canonicalize(&common)) {
        (Ok(hooks), Ok(common)) => hooks.starts_with(common),
        _ => !hooks.is_symlink(),
    };
    let taken = current.is_some_and(|text| !text.contains(LEFTHOOK));
    if redirected || taken || own.is_symlink() || !inside {
        return Ok((None, Some(active)));
    }
    Ok((Some((own, Some(hook_text(call)))), None))
}

fn plan_settings(
    path: &Path,
    saved: &Path,
    command: &str,
    tools: &str,
    undo: bool,
) -> Result<Change, String> {
    let current = read(path)?;
    if undo && !current.as_ref().is_some_and(|text| names(text, command)) {
        return Ok(None);
    }
    if let (true, Some(before)) = (undo, read(saved)?) {
        // Unchanged since setup, so the exact text from before can come back.
        let installed = edit_settings(path, Some(before.clone()), command, tools, false);
        if installed.is_ok_and(|i| i.is_some_and(|(_, text)| text == current)) {
            return Ok(Some((path.into(), Some(before))));
        }
        if !is_whole(&before) {
            return Ok(None); // Setup dropped a key that only the copy still has.
        }
    }
    if !undo {
        return edit_settings(path, current, command, tools, false);
    }
    let text = current.unwrap_or_default();
    if !is_whole(&text) {
        return Ok(None); // `stays` reports the file.
    }
    Ok(edit_settings(path, Some(text), command, tools, true).unwrap_or(None))
}

/// Whether settings can be written again without losing a repeated key: each one takes a comma.
fn is_whole(text: &str) -> bool {
    let commas = |text: &str| {
        let (mut quoted, mut escaped, mut found) = (false, false, 0);
        for c in text.chars() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = !quoted,
                ',' if !quoted => found += 1,
                _ => {}
            }
        }
        found
    };
    serde_json::from_str::<Value>(text).is_ok_and(|v| commas(&v.to_string()) == commas(text))
}

/// Whether settings hold this command, also when they are not valid JSON.
fn names(text: &str, command: &str) -> bool {
    text.contains(&format!("\"{command}\""))
}

/// Claude Code and Codex share this format.
fn edit_settings(
    path: &Path,
    current: Option<String>,
    command: &str,
    tools: &str,
    undo: bool,
) -> Result<Change, String> {
    let bad = |why: &str| format!("{}: {why}, left unchanged", path.display());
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
    let is_ours = |h: &Value| h["command"] == command;
    let installed = groups.iter().any(|g| {
        g["hooks"]
            .as_array()
            .is_some_and(|hs| hs.iter().any(is_ours))
    });
    // Version 0.1.0 did not know the PowerShell tool of Claude Code.
    let outdated = |g: &Value| {
        let hooks = g["hooks"].as_array();
        let ours = hooks.is_some_and(|hs| !hs.is_empty() && hs.iter().all(is_ours));
        ours && g["matcher"] == "Bash" && tools != "Bash"
    };
    let old = groups.iter().position(outdated).filter(|_| !undo);
    if undo != installed && old.is_none() {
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
    } else if let Some(old) = old {
        groups[old]["matcher"] = tools.into();
    } else {
        groups.push(json!({
            "matcher": tools,
            "hooks": [{"type": "command", "command": command}],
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
    let end = if like.is_empty() || like.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    String::from_utf8(out).expect("JSON is UTF-8") + end
}

/// Whether `path` holds something `cz-rs` installed.
pub(crate) fn is_ours(path: &Path) -> bool {
    let marks = ["cz-rs agent-hook", "installed by cz-rs"];
    let text = read(path).ok().flatten();
    text.is_some_and(|text| marks.iter().any(|m| text.contains(m)))
}

pub(crate) fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(path, e)),
    }
}

pub(crate) fn write(path: &Path, content: Option<&str>) -> std::io::Result<()> {
    let Some(content) = content else {
        return fs::remove_file(path);
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // A linked file is changed where it really is, also when that is still missing.
    let mut real = path.to_path_buf();
    for _ in 0..40 {
        let Ok(next) = fs::read_link(&real) else {
            break;
        };
        real = real.with_file_name("").join(next);
    }
    remove_stale(&real);
    let mut name = real.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".cz-rs-{}", std::process::id()));
    let new = real.with_file_name(name);
    let done = write_new(&new, &real, content).and_then(|()| fs::rename(&new, &real));
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

/// Removes copies that a killed `write` left beside this file an hour ago or more. Should one still
/// be in use, its rename fails and the file stays as it is.
fn remove_stale(real: &Path) {
    let (Some(dir), Some(name)) = (real.parent(), real.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let start = format!("{name}.cz-rs-");
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let id = file.to_str().and_then(|f| f.strip_prefix(&start));
        let is_ours = id.is_some_and(|id| id.parse::<u32>().is_ok());
        // Of a link, this is about the link itself.
        let Some(data) = entry.metadata().ok().filter(|d| is_ours && d.is_file()) else {
            continue;
        };
        let age = data.modified().ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|age| age.as_secs() >= 3600) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Writes all of `content` beside the file it will replace, so a full disk loses nothing.
fn write_new(new: &Path, real: &Path, content: &str) -> std::io::Result<()> {
    let mut options = fs::File::options();
    options.write(true);
    // A rename would replace a read-only file without asking.
    let old = match options.open(real) {
        Ok(file) => Some(file.metadata()?.permissions()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    options.create_new(true);
    #[cfg(unix)]
    if old.is_some() {
        // Settings can hold a key, so nobody else may read the copy meanwhile.
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let mut file = options.open(new)?;
    file.write_all(content.as_bytes())?;
    if let Some(old) = old {
        file.set_permissions(old)?;
    }
    #[cfg(unix)]
    if content.starts_with("#!") {
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    }
    file.sync_all()
}
