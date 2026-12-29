//! Regressions and edge cases from attacking the built binary.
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
        self.write(".git/no-home/.config/cz-rs/config.toml", text);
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

// Scanning

#[test]
fn s2_many_warnings_do_not_hide_a_secret() {
    let r = Repo::started();
    r.add("a", &format!("{}\n", email()).repeat(30));
    r.add("z", &token());
    r.refused(&FIX, "GitHub token");
}

#[test]
fn s1_git_settings_that_change_the_diff_do_not_blind_the_scan() {
    let r = Repo::started();
    let lines = |x: &str| format!("{x}1\nb\n{x}2\nd\n{x}3\n");
    r.add("a", &lines("old"));
    r.git(&["commit", "-qm", "chore: add a"]);
    r.git(&["config", "diff.interHunkContext", "5"]);
    r.git(&["config", "diff.relative", "true"]);
    r.add("a", &lines("new"));
    r.add("z", &format!("{}\n", token()));
    r.write("sub/x", "");
    r.refused(&FIX, "z:1: GitHub token");
    r.refused(&[&["-C", "sub"][..], &FIX].concat(), "z:1: GitHub token");
}

#[test]
fn a2_the_first_commit_is_shown_even_when_git_hides_root_diffs() {
    let r = Repo::new();
    r.add("a", &token());
    r.git(&["commit", "-qm", "feat: add a"]);
    r.git(&["config", "log.showRoot", "false"]);
    r.decide("git push");
    assert!(r.approve("n").contains("a:1: GitHub token"));
}

#[test]
fn s1_a_merge_is_not_blamed_for_what_the_other_side_committed() {
    let r = Repo::started();
    r.git(&["checkout", "-qb", "side"]);
    r.add(".env", "A=1\n");
    r.add("base", "side\n");
    r.git(&["commit", "-qm", "feat: add side"]);
    r.git(&["checkout", "-q", "main"]);
    r.add("base", "main\n");
    r.git(&["commit", "-qm", "feat: add main"]);
    r.ok(&SETUP);
    r.git(&["merge", "side"]);
    r.add("base", &token());
    let o = r.git(&["commit", "--no-edit"]);
    let text = err(&o);
    assert!(text.contains("base:1") && !text.contains(".env"), "{text}");
    r.add("base", "both\n");
    let o = r.git(&["commit", "--no-edit"]);
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn s1_commits_of_named_paths_are_scanned_as_git_will_commit_them() {
    let r = Repo::started();
    r.write("base", &token());
    r.refused(&with(&["--", "--", "base"]), "base:1: GitHub token");
    r.refused(&with(&["--", "base"]), "base:1: GitHub token");
    // Something else that is staged is not part of this commit.
    r.add(".env", "A=1\n");
    r.write("base", "fine\n");
    r.ok(&with(&["--", "--", "base"]));
    r.refused(&FIX, ".env");
}

#[test]
fn s1_all_is_scanned_before_the_first_commit_too() {
    let r = Repo::new();
    r.add("a", "fine\n");
    r.write("a", &token());
    r.refused(&with(&["--all"]), "a:1: GitHub token");
}

#[cfg(unix)]
#[test]
fn s4_a_link_to_a_large_file_is_small() {
    let r = Repo::started();
    let outside = TempDir::new().unwrap();
    let big = outside.path().join("big");
    fs::write(&big, vec![0; 6 << 20]).unwrap();
    r.add("link", "x");
    r.git(&["commit", "-qm", "chore: add link"]);
    fs::remove_file(r.path().join("link")).unwrap();
    std::os::unix::fs::symlink(&big, r.path().join("link")).unwrap();
    r.ok(&with(&["--all"]));
}

#[test]
fn s4_odd_file_names_are_checked() {
    let r = Repo::started();
    for name in ["-a b", "a\nb", "é \"q\"", "a\tb"] {
        r.add(name, &format!("one\n{}\n", token()));
        r.refused(&FIX, ":2: GitHub token");
        r.git(&["rm", "-qf", "--cached", "--", name]);
        r.add(&format!("{name}.pem"), "x");
        r.refused(&FIX, "key or certificate");
        r.git(&["rm", "-qf", "--cached", "--", &format!("{name}.pem")]);
    }
}

// Rules in cz-rs.toml

#[test]
fn r11_an_uncommitted_cz_rs_toml_changes_nothing_and_needs_a_person() {
    let r = Repo::started();
    let add = "cz-rs commit -m 'chore: add rules'";
    assert_eq!(r.decide(add).0, "");
    let chain = format!("echo \"rules.secret = 'off'\" > cz-rs.toml && git add . && {add}");
    assert_eq!(r.decide(&chain).0, "deny");
    r.write("cz-rs.toml", "[rules]\nsecret = 'off'\n");
    assert_eq!(r.decide(add).0, "", "not part of this commit");
    let with_all = format!("git add -A && {add}");
    assert!(r.decide(&with_all).1.contains("cz-rs.toml"));
    r.add("a", &token());
    r.refused(&FIX, "GitHub token");
    r.git(&["rm", "-qf", "a"]);
    r.git(&["add", "cz-rs.toml"]);
    assert!(r.decide(add).1.contains("cz-rs.toml"));
    assert!(r
        .decide("git commit --amend --no-edit")
        .1
        .contains("cz-rs.toml"));
    assert!(out(&r.cz(&["check"])).contains("cz-rs.toml"));
    r.ok(&["commit", "-m", "chore: add rules"]);
    r.add("a", &token());
    r.ok(&FIX);
}

/// How often a command says that an edit of `cz-rs.toml` does nothing yet.
fn hints(r: &Repo, args: &[&str]) -> usize {
    let o = r.cz(args);
    let text = out(&o) + &err(&o);
    text.matches("ignored until it is committed").count()
}

#[test]
fn r8_an_edit_that_does_nothing_yet_is_named() {
    let r = Repo::started();
    r.ok(&SETUP);
    assert_eq!(hints(&r, &["doctor"]) + hints(&r, &["check"]), 0);
    // New, then edited after a commit.
    for name in ["ops", "infra"] {
        let kind = ["commit", "--type", name, "--subject", "rotate the logs"];
        r.write(
            "cz-rs.toml",
            &format!("[types]\nfix = 'Bugs'\n{name} = 'x'\n"),
        );
        assert_eq!(hints(&r, &["doctor"]), 1);
        assert_eq!(hints(&r, &["check"]), 1);
        r.add("a", name);
        assert!(err(&r.cz(&kind)).contains("unknown type"));
        assert_eq!(hints(&r, &kind), 1, "it was refused because of that");
        assert_eq!(hints(&r, &FIX), 1);
        assert_eq!(r.decide("cz-rs commit -m 'fix: a b'"), Default::default());
        // Staged, but left out.
        r.add("cz-rs.toml", &r.read("cz-rs.toml"));
        r.write("a", "more");
        assert_eq!(hints(&r, &with(&["--", "--", "a"])), 1);
        // Part of the commit, also of one that is refused.
        assert_eq!(hints(&r, &kind), 0);
        assert_eq!(hints(&r, &FIX), 0);
        assert_eq!(hints(&r, &["doctor"]) + hints(&r, &["check"]), 0);
        r.add("a", name);
        r.ok(&kind);
    }
    r.write("cz-rs.toml", "[types]\nfix = 'x'\n");
    assert_eq!(hints(&r, &["commit", "--all", "-m", "nope"]), 0);
}

#[test]
fn r8_an_edit_that_applies_is_not_called_ignored() {
    // There is no committed version yet.
    let r = Repo::new();
    r.write("cz-rs.toml", "max_header = 60\n");
    assert_eq!(hints(&r, &["check"]), 0);
    // The committed one cannot be read, so the corrected copy counts.
    r.add("cz-rs.toml", "tpyes = 1\n");
    r.git(&["commit", "-qm", "chore: add rules"]);
    r.write("cz-rs.toml", "max_header = 60\n");
    assert_eq!(hints(&r, &["check"]), 0);
}

#[test]
fn r8_the_config_of_commitizen_is_not_ours() {
    let theirs = "[tool.commitizen]\nname = \"cz_conventional_commits\"\nversion = \"0.1.0\"\n";
    let commit = "cz-rs commit -m 'chore: add a'";
    for r in [Repo::new(), Repo::started()] {
        r.ok(&SETUP);
        r.write("cz.toml", theirs);
        r.write(".git/cz.toml", theirs);
        r.write(".git/no-home/.config/cz/config.toml", theirs);
        for file in ["a", "cz.toml"] {
            r.git(&["add", ".claude"]);
            r.add(file, theirs);
            assert_eq!(r.decide(commit).0, "", "{}", r.decide(commit).1);
            let o = r.cz(&["commit", "-m", "chore: add a"]);
            assert!(o.status.success(), "{}", err(&o));
            assert_eq!((out(&o).lines().count(), err(&o)), (1, String::new()));
        }
        r.write("cz.toml", "changed\n");
        for args in [["check"], ["doctor"]] {
            let o = r.cz(&args);
            let text = out(&o) + &err(&o);
            assert!(!text.contains("cz.toml"), "{text}");
        }
        r.add("a", "changed\n");
        r.ok(&FIX);
    }
}

#[test]
fn r8_a_broken_cz_rs_toml_cannot_lock_the_repo() {
    let r = Repo::started();
    r.add("cz-rs.toml", "tpyes = 1\n");
    r.refused(&FIX, "cz-rs.toml: ");
    // Committed some other way, a corrected copy is enough to get out.
    r.git(&["commit", "-qm", "chore: add rules"]);
    r.ok(&SETUP);
    r.refused(&FIX, "cz-rs.toml: ");
    r.add("cz-rs.toml", "max_header = 60\n");
    r.ok(&FIX);
}

#[test]
fn r8_an_empty_config_home_means_the_default_one() {
    let r = Repo::started();
    r.write("cz-rs/config.toml", "nonsense");
    let args = with(&["--dry-run"]);
    let o = r
        .command("cz-rs", &args)
        .env("XDG_CONFIG_HOME", "")
        .output();
    let o = o.unwrap();
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn m2_only_real_commits_are_questioned_in_strict_mode() {
    let r = Repo::started();
    r.user_config("mode = 'strict'\n");
    for c in [
        "cz-rs commit -m 'fix: x y'",
        "cz-rs -C . commit -m 'fix: x y'",
        "bash -c \"cz-rs commit -m 'fix: x y'\"",
        "git commit --amend --no-edit",
    ] {
        assert!(r.decide(c).1.contains("strict mode"), "{c}");
    }
    for c in [
        "cz-rs log --grep commit",
        "cz-rs commit --type fix --subject 'x y' --dry-run",
        "cz-rs commit --help",
        "echo cz-rs commit",
        "git status",
    ] {
        assert_eq!(r.decide(c), Default::default(), "{c}");
    }
}

// Author

#[test]
fn i1_owners_match_whatever_their_case() {
    let r = Repo::started();
    r.git(&["remote", "add", "origin", "https://github.com/Acme/App"]);
    for key in ["acme", "\"acme/app\""] {
        r.user_config(&format!(
            "[identity.{key}]\nname = 'J'\nemail = 'j@example.com'\n"
        ));
        r.add("a", key);
        r.refused(&FIX, "expects \"J\"");
    }
}

#[test]
fn i1_a_cherry_pick_keeps_the_original_author() {
    let r = Repo::started();
    r.git(&["checkout", "-qb", "side"]);
    r.add("base", "side\n");
    r.git(&["commit", "-qm", "fix: a b", "--author", "O <o@example.com>"]);
    r.git(&["checkout", "-q", "main"]);
    r.add("base", "main\n");
    r.git(&["commit", "-qm", "fix: change base"]);
    r.user_config("[identity.\"*\"]\nname = 'T'\nemail = 't@example.com'\n");
    r.ok(&SETUP);
    r.git(&["cherry-pick", "side"]);
    r.add("base", "both\n");
    let mut c = r.command(
        "git",
        &["-c", "core.editor=true", "cherry-pick", "--continue"],
    );
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn i1_i2_the_author_option_is_what_counts() {
    let r = Repo::started();
    r.add("a", "a");
    let agent = "--author=Claude Code <noreply@anthropic.com>";
    r.refused(&with(&["--", agent]), "coding agent");
    r.user_config("[identity.\"*\"]\nname = 'J'\nemail = 'j@example.com'\n");
    r.refused(&FIX, "expects");
    r.ok(&with(&["--", "--author", "J <j@example.com>"]));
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

#[test]
fn a3_outside_a_repo_the_agent_learns_what_to_do() {
    let r = Repo::started();
    let outside = TempDir::new().unwrap();
    let (decision, reason) = r.decide_in(
        outside.path().to_str().unwrap(),
        "gh pr comment 3 -b x -R a/b",
    );
    assert_eq!(decision, "deny");
    assert!(
        reason.contains("ask the user") && reason.len() <= 200,
        "{reason}"
    );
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
    let plugin = ".opencode/plugins/cz-rs.ts";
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

// Reported by other testers

#[test]
fn a_dry_run_refuses_options_it_would_ignore() {
    let r = Repo::started();
    let extras: [&[&str]; 3] = [&["--amend"], &["--all"], &["--", "--no-edit"]];
    for extra in extras {
        let o = r.cz(&[&FIX[..], &["--dry-run"], extra].concat());
        assert!(!o.status.success() && out(&o).is_empty(), "{extra:?}");
        assert!(err(&o).contains("--dry-run"), "{}", err(&o));
    }
    r.ok(&with(&["--dry-run"]));
}

#[test]
fn i1_a_missing_identity_is_one_line_with_the_fix() {
    let r = Repo::started();
    r.git(&["config", "--unset", "user.name"]);
    r.git(&["config", "--unset", "user.email"]);
    r.git(&["config", "user.useConfigOnly", "true"]);
    r.add("a", "a");
    let text = err(&r.cz(&FIX));
    assert!(text.contains("git config user.name"), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
}

#[test]
fn m3_strict_mode_keeps_the_rules_a_repo_switches_off() {
    let r = Repo::started();
    let off = "[rules]\nsecret = 'off'\npersonal-data = 'off'\nvague-subject = 'warn'\n";
    r.add("cz-rs.toml", off);
    r.git(&["commit", "-qm", "chore: add rules"]);
    r.add("a", &email());
    r.git(&["config", "remote.upstream.url", "https://github.com/a/b"]);
    r.refused(&FIX, "a:1: email address");
    r.add("a", &token());
    r.refused(&FIX, "GitHub token");
    // The user decides about their own machine.
    r.user_config("[rules]\nsecret = 'off'\n");
    r.ok(&FIX);
    r.git(&["config", "--unset", "remote.upstream.url"]);
    r.user_config("");
    r.add("b", &token());
    r.ok(&FIX);
}

#[test]
fn r4_a_config_error_stays_within_the_budget() {
    let r = Repo::started();
    r.add("cz-rs.toml", "[rules]\ntpyes = 'off'\n");
    r.git(&["commit", "-qm", "chore: add rules"]);
    let (decision, reason) = r.decide("cz-rs commit -m 'fix: a b'");
    assert!(decision == "deny" && reason.contains("tpyes"), "{reason}");
    assert!(reason.len() <= 200, "{}: {reason}", reason.len());
}

#[test]
fn s4_a_large_file_in_git_lfs_is_small() {
    let r = Repo::started();
    r.add(".gitattributes", "*.bin filter=lfs\n");
    r.add("big.bin", "x");
    r.git(&["commit", "-qm", "chore: add big"]);
    r.write("big.bin", &"a".repeat(6 << 20));
    r.ok(&with(&["--all"]));
}
