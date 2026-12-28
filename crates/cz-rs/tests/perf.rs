//! Counts git processes, because starting them is most of what a command costs.
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::TempDir;

fn repo() -> TempDir {
    let dir = TempDir::new().unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "user.name", "T"],
        &["config", "user.email", "t@example.com"],
    ] {
        let mut git = Command::new("git");
        assert!(git.args(args).current_dir(&dir).status().unwrap().success());
    }
    dir
}

/// Runs `cz-rs` and returns how many git processes it started.
fn spawned(dir: &Path, args: &[&str], input: &str) -> usize {
    let trace = dir.join(".git/trace");
    let _ = fs::remove_file(&trace);
    let mut child = Command::new(env!("CARGO_BIN_EXE_cz-rs"))
        .args(args)
        .current_dir(dir)
        .env("HOME", dir.join("no-home"))
        .env_remove("XDG_CONFIG_HOME")
        .env("GIT_TRACE2_EVENT", &trace)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let text = fs::read_to_string(&trace).unwrap_or_default();
    text.matches(r#""event":"start""#).count()
}

#[test]
fn the_agent_hook_starts_no_git_for_commands_that_are_not_ours() {
    let dir = repo();
    for command in ["ls -la", "git status", "git commit -m x"] {
        let input = serde_json::json!({"tool_input": {"command": command}}).to_string();
        assert_eq!(spawned(dir.path(), &["agent-hook"], &input), 0, "{command}");
    }
    let ours = r#"{"tool_input":{"command":"cz-rs commit --type fix --subject x"}}"#;
    assert!(spawned(dir.path(), &["agent-hook"], ours) > 0);
}
