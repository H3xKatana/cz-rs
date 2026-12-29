//! Says why cz-rs would not work here, and the command that fixes it.

use crate::{
    config, hooks, host, identity, jobs,
    setup::{self, Agent, Source},
    Repo,
};
use std::{
    path::Path,
    process::{Command, Stdio},
};

#[derive(Debug, Default)]
pub struct Diagnosis {
    /// What stops cz-rs from working, each with its fix.
    pub problems: Vec<String>,
    /// What is missing but blocks nothing today.
    pub notes: Vec<String>,
    /// What was found, in one line.
    pub summary: String,
}

/// The first git with `rev-parse --path-format`.
const OLDEST_GIT: (u32, u32) = (2, 31);

/// Only reads: git, the hooks, the configuration and the login state of the host's program.
pub fn run(repo: &Repo) -> Diagnosis {
    let mut found = Diagnosis::default();
    let git = match git_version(repo) {
        Ok(version) => version,
        Err(problem) => {
            found.problems.push(problem);
            return found;
        }
    };
    if let Err(e) = repo.root() {
        let why = e.lines().next().unwrap_or_default();
        let fix = "Go to a repository with files checked out, or run: git init";
        found.problems.push(format!("{why}. {fix}"));
        return found;
    }
    found.problems.extend(program());
    for (name, call) in setup::git_hooks(repo) {
        found.problems.extend(git_hook(repo, name, call));
    }
    let agents = agents(repo, &mut found);
    match config::load(repo) {
        Err(e) => found.problems.push(e),
        Ok(config) => match repo.output(&["-c", "user.useConfigOnly=true", "var", "GIT_AUTHOR_IDENT"]) {
            Ok(_) => match identity::problem(repo, &config, &[]) {
                Ok(problem) => found.problems.extend(problem),
                Err(e) => found.problems.push(e),
            },
            Err(_) => found.problems.push(
                "git has no author. Run: git config --global user.name \"<name>\" && git config --global user.email \"<email>\"".into(),
            ),
        },
    }
    found.notes.extend(host(repo));
    let edit = config::ignored_edit(repo);
    found.notes.extend(edit.map(|_| config::NOT_YET.into()));
    found.notes.extend(hooks::pause_left(repo).map(|left| {
        let minutes = left.div_ceil(60);
        format!("the agent guard is paused for {minutes} more minutes. End it: cz-rs pause --end")
    }));
    match config::load(repo).and_then(|config| jobs::waiting(repo, &config)) {
        Ok(jobs) if !jobs.is_empty() => found.notes.push(format!(
            "{} jobs wait until you accept them. Run: cz-rs approve",
            jobs.len()
        )),
        _ => {}
    }
    let agents = match agents.is_empty() {
        true => "none".into(),
        false => agents.join(", "),
    };
    found.summary = format!("git {git}, git hooks, config and author. Agent hooks: {agents}");
    found
}

fn git_version(repo: &Repo) -> Result<String, String> {
    let install = "Get it from https://git-scm.com/downloads";
    let text = repo
        .output(&["--version"])
        .map_err(|e| format!("{e}. {install}"))?;
    let version = text.split_whitespace().nth(2).unwrap_or_default();
    let mut parts = version.split('.').map(|p| p.parse().unwrap_or(0));
    let number = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    if number < OLDEST_GIT {
        let (major, minor) = OLDEST_GIT;
        return Err(format!(
            "git {version} is too old, cz-rs needs {major}.{minor}. {install}"
        ));
    }
    Ok(version.into())
}

/// Hooks run the `cz-rs` on PATH, which need not be the one running now.
fn program() -> Option<String> {
    let Some(path) = setup::find("cz-rs") else {
        return Some(setup::not_on_path());
    };
    let running = env!("CARGO_PKG_VERSION");
    let shown = path.display();
    let output = Command::new(&path)
        .arg("--version")
        .stdin(Stdio::null())
        .output();
    let text = match output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        Ok(out) => {
            return Some(format!(
                "{shown} fails ({}). Install cz-rs again",
                out.status
            ))
        }
        Err(e) => return Some(format!("{shown} does not start: {e}. Install cz-rs again")),
    };
    let version = text.strip_prefix("cz-rs ").unwrap_or(&text);
    (version != running).then(|| {
        format!("hooks run {shown}, version {version:?}, but this is {running}. Remove the one you do not want")
    })
}

/// Whether git runs both of our hooks here. The guard relies on it.
pub(crate) fn has_git_hooks(repo: &Repo) -> bool {
    let mut hooks = setup::GIT_HOOKS.into_iter();
    hooks.all(|(name, call)| git_hook(repo, name, call).is_none())
}

/// Why git would not run this check, and the fix. Setup, doctor and the guard all ask here.
pub(crate) fn git_hook(repo: &Repo, name: &str, call: &str) -> Option<String> {
    match setup::plan_git_hook(repo, name, call, false) {
        Err(e) => return Some(e),
        Ok((Some(_), _)) => {
            return Some(format!(
                "the git {name} hook is missing or outdated. Run: cz-rs setup"
            ))
        }
        Ok((None, Some(path))) => {
            return Some(setup::by_hand_step(&path, name, call));
        }
        Ok((None, None)) => {}
    }
    // Husky calls the file that has our line from a generated one, which may not exist yet.
    let run_by_git = match repo.git_path("hooks") {
        Ok(dir) => dir.join(name),
        Err(e) => return Some(e),
    };
    if !run_by_git.is_file() {
        let shown = run_by_git.display();
        return Some(format!(
            "git runs {shown}, which does not exist. Run the install step of your hook manager, for husky: npx husky"
        ));
    }
    let own = setup::own_hook(repo, name).unwrap_or_default();
    let behind = own.extension().is_some().then_some(own);
    let ignored = [Some(run_by_git), behind].into_iter().flatten();
    let shown = ignored.into_iter().find(|path| !is_executable(path))?;
    let shown = shown.display();
    Some(format!(
        "{shown} never runs, it is not executable. Run: chmod +x \"{shown}\""
    ))
}

#[cfg(unix)]
pub(crate) fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(crate) fn is_executable(_: &Path) -> bool {
    true
}

/// Adds what is wrong with the agents' hooks and returns the agents that have one.
fn agents(repo: &Repo, found: &mut Diagnosis) -> Vec<String> {
    let (Ok(root), Ok(present)) = (repo.root(), Agent::detect(repo)) else {
        return Vec::new();
    };
    let (mut hooked, mut only_installed) = (Vec::new(), Vec::new());
    for agent in present {
        let name = agent.name();
        match agent.installed(&root) {
            Err(e) => found.problems.push(format!("{name}: {e}")),
            Ok(Some(source)) => {
                let from = match source {
                    Source::Repo => "repo",
                    Source::User => "user config",
                };
                let trust = match (agent, source) {
                    (Agent::Codex, _) => ", approve once with /hooks",
                    (Agent::Pi, Source::Repo) => ", trust this project once",
                    _ => "",
                };
                hooked.push(format!("{name} ({from}{trust})"));
            }
            Ok(None) if root.join(format!(".{name}")).is_dir() => found.problems.push(format!(
                "the {name} hook is missing or outdated. Run: cz-rs setup --agent {name}"
            )),
            Ok(None) => only_installed.push(name),
        }
    }
    for name in only_installed {
        let text =
            format!("{name} is installed but has no hook here. Run: cz-rs setup --agent {name}");
        match hooked.is_empty() {
            true => found.problems.push(text),
            false => found.notes.push(text),
        }
    }
    hooked
}

fn host(repo: &Repo) -> Option<String> {
    // A broken configuration is reported on its own.
    let found = host::of(repo).ok().filter(|found| found.known)?;
    found.host.missing(&found.server?)
}
