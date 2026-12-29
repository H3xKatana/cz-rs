//! `setup` and `doctor` as a new user meets them. Test names start with the requirement in
//! docs/specs/SPEC-setup.md.
#![cfg(unix)]
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

/// A repository and a folder with the programs on PATH, both with spaces in their path.
struct Machine(TempDir);

impl Machine {
    fn new() -> Self {
        let m = Machine(TempDir::new().unwrap());
        fs::create_dir_all(m.repo()).unwrap();
        fs::create_dir_all(m.bin()).unwrap();
        for name in [
            "git", "sh", "env", "bash", "dirname", "mkdir", "chmod", "mv", "cat",
        ] {
            let found = ["/usr/bin", "/bin", "/usr/local/bin", "/opt/homebrew/bin"]
                .map(|d| Path::new(d).join(name));
            let real = found.iter().find(|p| p.is_file()).unwrap();
            symlink(real, m.bin().join(name)).unwrap();
        }
        symlink(env!("CARGO_BIN_EXE_cz-rs"), m.bin().join("cz-rs")).unwrap();
        m.git(&["init", "-q", "-b", "main"]);
        m.git(&["config", "user.name", "T"]);
        m.git(&["config", "user.email", "t@example.com"]);
        m
    }
    fn repo(&self) -> PathBuf {
        self.0.path().join("my repo")
    }
    fn bin(&self) -> PathBuf {
        self.0.path().join("my tools")
    }
    fn run(&self, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("PATH", self.bin())
            .env("HOME", self.0.path())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
    fn git(&self, args: &[&str]) -> Output {
        self.run("git", args)
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_cz-rs"), args)
    }
    /// Puts a shell script on PATH.
    fn program(&self, name: &str, text: &str) {
        let path = self.bin().join(name);
        let _ = fs::remove_file(&path);
        fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.repo().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn setup(&self, agent: &str) -> String {
        let o = self.cz(&["setup", "--agent", agent]);
        assert!(o.status.success(), "{}", err(&o));
        out(&o)
    }
    fn healthy(&self) -> String {
        let o = self.cz(&["doctor"]);
        assert_eq!((o.status.code(), err(&o)), (Some(0), String::new()));
        out(&o)
    }
    /// The one problem doctor reports.
    fn problem(&self) -> String {
        let o = self.cz(&["doctor"]);
        assert_eq!(o.status.code(), Some(1), "{}", out(&o));
        assert!(!out(&o).contains("ok "), "{}", out(&o));
        assert_eq!(err(&o).lines().count(), 1, "{}", err(&o));
        err(&o)
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}
#[track_caller]
fn has(text: &str, parts: &[&str]) {
    assert!(parts.iter().all(|p| text.contains(p)), "{text}");
}

#[test]
fn d1_one_line_when_all_is_well() {
    let m = Machine::new();
    m.setup("claude");
    let text = m.healthy();
    assert_eq!(text.lines().count(), 1, "{text}");
    has(&text, &["ok git 2.", "Agent hooks: claude (repo)"]);
}

#[test]
fn d2_git_missing_old_or_no_repository() {
    let m = Machine::new();
    fs::remove_file(m.bin().join("git")).unwrap();
    has(&m.problem(), &["cannot run git", "git-scm.com"]);
    m.program("git", "echo git version 2.25.1");
    has(&m.problem(), &["2.25.1 is too old", "2.31"]);
    let m = Machine::new();
    fs::remove_dir_all(m.repo().join(".git")).unwrap();
    has(&m.problem(), &["not a git repository", "git init"]);
}

#[test]
fn d3_the_program_on_path_exists_starts_and_is_this_version() {
    let m = Machine::new();
    m.setup("claude");
    m.program("cz-rs", "echo cz-rs 0.0.1");
    has(
        &m.problem(),
        &["my tools/cz-rs", "\"0.0.1\"", "but this is"],
    );
    m.program("cz-rs", "exit 3");
    has(
        &m.problem(),
        &["my tools/cz-rs fails", "Install cz-rs again"],
    );
    fs::remove_file(m.bin().join("cz-rs")).unwrap();
    has(&m.problem(), &["not on your PATH", "export PATH="]);
}

#[test]
fn d4_git_hooks_missing_foreign_or_ignored() {
    let m = Machine::new();
    m.setup("claude");
    let hook = m.repo().join(".git/hooks/commit-msg");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o644)).unwrap();
    has(&m.problem(), &["not executable", "chmod +x"]);
    fs::remove_file(&hook).unwrap();
    has(&m.problem(), &["commit-msg hook is missing", "cz-rs setup"]);
    m.write(".git/hooks/commit-msg", "#!/bin/sh\n# mine\n");
    has(
        &m.problem(),
        &["does not call cz-rs", "cz-rs commit-msg \"$1\" || exit 1"],
    );
}

#[test]
fn d4_husky_that_was_never_installed_is_reported() {
    let m = Machine::new();
    m.setup("claude");
    m.git(&["config", "core.hooksPath", ".husky/_"]);
    m.write(".husky/pre-commit", "cz-rs pre-commit || exit 1\n");
    m.write(".husky/commit-msg", "cz-rs commit-msg \"$1\" || exit 1\n");
    let o = m.cz(&["doctor"]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(err(&o).lines().count(), 2, "{}", err(&o));
    has(
        &err(&o),
        &[".husky/_/commit-msg, which does not exist", "npx husky"],
    );
}

/// What `pre-commit install` 4.x writes, and a stand-in for the program. dev/test-hook-managers.sh
/// runs the real one.
const FRAMEWORK: &str = r#"#!/usr/bin/env bash
# File generated by pre-commit: https://pre-commit.com
# ID: 138fd403232d2ddd5efb44317e38bf03

# start templated
INSTALL_PYTHON=/nonexistent/python3
ARGS=(hook-impl --config=.pre-commit-config.yaml --hook-type=pre-commit)
# end templated

HERE="$(cd "$(dirname "$0")" && pwd)"
ARGS+=(--hook-dir "$HERE" -- "$@")

if [ -x "$INSTALL_PYTHON" ]; then
    exec "$INSTALL_PYTHON" -mpre_commit "${ARGS[@]}"
elif command -v pre-commit > /dev/null; then
    exec pre-commit "${ARGS[@]}"
else
    echo '`pre-commit` not found.  Did you forget to activate your virtualenv?' 1>&2
    exit 1
fi
"#;
const FRAMEWORK_PROGRAM: &str = r#"old="$5/${3#--hook-type=}.legacy"
code=0
if [ -x "$old" ]; then "$old" || code=1; fi
echo ran >> "$5/calls"
exit $code"#;

impl Machine {
    fn hook(&self, name: &str, text: &str) {
        self.write(name, text);
        let path = self.repo().join(name);
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.repo().join(name)).unwrap()
    }
    /// Setup, doctor and the guard agree. True when all of them say that the hooks are active.
    fn all_say_ok(&self) -> bool {
        let setup = self.cz(&["setup", "--agent", "claude"]).status.success();
        let doctor = self.cz(&["doctor"]).status.success();
        assert_eq!(setup, doctor, "{}", err(&self.cz(&["doctor"])));
        let event = r#"{"tool_input":{"command":"git commit -m 'fix: add a file'"}}"#;
        let run = format!(
            "printf '%s' \"$1\" | '{}' agent-hook",
            env!("CARGO_BIN_EXE_cz-rs")
        );
        let guard = self.run("sh", &["-c", &run, "sh", event]);
        assert_eq!(setup, guard.stdout.is_empty(), "{}", out(&guard));
        setup
    }
    fn commits_a_token(&self) -> bool {
        let token = format!("ghp_{}", "a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN");
        self.write("k.txt", &format!("k={token}\n"));
        self.git(&["add", "k.txt"]);
        let o = self.run("git", &["commit", "-qm", "fix: add a key file"]);
        self.run("git", &["reset", "-q"]);
        o.status.success()
    }
}

#[test]
fn d4_setup_runs_before_the_pre_commit_framework() {
    let old_advice = format!("{FRAMEWORK}cz-rs pre-commit || exit 1\n");
    for framework in [FRAMEWORK, &old_advice] {
        let m = Machine::new();
        m.program("pre-commit", FRAMEWORK_PROGRAM);
        m.hook(".git/hooks/pre-commit", framework);
        assert!(!m.cz(&["doctor"]).status.success(), "nothing is set up yet");
        assert!(m.all_say_ok());
        assert_eq!(m.read(".git/hooks/pre-commit"), framework);
        assert!(!m.commits_a_token());
        assert_eq!(
            m.read(".git/hooks/calls"),
            "ran\n",
            "its own hooks still run"
        );

        // The framework ignores a file that is not executable.
        let ours = m.repo().join(".git/hooks/pre-commit.legacy");
        fs::set_permissions(&ours, fs::Permissions::from_mode(0o644)).unwrap();
        has(&m.problem(), &["pre-commit.legacy", "not executable"]);
        assert!(m.all_say_ok(), "setup makes our own file executable again");
        assert!(!m.commits_a_token());

        assert!(m.cz(&["setup", "--undo"]).status.success());
        assert_eq!(m.read(".git/hooks/pre-commit"), framework);
        assert!(!ours.exists());
    }
}

#[test]
fn d4_the_users_older_hook_behind_the_framework_stays() {
    let m = Machine::new();
    m.program("pre-commit", FRAMEWORK_PROGRAM);
    m.hook(".git/hooks/pre-commit", FRAMEWORK);
    m.hook(".git/hooks/pre-commit.legacy", "#!/bin/sh\necho mine\n");
    assert!(!m.all_say_ok());
    let line = "cz-rs pre-commit || exit 1";
    has(&m.problem(), &["pre-commit.legacy is not ours", line]);
    let mine = format!("#!/bin/sh\n{line}\necho mine\n");
    m.hook(".git/hooks/pre-commit.legacy", &mine);
    assert!(m.all_say_ok() && !m.commits_a_token());
    m.cz(&["setup", "--undo"]);
    assert_eq!(m.read(".git/hooks/pre-commit.legacy"), mine);
}

#[test]
fn d4_our_line_counts_only_as_the_first_command() {
    let line = "cz-rs pre-commit || exit 1";
    for hook in [
        format!("#!/bin/sh\nexit 0\n{line}\n"),
        format!("#!/bin/sh\nexec true\n{line}\n"),
        format!("#!/bin/sh\nif false; then\n  {line}\nfi\n"),
        format!("#!/bin/sh\ncat <<E\n{line}\nE\n"),
        "#!/bin/sh\ncz-rs pre-commit || true\n".into(),
        "#!/bin/sh\necho cz-rs pre-commit\n".into(),
        format!("#!/usr/bin/env python3\n{line}\n"),
    ] {
        let m = Machine::new();
        m.hook(".git/hooks/pre-commit", &hook);
        assert!(!m.all_say_ok(), "{hook}");
        assert_eq!(m.read(".git/hooks/pre-commit"), hook);
    }
    for hook in [
        format!("#!/bin/bash -e\n\n# mine\n{line}\nexit 0\n"),
        format!("#!/usr/bin/env bash\n{line}\n"),
    ] {
        let m = Machine::new();
        m.hook(".git/hooks/pre-commit", &hook);
        assert!(m.all_say_ok(), "{hook}");
        assert!(!m.commits_a_token(), "{hook}");
    }
}

/// Runs what the problem says after the colon.
fn follow(m: &Machine, text: &str) {
    let (_, command) = text
        .trim()
        .split_once("Run: ")
        .unwrap_or_else(|| panic!("{text}"));
    let o = m.run("sh", &["-c", command]);
    assert!(o.status.success(), "{command}: {}", err(&o));
}

#[test]
fn d4_the_printed_step_is_enough() {
    // The hook exists: the line goes where the text says.
    let m = Machine::new();
    m.hook(".git/hooks/pre-commit", "#!/bin/sh\nexit 0\n");
    let text = err(&m.cz(&["setup", "--agent", "claude"]));
    has(
        &text,
        &[
            "is not ours to edit",
            "directly below its first line, then run setup again: ",
        ],
    );
    let line = text.trim().split_once("run setup again: ").unwrap().1;
    m.hook(
        ".git/hooks/pre-commit",
        &format!("#!/bin/sh\n{line}\nexit 0\n"),
    );
    assert!(m.all_say_ok() && !m.commits_a_token());

    // Not a shell script.
    let m = Machine::new();
    m.program("mytool", "echo ran >> ran");
    m.hook(".git/hooks/pre-commit", "#!/usr/bin/env mytool\nmine\n");
    let text = err(&m.cz(&["setup", "--agent", "claude"]));
    has(&text, &["not a shell script"]);
    follow(&m, &text);
    assert!(m.all_say_ok() && !m.commits_a_token());
    assert!(!m.repo().join("ran").exists());
    m.write("a.txt", "a");
    m.git(&["add", "a.txt"]);
    m.git(&["commit", "-qm", "fix: add a file"]);
    assert!(m.repo().join("ran").exists());

    // `core.hooksPath` names a folder without the hooks.
    let m = Machine::new();
    m.git(&["config", "core.hooksPath", "it's ours"]);
    for name in ["commit-msg", "pre-commit"] {
        let all = err(&m.cz(&["setup", "--agent", "claude"]));
        let text = all.lines().find(|l| l.contains(name)).unwrap();
        has(text, &["does not exist"]);
        follow(&m, text);
    }
    assert!(m.all_say_ok() && !m.commits_a_token());
}

#[test]
fn d4_setup_never_says_ok_for_a_hook_that_git_ignores() {
    let m = Machine::new();
    m.setup("claude");
    let hook = m.repo().join(".git/hooks/commit-msg");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(m.all_say_ok(), "our own file is repaired");
    let text = "#!/bin/sh\ncz-rs commit-msg \"$1\" || exit 1\necho mine\n";
    m.write(".git/hooks/commit-msg", text);
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!m.all_say_ok());
    let text = err(&m.cz(&["setup", "--agent", "claude"]));
    has(&text, &["not executable"]);
    follow(&m, &text);
    assert!(m.all_say_ok());
}

#[test]
fn d5_agent_hooks_missing_edited_or_broken() {
    let m = Machine::new();
    m.setup("claude");
    m.write(".codex/keep", "");
    has(
        &m.problem(),
        &["codex hook is missing", "cz-rs setup --agent codex"],
    );
    fs::remove_dir_all(m.repo().join(".codex")).unwrap();
    m.write(".pi/extensions/cz-rs.ts", "// mine");
    has(&m.problem(), &["pi: ", "differs", "run setup again"]);
    fs::remove_dir_all(m.repo().join(".pi")).unwrap();
    m.write(".claude/settings.json", "{");
    has(&m.problem(), &["claude: ", "settings.json"]);
}

#[test]
fn d5_an_agent_on_the_machine_is_a_note_once_another_has_a_hook() {
    let m = Machine::new();
    assert!(m.cz(&["setup"]).status.success());
    m.program("codex", "");
    has(&m.problem(), &["codex is installed but has no hook here"]);
    m.setup("claude");
    let text = m.healthy();
    has(
        &text,
        &["note: codex is installed", "--agent codex", "ok git"],
    );
}

#[test]
fn d6_the_trust_steps_are_repeated() {
    let m = Machine::new();
    m.setup("codex");
    m.setup("pi");
    has(&m.healthy(), &["/hooks", "trust this project"]);
}

#[test]
fn d5_hooks_in_the_users_own_config_count() {
    let m = Machine::new();
    m.setup("claude");
    m.setup("pi");
    let home = m.0.path();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".pi/agent/extensions")).unwrap();
    for (own, user) in [
        (".claude/settings.json", ".claude/settings.json"),
        (".pi/extensions/cz-rs.ts", ".pi/agent/extensions/cz-rs.ts"),
    ] {
        fs::rename(m.repo().join(own), home.join(user)).unwrap();
    }
    let text = m.healthy();
    has(&text, &["claude (user config), pi (user config)"]);
}

#[test]
fn d7_config_and_author() {
    let m = Machine::new();
    m.setup("claude");
    m.write("cz-rs.toml", "max_haeder = 9");
    has(&m.problem(), &["cz-rs.toml", "max_haeder"]);
    fs::remove_file(m.repo().join("cz-rs.toml")).unwrap();
    m.git(&["config", "user.name", "Claude Code"]);
    has(&m.problem(), &["is a coding agent", "git config user.name"]);
    m.git(&["config", "--unset", "user.name"]);
    m.git(&["config", "--unset", "user.email"]);
    has(
        &m.problem(),
        &["no author", "git config --global user.name"],
    );
}

#[test]
fn d8_gh_is_checked_only_for_github_and_blocks_nothing() {
    let m = Machine::new();
    m.setup("claude");
    m.git(&["remote", "add", "origin", "https://example.com/a/b"]);
    assert_eq!(m.healthy().lines().count(), 1);
    m.git(&["remote", "set-url", "origin", "git@github.com:a/b.git"]);
    has(
        &m.healthy(),
        &["note: gh is not installed", "cli.github.com"],
    );
    m.program("gh", "exit 1");
    has(
        &m.healthy(),
        &["note: gh is not logged in", "gh auth login"],
    );
    m.program("gh", "echo secret-token");
    let text = m.healthy();
    assert!(
        text.lines().count() == 1 && !text.contains("secret"),
        "{text}"
    );
}

#[test]
fn p1_setup_without_the_program_on_path_says_how_to_add_it() {
    let m = Machine::new();
    fs::remove_file(m.bin().join("cz-rs")).unwrap();
    let o = m.cz(&["setup", "--agent", "claude"]);
    let own = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
    let line = format!("export PATH=\"{}:$PATH\"", own.display());
    assert!(!o.status.success());
    has(&err(&o), &["not on your PATH", &line]);
    assert!(!m.repo().join(".claude").exists());
}

#[test]
fn p2_success_names_the_next_step() {
    let m = Machine::new();
    let text = out(&m.cz(&["setup"]));
    has(
        &text,
        &[
            "this repo: git\n",
            "no agent found",
            "claude|codex|opencode|pi",
        ],
    );
    let text = m.setup("claude");
    has(&text, &["next: ", "cz-rs doctor"]);
    assert!(!text.contains("no agent found"), "{text}");
}

#[test]
fn p3_paths_with_spaces_work_and_a_moved_program_is_found_again() {
    let m = Machine::new();
    m.setup("claude");
    m.write("a", "a");
    m.git(&["add", "a"]);
    let o = m.git(&["commit", "-m", "fix: fixed stuff"]);
    has(&err(&o), &["does not say what changed"]);
    // Removed after setup: git refuses the commit and names the program.
    fs::remove_file(m.bin().join("cz-rs")).unwrap();
    let o = m.git(&["commit", "-m", "feat: add a"]);
    assert!(!o.status.success());
    has(&err(&o), &["cz-rs"]);
    // Installed again as another file: the hooks need no change.
    fs::copy(env!("CARGO_BIN_EXE_cz-rs"), m.bin().join("cz-rs")).unwrap();
    let o = m.git(&["commit", "-m", "feat: add a"]);
    assert!(o.status.success(), "{}", err(&o));
}
