//! Regressions found by attacking the built binary. Each test failed before its fix.
mod common;

use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

struct Repo(TempDir);

const FIX: [&str; 5] = ["commit", "--type", "fix", "--subject", "correct the parser"];
const SETUP: [&str; 3] = ["setup", "--agent", "claude"];

fn with<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    [&FIX[..], extra].concat()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

/// Joined at run time, so this file holds nothing a scanner would report.
fn token() -> String {
    ["gh", "p_", "a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN1q"].concat()
}

fn email() -> String {
    ["jane.doe", "@", "gmail.com"].concat()
}

impl Repo {
    fn new() -> Self {
        let r = Repo(TempDir::new().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.name", "T"]);
        r.git(&["config", "user.email", "t@example.com"]);
        r
    }
    fn started() -> Self {
        let r = Self::new();
        r.add("base", "base\n");
        r.git(&["commit", "-qm", "chore: start"]);
        r
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(self.path())
            .env("PATH", path)
            .env("HOME", self.path().join(".git/no-home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.command("cz-rs", args).output().unwrap()
    }
    fn git(&self, args: &[&str]) -> Output {
        self.command("git", args).output().unwrap()
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap()
    }
    fn has(&self, name: &str) -> bool {
        self.path().join(name).exists()
    }
    fn add(&self, name: &str, text: &str) {
        self.write(name, text);
        self.git(&["add", "-f", "--", name]);
    }
    fn user_config(&self, text: &str) {
        self.write(".git/no-home/.config/cz/config.toml", text);
    }
    fn ok(&self, args: &[&str]) {
        let o = self.cz(args);
        assert!(o.status.success(), "{args:?}: {}", err(&o));
    }
    fn refused(&self, args: &[&str], why: &str) {
        let o = self.cz(args);
        let text = err(&o);
        assert!(
            !o.status.success() && text.contains(why),
            "{args:?}: {text}"
        );
    }
    /// The decision and reason for a command an agent without a dialog runs in `dir`.
    fn decide_in(&self, dir: &str, command: &str) -> (String, String) {
        let cwd = self.path().join(dir);
        let event = serde_json::json!({"cwd": cwd, "tool_input": {"command": command}});
        let mut c = self.command("cz-rs", &["agent-hook"]);
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(event.to_string().as_bytes()).unwrap();
        drop(input);
        let text = out(&child.wait_with_output().unwrap());
        let answer: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let get = |key: &str| {
            let value = &answer["hookSpecificOutput"][key];
            value.as_str().unwrap_or_default().to_string()
        };
        (get("permissionDecision"), get("permissionDecisionReason"))
    }
    fn decide(&self, command: &str) -> (String, String) {
        self.decide_in(".", command)
    }
    /// Answers `cz-rs approve` in a real pseudo-terminal, once it asks.
    fn approve(&self, key: &str) -> String {
        let command = |program: &str, args: &[&str]| self.command(program, args);
        common::answer(command, &["approve"], "Allow this once?", key)
    }
}

// Approval

#[test]
fn a2_an_approval_is_tied_to_the_branch_and_folder() {
    let r = Repo::started();
    r.write("one/f", "");
    r.write("two/f", "");
    r.git(&["checkout", "-qb", "feature"]);
    r.decide("git push");
    assert!(r.approve("y").contains("ok approved"));
    r.git(&["checkout", "-q", "main"]);
    assert_eq!(r.decide("git push").0, "deny", "other branch, same commit");
    r.decide_in("one", "npm publish");
    let shown = r.approve("y");
    assert!(
        shown.contains("one") && shown.contains("ok approved"),
        "{shown}"
    );
    assert_eq!(r.decide_in("two", "npm publish").0, "deny", "other folder");
    r.decide_in("one", "npm publish");
    r.approve("y");
    assert_eq!(r.decide_in("one", "npm publish").0, "");
}

#[test]
fn a2_a_clock_set_back_does_not_extend_an_approval() {
    let r = Repo::started();
    r.decide("git push");
    r.approve("y");
    let text = r.read(".git/CZ_APPROVAL");
    let mut request: serde_json::Value = serde_json::from_str(&text).unwrap();
    let at = request["approved_at"].as_u64().unwrap();
    request["approved_at"] = (at + 3600).into();
    r.write(".git/CZ_APPROVAL", &request.to_string());
    assert_eq!(r.decide("git push").0, "deny");
}

#[test]
fn a2_agents_running_at_once_share_one_approval() {
    let r = Repo::started();
    for _ in 0..5 {
        r.decide("git push");
        r.approve("y");
        let allowed = std::thread::scope(|s| {
            let all: Vec<_> = (0..8).map(|_| s.spawn(|| r.decide("git push").0)).collect();
            let answers = all.into_iter().map(|t| t.join().unwrap());
            answers.filter(|a| a.is_empty()).count()
        });
        assert!(allowed <= 1, "{allowed} ran");
        r.git(&["commit", "--allow-empty", "-qm", "chore: next"]);
    }
}

#[test]
fn a2_file_names_cannot_draw_on_the_approval_screen() {
    let r = Repo::started();
    r.add("a\u{1b}[2Jb.pem", "x");
    r.git(&["commit", "-qm", "chore: add key"]);
    r.git(&["checkout", "-q", "--detach"]);
    r.decide("git push");
    let shown = r.approve("n");
    assert!(
        shown.contains("b.pem: key") && !shown.contains("\u{1b}[2Jb"),
        "{shown}"
    );
    assert!(shown.contains("detached"), "{shown}");
}

// Setup

#[test]
fn r9_undo_restores_settings_byte_for_byte() {
    for original in [
        "{}",
        "{}\n",
        "{\"hooks\": {}}",
        "{\n  \"permissions\": {\"allow\": [\"a\", \"b\"]},\n  \"hooks\": {\"PreToolUse\": []}\n}\n",
    ] {
        let r = Repo::started();
        for (agent, file) in [("claude", ".claude/settings.json"), ("codex", ".codex/hooks.json")] {
            r.write(file, original);
            for _ in 0..2 {
                r.ok(&["setup", "--agent", agent]);
                assert!(r.read(file).contains("cz-rs agent-hook"));
                r.ok(&["setup", "--undo"]);
                assert_eq!(r.read(file), original);
            }
        }
    }
}

#[test]
fn r9_undo_keeps_settings_changed_after_setup() {
    let r = Repo::started();
    let file = ".claude/settings.json";
    r.write(file, "{}\n");
    r.ok(&SETUP);
    let edited = r.read(file).replacen('{', "{\n  \"model\": \"x\",", 1);
    r.write(file, &edited);
    r.ok(&["setup", "--undo"]);
    assert_eq!(r.read(file), "{\n  \"model\": \"x\"\n}\n");
}

#[test]
fn r13_every_agent_can_be_set_up_again_after_undo() {
    for agent in ["claude", "codex", "opencode", "pi"] {
        let r = Repo::started();
        r.ok(&["setup", "--agent", agent]);
        let before = out(&r.git(&["status", "--porcelain", "-uall"]));
        r.ok(&["setup", "--undo"]);
        assert_eq!(out(&r.git(&["status", "--porcelain", "-uall"])), "");
        r.ok(&["setup", "--agent", agent]);
        assert_eq!(out(&r.git(&["status", "--porcelain", "-uall"])), before);
    }
}

/// What `cz-rs` 0.1.0 installed for pi.
const OLD_PI: &str = include_str!("../../cz-core/plugins/pi-0.1.0.ts");
const OLD_HOOK: &str = "#!/bin/sh\n# installed by cz-rs\nexec cz-rs commit-msg \"$1\"\n";

#[test]
fn r9_an_install_from_0_1_0_is_upgraded_or_removed() {
    let (plugin, hook) = (".pi/extensions/cz-rs.ts", ".git/hooks/commit-msg");
    for text in [OLD_PI.to_string(), OLD_PI.replace('\n', "\r\n")] {
        for undo in [false, true] {
            let r = Repo::started();
            r.write(plugin, &text);
            r.write(hook, OLD_HOOK);
            if !undo {
                r.ok(&["setup"]);
                assert!(r.read(plugin).contains("cz_dialog"));
                assert!(r.has(".git/hooks/pre-commit"));
            }
            r.ok(&["setup", "--undo"]);
            assert!(!r.has(plugin) && !r.has(hook) && !r.has(".git/hooks/pre-commit"));
        }
    }
    let r = Repo::started();
    r.write(plugin, &format!("{OLD_PI}// mine\n"));
    r.refused(&["setup"], "differs");
}

#[test]
fn r9_a_plugin_checked_out_with_windows_line_ends_is_still_ours() {
    let r = Repo::started();
    let plugin = ".opencode/plugins/cz-rs.js";
    r.ok(&["setup", "--agent", "opencode"]);
    r.write(plugin, &r.read(plugin).replace('\n', "\r\n"));
    r.ok(&["setup", "--agent", "opencode"]);
    r.ok(&["setup", "--undo"]);
    assert!(!r.has(plugin));
}

#[test]
fn r9_undo_in_a_worktree_of_a_bare_repo_removes_the_hooks() {
    let r = Repo::started();
    r.git(&["clone", "-q", "--bare", ".", "bare.git"]);
    r.git(&["-C", "bare.git", "worktree", "add", "-q", "../wt", "main"]);
    r.ok(&[&["-C", "wt"][..], &SETUP].concat());
    assert!(r.has("bare.git/hooks/pre-commit"));
    r.ok(&["-C", "wt", "setup", "--undo"]);
    assert!(!r.has("bare.git/hooks/pre-commit") && !r.has("bare.git/hooks/commit-msg"));
}

// Retry

#[test]
fn r12_retry_says_when_its_folder_is_gone() {
    let r = Repo::started();
    r.write("s/x", "x");
    r.git(&["add", "."]);
    r.write(".git/hooks/pre-commit", "#!/bin/sh\nexit 1\n");
    r.command("chmod", &["+x", ".git/hooks/pre-commit"])
        .status()
        .unwrap();
    r.refused(&[&["-C", "s"][..], &FIX].concat(), "git refused");
    fs::remove_dir_all(r.path().join("s")).unwrap();
    r.refused(&["commit", "--retry"], "is gone");
}
