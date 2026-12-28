//! Runs the built binary against real repositories. Test names start with the spec requirement.
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Repo(TempDir::new().unwrap());
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.name", "T"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(self.path())
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("HOME", self.path().join("no-home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_cz-rs"), args)
            .output()
            .unwrap()
    }
    fn git(&self, args: &[&str]) -> Output {
        self.command("git", args).output().unwrap()
    }
    fn stage(&self, name: &str) {
        fs::write(self.path().join(name), name).unwrap();
        self.git(&["add", name]);
    }
    fn log(&self) -> String {
        out(&self.git(&["log", "--format=%B"]))
    }
    fn hook(&self, input: &str) -> String {
        let mut child = self
            .command(env!("CARGO_BIN_EXE_cz-rs"), &["agent-hook"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        out(&child.wait_with_output().unwrap())
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

#[test]
fn r1_invalid_message_creates_no_commit() {
    let r = Repo::new();
    r.stage("a");
    let o = r.cz(&["commit", "--type", "feature", "--subject", "add login"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("use one of:"), "{}", err(&o));
    assert_eq!(r.log(), "");
}

#[test]
fn r1_nothing_staged_says_what_to_run() {
    let o = Repo::new().cz(&["commit", "--type", "feat", "--subject", "add login"]);
    assert!(err(&o).contains("git add"), "{}", err(&o));
}

#[test]
fn r2_never_waits_without_a_terminal() {
    let r = Repo::new();
    r.stage("a");
    for args in [&["commit"][..], &["commit", "--type", "feat"], &[]] {
        assert!(err(&r.cz(args)).contains("required without a terminal"));
    }
}

#[test]
fn r3_r4_success_is_one_short_line() {
    let r = Repo::new();
    r.stage("a");
    let o = r.cz(&[
        "commit",
        "--type",
        "feat",
        "--scope",
        "api",
        "--subject",
        "add login",
        "--body",
        "Why.",
        "--breaking",
        "v1 is gone",
        "--closes",
        "#12",
    ]);
    let (text, header) = (out(&o), "feat(api)!: add login");
    assert!(
        text.starts_with("ok ") && text.ends_with(header),
        "{text} {}",
        err(&o)
    );
    assert_eq!(text.lines().count(), 1);
    assert!(text.len() <= header.len() + 120 && err(&o).is_empty());
    assert_eq!(
        r.log(),
        format!("{header}\n\nWhy.\n\nBREAKING CHANGE: v1 is gone\nCloses #12")
    );
}

#[test]
fn r1_failed_commit_can_be_retried() {
    let r = Repo::new();
    r.stage("a");
    let hook = r.path().join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\necho broken; exit 1\n").unwrap();
    r.command("chmod", &["+x", hook.to_str().unwrap()])
        .status()
        .unwrap();
    let o = r.cz(&["commit", "--type", "fix", "--subject", "close the socket"]);
    assert!(
        err(&o).contains("broken") && err(&o).contains("--retry"),
        "{}",
        err(&o)
    );
    fs::remove_file(hook).unwrap();
    assert!(r.cz(&["commit", "--retry"]).status.success());
    assert_eq!(r.log(), "fix: close the socket");
    assert!(err(&r.cz(&["commit", "--retry"])).contains("no failed commit"));
}

#[test]
fn r4_r6_agent_hook_denies_briefly_and_allows_quietly() {
    let r = Repo::new();
    for c in [
        "git commit -m x",
        "git push -f",
        "git reset --hard",
        "git clean -f",
    ] {
        let input = serde_json::json!({"tool_input": {"command": c}}).to_string();
        let v: serde_json::Value = serde_json::from_str(&r.hook(&input)).unwrap();
        let v = &v["hookSpecificOutput"];
        assert_eq!(v["permissionDecision"], "deny");
        assert!(v["permissionDecisionReason"].as_str().unwrap().len() <= 200);
    }
    assert_eq!(r.hook(r#"{"tool_input":{"command":"git status"}}"#), "");
    assert!(r.hook("not json").contains("deny"));
}

#[test]
fn r5_r7_git_hook_cleans_and_checks_direct_commits() {
    let r = Repo::new();
    assert!(r.cz(&["setup", "--agent", "claude"]).status.success());
    r.stage("a");
    assert!(!r.git(&["commit", "-m", "fixed stuff"]).status.success());
    let ai = "feat: add login\n\nCo-Authored-By: Claude <noreply@anthropic.com>";
    assert!(r.git(&["commit", "-m", ai]).status.success());
    assert_eq!(r.log(), "feat: add login");
    r.stage("b");
    assert!(r.git(&["commit", "--fixup", "HEAD"]).status.success());
}

#[test]
fn r8_repo_config_applies_and_typos_name_the_file() {
    let r = Repo::new();
    r.stage("a");
    fs::write(r.path().join("cz.toml"), "[types]\nops = 'Operations'\n").unwrap();
    let args = [
        "commit",
        "--type",
        "ops",
        "--subject",
        "rotate logs",
        "--dry-run",
    ];
    assert_eq!(out(&r.cz(&args)), "ops: rotate logs");
    fs::write(r.path().join("cz.toml"), "tpyes = 1\n").unwrap();
    assert!(err(&r.cz(&args)).contains("cz.toml"));
}

#[test]
fn r9_setup_is_idempotent_and_undo_restores() {
    let r = Repo::new();
    let settings = r.path().join(".claude/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let original = "{\n  \"model\": \"x\",\n  \"hooks\": {\n    \"Stop\": []\n  }\n}\n";
    fs::write(&settings, original).unwrap();
    r.cz(&["setup", "--agent", "claude"]);
    let first = fs::read_to_string(&settings).unwrap();
    assert!(first.contains("cz-rs agent-hook") && first.contains("\"model\""));
    r.cz(&["setup", "--agent", "claude"]);
    assert_eq!(fs::read_to_string(&settings).unwrap(), first);
    assert!(r.cz(&["setup", "--undo"]).status.success());
    assert_eq!(fs::read_to_string(&settings).unwrap(), original);
    assert!(!r.path().join(".git/hooks/commit-msg").exists());
}

#[test]
fn passthrough_keeps_git_output_and_exit_code() {
    let r = Repo::new();
    assert_eq!(out(&r.cz(&["rev-parse", "--is-inside-work-tree"])), "true");
    assert_eq!(
        r.cz(&["rev-parse", "--verify", "nope"]).status.code(),
        Some(128)
    );
}

const FIX: [&str; 5] = ["commit", "--type", "fix", "--subject", "correct the parser"];

fn with(extra: &[&'static str]) -> Vec<&'static str> {
    [&FIX[..], extra].concat()
}

impl Repo {
    fn started() -> Self {
        let r = Self::new();
        r.stage("base");
        assert!(r
            .cz(&["commit", "--type", "chore", "--subject", "start project"])
            .status
            .success());
        r
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap()
    }
    fn hook_file(&self, name: &str, text: &str) {
        self.write(name, text);
        self.command("chmod", &["+x", name]).status().unwrap();
    }
    /// Runs `args` with a failing pre-commit hook, then removes the hook.
    fn fail(&self, args: &[&str]) {
        self.hook_file(".git/hooks/pre-commit", "#!/bin/sh\nexit 1\n");
        assert!(!self.cz(args).status.success());
        fs::remove_file(self.path().join(".git/hooks/pre-commit")).unwrap();
    }
    fn count(&self) -> String {
        out(&self.git(&["rev-list", "--count", "HEAD"]))
    }
}

#[test]
fn retry_replays_the_original_options() {
    let r = Repo::started();
    r.stage("a");
    r.stage("b");
    r.fail(&with(&["--", "--", "a"]));
    assert!(r.cz(&["commit", "--retry"]).status.success());
    assert_eq!(
        out(&r.git(&["show", "--format=", "--name-only", "HEAD"])),
        "a"
    );
    r.fail(&with(&["--amend"]));
    assert!(r.cz(&["commit", "--retry"]).status.success());
    assert_eq!(r.count(), "2");
}

#[test]
fn retry_never_uses_a_stale_message() {
    let r = Repo::started();
    r.stage("a");
    r.fail(&FIX);
    r.cz(&["commit", "--type", "nope", "--subject", "something else"]);
    assert!(err(&r.cz(&["commit", "--retry"])).contains("no failed commit"));
    r.fail(&FIX);
    r.git(&["commit", "-m", "chore: commit by hand"]);
    r.stage("b");
    let e = err(&r.cz(&["commit", "--retry"]));
    assert!(
        e.contains("HEAD has moved") && e.contains("correct the parser"),
        "{e}"
    );
}

#[test]
fn r3_no_ok_line_without_a_commit() {
    let r = Repo::started();
    r.stage("a");
    let o = r.cz(&with(&["--", "--dry-run"]));
    assert!(!o.status.success() && out(&o).is_empty(), "{}", out(&o));
}

#[test]
fn a_merge_resolved_to_our_side_can_be_committed() {
    let r = Repo::started();
    r.git(&["checkout", "-qb", "side"]);
    r.stage("a");
    r.git(&["commit", "-qm", "feat: add side"]);
    r.git(&["checkout", "-q", "main"]);
    r.git(&[
        "merge",
        "-q",
        "--no-commit",
        "--no-ff",
        "-s",
        "ours",
        "side",
    ]);
    let o = r.cz(&FIX);
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn r7_squash_merges_pass_the_git_hook() {
    let r = Repo::started();
    r.git(&["checkout", "-qb", "side"]);
    r.stage("a");
    r.git(&["commit", "-qm", "feat: add side"]);
    r.git(&["checkout", "-q", "main"]);
    assert!(r.cz(&["setup", "--agent", "claude"]).status.success());
    r.git(&["merge", "-q", "--squash", "side"]);
    let o = r.git(&["commit", "--no-edit"]);
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn accepts_a_whole_message_with_m() {
    let r = Repo::started();
    r.stage("a");
    let o = r.cz(&["commit", "-m", "fix(api): correct the parser", "-m", "Why."]);
    assert!(o.status.success(), "{}", err(&o));
    assert!(r.log().starts_with("fix(api): correct the parser\n\nWhy."));
    r.stage("b");
    assert!(!r.cz(&["commit", "-m", "fixed stuff"]).status.success());
}

#[test]
fn closes_accepts_other_repos_and_urls() {
    let r = Repo::started();
    let o = r.cz(&with(&[
        "--dry-run",
        "--closes",
        "7",
        "--closes",
        "o/r#12",
        "--closes",
        "https://x.y/1",
    ]));
    assert!(
        out(&o).ends_with("Closes #7\nCloses o/r#12\nCloses https://x.y/1"),
        "{}",
        out(&o)
    );
}

#[test]
fn git_global_options_and_help_reach_git() {
    let r = Repo::started();
    let inside = ["rev-parse", "--is-inside-work-tree"];
    for first in [
        &["-C", "."][..],
        &["-c", "a.b=c"],
        &["--no-pager"],
        &["--git-dir=.git"],
    ] {
        assert_eq!(out(&r.cz(&[first, &inside].concat())), "true", "{first:?}");
    }
    r.write("sub/f", "f");
    r.git(&["add", "."]);
    assert!(r.cz(&[&["-C", "sub"][..], &FIX].concat()).status.success());
}

#[cfg(unix)]
#[test]
fn passthrough_dies_from_a_closed_pipe_like_git() {
    let r = Repo::started();
    r.write("big", &"line\n".repeat(200_000));
    r.git(&["add", "big"]);
    let script = "cz-rs cat-file -p :big | head -n1 >/dev/null; echo ${PIPESTATUS[0]}";
    assert_eq!(
        out(&r.command("bash", &["-c", script]).output().unwrap()),
        "141"
    );
}

#[test]
fn a_background_process_in_a_hook_does_not_block() {
    let r = Repo::started();
    r.stage("a");
    r.hook_file(".git/hooks/post-commit", "#!/bin/sh\nsleep 5 &\n");
    let start = std::time::Instant::now();
    assert!(r.cz(&FIX).status.success());
    assert!(start.elapsed().as_secs() < 3);
}

#[test]
fn r9_foreign_or_edited_hooks_are_kept_and_the_agent_hook_is_installed() {
    for text in [
        "#!/bin/sh\n# mine\n",
        "#!/bin/sh\n# installed by cz-rs\n./mine\n",
    ] {
        let r = Repo::started();
        r.hook_file(".git/hooks/commit-msg", text);
        let o = r.cz(&["setup", "--agent", "claude"]);
        assert!(
            !o.status.success() && err(&o).contains("|| exit 1"),
            "{}",
            err(&o)
        );
        assert!(r.read(".claude/settings.json").contains("cz-rs agent-hook"));
        r.cz(&["setup", "--undo"]);
        assert_eq!(r.read(".git/hooks/commit-msg"), text);
    }
    let r = Repo::started();
    let edited = "#!/bin/sh\ncz-rs commit-msg \"$1\" || exit 1\n./mine\n";
    r.hook_file(".git/hooks/commit-msg", edited);
    assert!(r.cz(&["setup", "--agent", "claude"]).status.success());
    r.cz(&["setup", "--undo"]);
    assert_eq!(r.read(".git/hooks/commit-msg"), edited);
}

#[test]
fn r9_husky_repos_get_the_agent_hook_and_a_working_line() {
    let r = Repo::started();
    r.git(&["config", "core.hooksPath", ".husky/_"]);
    let e = err(&r.cz(&["setup", "--agent", "claude"]));
    assert!(
        e.contains(".husky/commit-msg") && e.contains("|| exit 1"),
        "{e}"
    );
    assert!(r.read(".claude/settings.json").contains("cz-rs agent-hook"));
    r.write(".husky/commit-msg", "cz-rs commit-msg \"$1\" || exit 1\n");
    assert!(r.cz(&["setup", "--agent", "claude"]).status.success());
}

#[test]
fn r9_undo_touches_only_our_entry() {
    let r = Repo::started();
    let original = "{\n    \"n\": 123456789012345678901234567890,\n    \"hooks\": {\n        \"PreToolUse\": [\n            {\n                \"matcher\": \"Edit\"\n            }\n        ]\n    }\n}\n";
    r.write(".claude/settings.json", original);
    assert!(r.cz(&["setup", "--agent", "claude"]).status.success());
    r.git(&["config", "core.hooksPath", "/elsewhere"]);
    assert!(r.cz(&["setup", "--undo"]).status.success());
    assert_eq!(r.read(".claude/settings.json"), original);
    assert!(!r.path().join(".git/hooks/commit-msg").exists());
}

#[cfg(unix)]
#[test]
fn r9_never_writes_through_a_link_out_of_the_repo() {
    let r = Repo::started();
    let outside = TempDir::new().unwrap();
    let _ = fs::remove_dir_all(r.path().join(".git/hooks"));
    std::os::unix::fs::symlink(outside.path(), r.path().join(".git/hooks")).unwrap();
    assert!(!r.cz(&["setup", "--agent", "claude"]).status.success());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn setup_refuses_when_hooks_could_not_find_cz_rs() {
    let r = Repo::started();
    let mut c = r.command(env!("CARGO_BIN_EXE_cz-rs"), &["setup", "--agent", "claude"]);
    let o = c.env("PATH", "/usr/bin:/bin").output().unwrap();
    assert!(err(&o).contains("not on your PATH"), "{}", err(&o));
    assert!(!r.path().join(".claude").exists());
}

#[test]
fn r7_verbose_commit_survives_a_diff_that_is_not_utf8() {
    let r = Repo::started();
    r.cz(&["setup", "--agent", "claude"]);
    fs::write(r.path().join("latin"), b"caf\xe9\n").unwrap();
    r.git(&["add", "latin"]);
    let editor = "sh -c 'printf \"feat: add menu\\n\\nGenerated with Claude Code\\n\" | cat - \"$1\" > t && cat t > \"$1\"' x";
    let o = r
        .command("git", &["commit", "-v"])
        .env("GIT_EDITOR", editor)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&r.git(&["log", "-1", "--format=%B"])), "feat: add menu");
}

#[test]
fn r7_comment_lines_follow_git() {
    let r = Repo::started();
    r.cz(&["setup", "--agent", "claude"]);
    r.stage("a");
    // With -m git keeps lines that start with #, so this would be the real header.
    assert!(!r.git(&["commit", "-m", "# random notes"]).status.success());
    r.git(&["config", "core.commentChar", ";"]);
    let editor = "sh -c 'printf \"; note\\nfeat: add menu\\n\" > \"$1\"' x";
    let o = r
        .command("git", &["commit"])
        .env("GIT_EDITOR", editor)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn r7_continuing_a_cherry_pick_keeps_the_original_message() {
    let r = Repo::started();
    r.git(&["checkout", "-qb", "side"]);
    r.write("base", "side");
    r.git(&["commit", "-qam", "Rewrite upstream"]);
    r.git(&["checkout", "-q", "main"]);
    r.write("base", "main");
    r.git(&["commit", "-qam", "fix: change base"]);
    r.cz(&["setup", "--agent", "claude"]);
    r.git(&["cherry-pick", "side"]);
    r.write("base", "both");
    r.git(&["add", "base"]);
    let mut c = r.command("git", &["cherry-pick", "--continue"]);
    let o = c.env("GIT_EDITOR", "true").output().unwrap();
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn r13_every_agent_gets_a_hook_and_undo_removes_all() {
    let r = Repo::started();
    let files = [
        ".claude/settings.json",
        ".codex/hooks.json",
        ".opencode/plugins/cz-rs.js",
        ".pi/extensions/cz-rs.ts",
    ];
    let all = ["claude", "codex", "opencode", "pi"]
        .map(|a| ["--agent", a])
        .concat();
    let install = [&["setup"][..], &all].concat();
    for _ in 0..2 {
        let o = r.cz(&install);
        assert!(o.status.success(), "{}", err(&o));
        assert!(files.iter().all(|f| r.read(f).contains("cz-rs")));
    }
    assert!(r.cz(&["setup", "--undo"]).status.success());
    assert!(files.iter().all(|f| !r.path().join(f).exists()));
}

#[test]
fn r13_setup_finds_agents_and_keeps_edited_plugins() {
    let r = Repo::started();
    r.write(".pi/keep", "");
    assert!(out(&r.cz(&["setup"])).contains("git pi"));
    assert!(!r.path().join(".claude").exists());
    r.write(".pi/extensions/cz-rs.ts", "// mine");
    assert!(err(&r.cz(&["setup"])).contains("differs"));
    r.cz(&["setup", "--undo"]);
    assert_eq!(r.read(".pi/extensions/cz-rs.ts"), "// mine");
    assert!(err(&r.cz(&["setup", "--agent", "vim"])).contains("claude, codex, opencode, pi"));
}

#[test]
fn accepts_text_that_starts_with_a_dash() {
    let r = Repo::started();
    let list = r.cz(&with(&[
        "--dry-run",
        "--body",
        "- one\n- two",
        "--breaking",
        "-x is gone",
    ]));
    assert!(
        out(&list).ends_with("- one\n- two\n\nBREAKING CHANGE: -x is gone"),
        "{}",
        err(&list)
    );
    let o = r.cz(&["commit", "--dry-run", "-m", "feat: add g", "-m", "- add g"]);
    assert_eq!(out(&o), "feat: add g\n\n- add g", "{}", err(&o));
    let o = r.cz(&[
        "commit",
        "--dry-run",
        "--type",
        "fix",
        "--subject",
        "-Wall breaks the build",
    ]);
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn r12_retry_runs_in_the_original_directory() {
    let r = Repo::started();
    r.write("x", "outer");
    r.write("s/x", "inner");
    r.git(&["add", "."]);
    r.fail(&[&["-C", "s"][..], &FIX, &["--", "--", "x"]].concat());
    assert!(r.cz(&["commit", "--retry"]).status.success());
    assert_eq!(
        out(&r.git(&["show", "--format=", "--name-only", "HEAD"])),
        "s/x"
    );
}

#[test]
fn r7_a_merge_may_have_its_own_message() {
    let r = Repo::started();
    r.git(&["checkout", "-qb", "side"]);
    r.stage("a");
    r.git(&["commit", "-qm", "feat: add side"]);
    r.git(&["checkout", "-q", "main"]);
    r.cz(&["setup", "--agent", "claude"]);
    let o = r.git(&["merge", "--no-ff", "side", "-m", "Integrate side"]);
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn r9_undo_in_a_linked_worktree_keeps_the_shared_hook() {
    let r = Repo::started();
    r.git(&["worktree", "add", "-q", "wt"]);
    r.cz(&["setup", "--agent", "claude"]);
    r.cz(&["-C", "wt", "setup", "--agent", "claude"]);
    let o = r.cz(&["-C", "wt", "setup", "--undo"]);
    assert!(
        out(&o).contains("kept") && o.status.success(),
        "{} {}",
        out(&o),
        err(&o)
    );
    assert!(!r.path().join("wt/.claude/settings.json").exists());
    assert!(r.path().join(".git/hooks/commit-msg").exists());
    r.cz(&["setup", "--undo"]);
    assert!(!r.path().join(".git/hooks/commit-msg").exists());
}

#[test]
fn r9_undo_says_which_edited_plugin_it_kept() {
    let r = Repo::started();
    r.write(".opencode/plugins/cz-rs.js", "// mine");
    let text = out(&r.cz(&["setup", "--undo"]));
    assert!(text.contains("kept .opencode/plugins/cz-rs.js"), "{text}");
}

/// Each input is small enough that a failure stays harmless even where `ulimit -v` does nothing.
#[test]
fn r6_agent_hook_stays_small_on_long_commands() {
    let r = Repo::new();
    for part in [
        "find -exec ",
        "sudo ",
        "bash -c ",
        "eval ",
        "$(",
        "$'",
        "echo \"a\" ",
        "cat <<A\n",
        "git -c a=b ",
        "a; ",
    ] {
        let command = part.repeat(5_000);
        let input = serde_json::json!({ "tool_input": { "command": command } }).to_string();
        fs::write(r.path().join("input"), input).unwrap();
        let script = "ulimit -v 262144 2>/dev/null; ulimit -t 10; exec cz-rs agent-hook <input";
        let o = r.command("sh", &["-c", script]).output().unwrap();
        assert!(o.status.success(), "{part:?}: {} {}", o.status, err(&o));
    }
}
