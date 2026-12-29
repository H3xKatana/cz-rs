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
    questions(dir, args, input).len()
}

/// Runs `cz-rs` and returns the arguments of each git process it started.
fn questions(dir: &Path, args: &[&str], input: &str) -> Vec<String> {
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
    let events = text.lines().map(|l| serde_json::from_str(l).unwrap());
    let starts = events.filter(|e: &serde_json::Value| e["event"] == "start");
    starts.map(|e| e["argv"].to_string()).collect()
}

/// `cz-rs commit` is left out: it looks at `HEAD` and the index again on purpose, once it is its
/// turn to commit.
#[test]
fn one_command_asks_git_nothing_twice() {
    let dir = repo();
    stage(dir.path(), "a", b"a");
    fs::write(dir.path().join(".git/message"), "feat: add a").unwrap();
    let hook = |command: &str| serde_json::json!({"tool_input": {"command": command}}).to_string();
    let commit = hook("cz-rs commit --type fix --subject x");
    for (args, input) in [
        (&["pre-commit"][..], ""),
        (&["commit-msg", ".git/message"], ""),
        (&["agent-hook"], &commit),
    ] {
        let all = questions(dir.path(), args, input);
        let mut once = all.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(all.len(), once.len(), "{args:?}: {all:#?}");
        let folders = ["--show-toplevel", "-git-dir", "--git-common-dir"];
        let folders = |a: &&String| folders.iter().any(|f| a.contains(f));
        assert_eq!(all.iter().filter(folders).count(), 1, "{args:?}: {all:#?}");
    }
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

fn stage(dir: &Path, name: &str, text: &[u8]) {
    fs::write(dir.join(name), text).unwrap();
    add(dir, name);
}

fn add(dir: &Path, name: &str) {
    let mut git = Command::new("git");
    git.args(["--literal-pathspecs", "add", "-f", "--", name])
        .current_dir(dir);
    assert!(git.status().unwrap().success());
}

/// Whether the check passed, and what it printed.
fn pre_commit(dir: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cz-rs"))
        .arg("pre-commit")
        .current_dir(dir)
        .env("HOME", dir.join("no-home"))
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), text)
}

#[test]
fn a_commit_with_many_files_starts_no_more_git_than_one_file() {
    let dir = repo();
    stage(dir.path(), "a", b"a");
    let one = spawned(dir.path(), &["pre-commit"], "");
    for i in 0..30 {
        stage(dir.path(), &format!("b {i}"), b"b");
    }
    assert_eq!(spawned(dir.path(), &["pre-commit"], ""), one);
}

#[test]
fn a_large_file_is_found_next_to_any_other_name() {
    let large = vec![0; 5 * 1024 * 1024 + 1];
    for other in ["a b", "missing", "line\nbreak"] {
        let dir = repo();
        stage(dir.path(), other, b"a");
        stage(dir.path(), "z large", &large);
        let (_, text) = pre_commit(dir.path());
        assert_eq!(text.trim(), "error: z large: larger than 5 MB", "{other:?}");
    }
}

#[test]
fn every_ignored_file_is_named_whatever_its_name_or_number() {
    for more in [0, 2_000] {
        let dir = repo();
        stage(dir.path(), ".gitignore", b"*.out\n!keep.out\n");
        for name in ["a b.out", "[x]*.out", "keep.out", "plain"] {
            stage(dir.path(), name, b"a");
        }
        for i in 0..more {
            fs::write(dir.path().join(format!("file{i}")), "a").unwrap();
        }
        add(dir.path(), ".");
        let (code, text) = pre_commit(dir.path());
        let mut lines: Vec<_> = text.lines().collect();
        lines.sort_unstable();
        let expected =
            ["[x]*.out", "a b.out"].map(|f| format!("warning: {f}: listed in .gitignore"));
        assert_eq!(
            (code, lines),
            (true, expected.iter().map(String::as_str).collect())
        );
    }
}
