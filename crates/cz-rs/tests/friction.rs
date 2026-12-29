//! What the tool costs the people and agents who use it: refusals that say how to go on, and
//! questions asked once.
mod common;

use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

struct Repo(TempDir);

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

impl Repo {
    fn new() -> Self {
        // A short path: with the long temp folder of macOS a refusal names no folder.
        let short = Path::new("/tmp").canonicalize().unwrap();
        let r = Repo(TempDir::new_in(short).unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.name", "T"]);
        r.git(&["config", "user.email", "t@example.com"]);
        r.stage("base");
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
    fn git(&self, args: &[&str]) -> Output {
        self.command("git", args).output().unwrap()
    }
    fn try_cz(&self, args: &[&str]) -> Output {
        self.command("cz-rs", args).output().unwrap()
    }
    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        let o = self.try_cz(args);
        assert!(o.status.success(), "{args:?}: {}", err(&o));
        out(&o)
    }
    #[track_caller]
    fn refused(&self, args: &[&str]) -> String {
        let o = self.try_cz(args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", out(&o));
        err(&o)
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn stage(&self, name: &str) {
        self.write(name, name);
        self.git(&["add", name]);
    }
    fn user_config(&self, text: &str) {
        self.write(".git/no-home/.config/cz-rs/config.toml", text);
    }
    fn message(&self) -> String {
        out(&self.git(&["log", "-1", "--format=%B"]))
    }
    /// The decision and reason of the agent hook, for an event with these extra fields.
    fn decide(&self, command: &str, extra: Value) -> (String, String) {
        let mut event = json!({"cwd": self.path(), "tool_input": {"command": command}});
        let fields = event.as_object_mut().unwrap();
        fields.extend(extra.as_object().unwrap().clone());
        let mut hook = self.command("cz-rs", &["agent-hook"]);
        let hook = hook.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = hook.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(event.to_string().as_bytes()).unwrap();
        drop(input);
        let text = out(&child.wait_with_output().unwrap());
        let answer: Value = serde_json::from_str(&text).unwrap_or_default();
        let get = |key: &str| {
            let value = &answer["hookSpecificOutput"][key];
            value.as_str().unwrap_or_default().to_string()
        };
        (get("permissionDecision"), get("permissionDecisionReason"))
    }
    fn approve(&self, key: &str) -> String {
        let command = |program: &str, args: &[&str]| self.command(program, args);
        common::answer(command, &["approve"], "Allow this once?", key)
    }
}

fn claude() -> Value {
    json!({"hook_event_name": "PreToolUse"})
}

// Refusals

#[test]
fn a_refused_message_needs_only_its_correction() {
    let r = Repo::new();
    r.stage("a");
    let long = format!("correct {} in the parser", "x".repeat(50));
    let e = r.refused(&[
        "commit",
        "--type",
        "ui",
        "--subject",
        &long,
        "--body",
        "Why.",
        "--closes",
        "3",
    ]);
    assert_eq!(e.lines().count(), 3, "{e}");
    assert!(
        e.contains("Cut 9, the part from here: \"he parser\""),
        "{e}"
    );
    assert!(
        e.ends_with(
            "cz-rs commit --retry --type fix --scope ui --subject \"<at most 63 characters>\""
        ),
        "{e}"
    );
    // What was right does not have to be sent again, also after a second refusal.
    let e = r.refused(&["commit", "--retry", "--type", "fix", "--scope", "ui"]);
    assert!(!e.contains("unknown type") && e.contains("Cut 9,"), "{e}");
    r.ok(&["commit", "--retry", "--subject", "correct x in the parser"]);
    assert_eq!(
        r.message(),
        "fix(ui): correct x in the parser\n\nWhy.\n\nCloses #3"
    );
}

#[test]
fn a_message_without_a_type_needs_only_the_type() {
    let r = Repo::new();
    r.stage("a");
    let e = r.refused(&["commit", "-m", "Correct the login redirect", "-m", "Why."]);
    assert!(e.starts_with("error: header is not"), "{e}");
    assert!(
        e.contains("Try: fix: Correct the login redirect (the type is a guess"),
        "{e}"
    );
    assert!(e.ends_with("cz-rs commit --retry --type fix"), "{e}");
    r.ok(&["commit", "--retry", "--type", "docs"]);
    assert_eq!(r.message(), "docs: Correct the login redirect\n\nWhy.");
}

#[test]
fn a_retry_replaces_the_body_and_keeps_the_footers() {
    let r = Repo::new();
    r.stage("a");
    r.refused(&[
        "commit",
        "--type",
        "nope",
        "--subject",
        "x y",
        "--body",
        "Old.",
        "--closes",
        "3",
    ]);
    r.ok(&["commit", "--retry", "--type", "fix", "--body", "New."]);
    assert_eq!(r.message(), "fix: x y\n\nNew.\n\nCloses #3");
}

#[test]
fn a_refused_file_needs_only_a_retry() {
    let r = Repo::new();
    r.stage("a");
    r.stage("b.pem");
    let e = r.refused(&["commit", "--type", "fix", "--subject", "x y"]);
    assert!(e.ends_with("Fix it, then run: cz-rs commit --retry"), "{e}");
    r.git(&["rm", "-qf", "--cached", "b.pem"]);
    r.ok(&["commit", "--retry"]);
    assert_eq!(r.message(), "fix: x y");
}

#[test]
fn a_dry_run_offers_no_retry() {
    let r = Repo::new();
    for args in [&["-m", "x y"][..], &["--type", "nope", "--subject", "x y"]] {
        let e = r.refused(&[&["commit", "--dry-run"], args].concat());
        assert!(!e.contains("--retry"), "{e}");
    }
}

// Messages

#[test]
fn long_body_lines_are_wrapped() {
    let r = Repo::new();
    r.stage("a");
    let long = "word ".repeat(40);
    let code = format!("```\n{long}x\n```");
    let body = format!("{long}end\n\n{code}");
    r.ok(&[
        "commit",
        "--type",
        "fix",
        "--subject",
        "x y",
        "--body",
        &body,
    ]);
    let message = r.message();
    assert!(message.contains(&code), "{message}");
    let prose = message.split("```").next().unwrap();
    assert!(prose.lines().count() > 3, "{message}");
    assert!(prose.lines().all(|l| l.len() <= 72), "{message}");
}

#[test]
fn refs_mentions_an_issue_without_closing_it() {
    let r = Repo::new();
    let text = r.ok(&[
        "commit",
        "--dry-run",
        "--type",
        "fix",
        "--subject",
        "x y",
        "--refs",
        "12",
        "--refs",
        "o/r#3",
        "--closes",
        "7",
    ]);
    assert_eq!(text, "fix: x y\n\nCloses #7\nRefs #12\nRefs o/r#3");
}

#[test]
fn commit_options_work_without_the_word_commit() {
    let r = Repo::new();
    r.write("base", "changed");
    r.ok(&["-am", "fix: change the base"]);
    assert_eq!(r.message(), "fix: change the base");
    // An amend without a message keeps the one there is.
    r.stage("a");
    r.ok(&["--amend"]);
    assert_eq!(r.message(), "fix: change the base");
    assert_eq!(out(&r.git(&["rev-list", "--count", "HEAD"])), "2");
    assert!(out(&r.git(&["show", "--format=", "--name-only", "HEAD"])).contains('a'));
    let e = r.refused(&["-a"]);
    assert!(e.contains("--type and --subject are required"), "{e}");
}

#[test]
fn every_commit_option_is_known_to_the_guard() {
    let r = Repo::new();
    let help = r.ok(&["commit", "--help"]);
    let options = help.lines().filter(|l| l.trim_start().starts_with('-'));
    let names = options.flat_map(|l| l.split([' ', ',']).filter(|w| w.starts_with('-')));
    let ours: Vec<_> = names.filter(|n| !["-h", "--help"].contains(n)).collect();
    assert!(ours.contains(&"--refs") && ours.contains(&"-a"), "{ours:?}");
    for name in ours {
        assert!(cz_core::guard::is_commit_option(name), "{name}");
    }
}

#[test]
fn the_command_and_the_hook_accept_the_same_messages() {
    let r = Repo::new();
    r.ok(&["setup", "--agent", "claude"]);
    let both = |message: &str| {
        let ours = r.try_cz(&["commit", "-m", message, "--", "--allow-empty"]);
        let git = r.git(&["commit", "--allow-empty", "-m", message]);
        assert_eq!(
            ours.status.success(),
            git.status.success(),
            "{message}: {} {}",
            err(&ours),
            err(&git)
        );
        ours.status.success()
    };
    for message in [
        "fix: x y",
        "Merge branch 'side'",
        "Merge main into side",
        "Revert \"fix: x y\"\n\nThis reverts commit 1.",
        "Reapply \"fix: x y\"",
        "fixup! fix: x y",
        "squash! fix: x y",
    ] {
        assert!(both(message), "{message}");
        assert_eq!(r.message(), message);
    }
    for message in [
        "Merge the two parsers",
        "Revert the change",
        "fixed it",
        "ui: x y",
    ] {
        assert!(!both(message), "{message}");
    }
    // While a merge is open, any wording goes.
    r.git(&["checkout", "-qb", "side"]);
    r.stage("s");
    r.git(&["commit", "-qm", "feat: add side"]);
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--no-commit", "--no-ff", "side"]);
    r.ok(&["commit", "-m", "Integrate the side"]);
    assert_eq!(r.message(), "Integrate the side");
}

// Questions

#[test]
fn one_answer_covers_the_actions_it_lists() {
    let r = Repo::new();
    let first = "git push origin main";
    let second = "gh pr comment 3 --body 'one\ntwo'";
    for command in [first, second] {
        let (decision, reason) = r.decide(command, json!({}));
        assert_eq!(decision, "deny");
        assert!(
            reason.contains("Try them all first") && reason.len() <= 200,
            "{reason}"
        );
    }
    let shown = r.approve("y");
    for part in [
        "these 2 things",
        "1.",
        first,
        "2.",
        "one",
        "two",
        "covers all 2",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    // In any order, each once, and nothing else.
    assert_eq!(r.decide(second, json!({})).0, "");
    assert_eq!(r.decide(first, json!({})).0, "");
    for command in [first, second, "git push"] {
        assert_eq!(r.decide(command, json!({})).0, "deny", "{command}");
    }
}

#[test]
fn a_set_ends_with_its_answer_and_with_its_commit() {
    let r = Repo::new();
    let ask = |command: &str| r.decide(command, json!({})).0;
    ask("git push");
    ask("npm publish");
    assert!(r.approve("n").contains("ok refused"));
    assert!(r.ok(&["approve"]).contains("nothing is waiting"));
    // A new request after the answer drops what was not used.
    ask("git push");
    ask("npm publish");
    r.approve("y");
    assert_eq!(ask("cargo publish"), "deny");
    assert_eq!(ask("git push"), "deny");
    // A set never outlives its commit.
    r.approve("y");
    r.git(&["commit", "-q", "--allow-empty", "-m", "fix: x y"]);
    assert_eq!(ask("git push"), "deny");
    let shown = r.approve("n");
    assert!(
        shown.contains("to do this") && !shown.contains("cargo publish"),
        "{shown}"
    );
}

#[test]
fn a_set_stays_readable() {
    let r = Repo::new();
    for number in 1..=9 {
        r.decide(&format!("gh pr comment {number} -b x"), json!({}));
    }
    // A corrected text takes the place of the first one.
    r.decide("gh pr comment 9 -b x\necho corrected", json!({}));
    r.decide("gh pr comment 9 -b x\necho again", json!({}));
    let shown = r.approve("n");
    assert!(
        shown.contains("these 5 things") && shown.contains("again"),
        "{shown}"
    );
    assert!(
        !shown.contains("corrected") && !shown.contains("comment 4"),
        "{shown}"
    );
}

#[test]
fn agents_running_at_once_each_use_their_own_part_of_a_set() {
    let r = Repo::new();
    let commands: Vec<_> = (1..=5).map(|n| format!("gh pr comment {n} -b x")).collect();
    for command in &commands {
        r.decide(command, json!({}));
    }
    r.approve("y");
    std::thread::scope(|s| {
        let all: Vec<_> = commands
            .iter()
            .map(|c| s.spawn(|| r.decide(c, json!({})).0))
            .collect();
        for answer in all {
            assert_eq!(answer.join().unwrap(), "");
        }
    });
}

#[test]
fn a_chain_asks_once_and_names_every_action() {
    let r = Repo::new();
    let chain = "cz-rs commit -m 'fix: x y' && git push && gh pr comment 3 -b x";
    let (decision, reason) = r.decide(chain, claude());
    assert_eq!(decision, "ask");
    assert_eq!(
        reason,
        "cz-rs: this commits, then pushes to a remote, then posts publicly under your name."
    );
    // Without a dialog the same chain also needs one answer.
    assert_eq!(r.decide(chain, json!({})).0, "deny");
    r.approve("y");
    assert_eq!(r.decide(chain, json!({})).0, "");
    // A push does not hide that the commit changes the rules.
    r.write("cz-rs.toml", "max_header = 90\n");
    r.git(&["add", "cz-rs.toml"]);
    let (_, reason) = r.decide(chain, claude());
    assert!(
        reason.contains("changes the rules in cz-rs.toml, then pushes"),
        "{reason}"
    );
}

#[test]
fn a_push_before_cz_pr_would_ask_twice() {
    let r = Repo::new();
    for command in [
        "git push -u origin x && cz-rs pr --tested x",
        "bash -c 'git push; cz-rs ship'",
    ] {
        let (decision, reason) = r.decide(command, claude());
        assert_eq!(decision, "deny", "{command}");
        assert!(
            reason.contains("leave out `git push`") && reason.len() <= 200,
            "{reason}"
        );
    }
    assert_eq!(r.decide("cz-rs pr --tested x", claude()).0, "");
    assert_eq!(r.decide("git push && cz-rs watch", claude()).0, "ask");
    r.user_config("[rules]\napproval = 'off'\n");
    assert_eq!(r.decide("git push && cz-rs pr --tested x", claude()).0, "");
}

// Subagents

#[test]
fn a_subagent_leaves_publishing_to_the_main_agent() {
    let r = Repo::new();
    let claude =
        json!({"hook_event_name": "PreToolUse", "agent_id": "a1", "agent_type": "Explore"});
    let codex = json!({"hook_event_name": "PreToolUse", "turn_id": "t", "agent_id": "a1"});
    for event in [claude.clone(), codex] {
        for command in [
            "git push",
            "gh issue comment 3 -b x",
            "cz-rs pr --tested x",
            "cz-rs issue bug --title x",
            "cz-rs commit -m 'fix: x y' && git push && cz-rs stack submit",
        ] {
            let (decision, reason) = r.decide(command, event.clone());
            assert_eq!(decision, "deny", "{command}");
            assert!(
                reason.ends_with("Ask the main agent to do this."),
                "{reason}"
            );
            assert!(reason.len() <= 200 && !reason.contains('\n'), "{reason}");
        }
        for command in [
            "cz-rs commit -m 'fix: x y'",
            "gh pr view 3",
            "cz-rs watch",
            "ls",
        ] {
            assert_eq!(r.decide(command, event.clone()).0, "", "{command}");
        }
    }
    // `claude --agent x` has a type and no id: it is the main agent.
    let main = json!({"hook_event_name": "PreToolUse", "agent_type": "x"});
    assert_eq!(r.decide("git push", main).0, "ask");
    // A repo cannot switch this off, the user can.
    r.write("cz-rs.toml", "[rules]\nsubagent-publish = 'off'\n");
    r.git(&["add", "cz-rs.toml"]);
    r.git(&["commit", "-qm", "chore: add rules"]);
    assert_eq!(r.decide("git push", claude.clone()).0, "deny");
    r.user_config("[rules]\nsubagent-publish = 'warn'\n");
    let (decision, reason) = r.decide("git push", claude.clone());
    assert!(
        decision == "ask" && reason.contains("a subagent asks"),
        "{reason}"
    );
    assert_eq!(r.decide("cz-rs pr --tested x", claude.clone()).0, "");
    r.user_config("[rules]\nsubagent-publish = 'off'\n");
    let (decision, reason) = r.decide("git push", claude.clone());
    assert!(
        decision == "ask" && !reason.contains("subagent"),
        "{reason}"
    );
    r.user_config("[rules]\napproval = 'off'\n");
    assert_eq!(r.decide("git push", claude).0, "");
}

// Plain git commits

impl Repo {
    fn hooked() -> Self {
        let r = Repo::new();
        r.ok(&["setup", "--agent", "claude"]);
        r
    }
    /// Runs a command line as an agent would, if the hook lets it.
    fn agent(&self, command: &str) -> Result<Output, String> {
        match self.decide(command, claude()) {
            (decision, _) if decision.is_empty() => {
                Ok(self.command("sh", &["-c", command]).output().unwrap())
            }
            (_, reason) => Err(reason),
        }
    }
}

#[test]
fn a_good_plain_commit_runs_and_the_hooks_check_it() {
    let r = Repo::hooked();
    let long = "git add -A && git commit -m \"$(cat <<'EOF'\nfix(api): close the socket\n\nIt leaked.\n\nCo-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>\nEOF\n)\"";
    r.write("a", "a");
    let o = r.agent(long).unwrap();
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(r.message(), "fix(api): close the socket\n\nIt leaked.");
    for command in [
        "git commit --allow-empty -m 'feat!: drop v1'",
        "git commit --allow-empty -F - <<'EOF'\ndocs: say why\nEOF",
        "git commit --allow-empty -m 'fixup! docs: say why'",
        "git -C . commit --allow-empty -am 'fix: a b'",
    ] {
        assert!(r.agent(command).unwrap().status.success(), "{command}");
    }
    // What the guard cannot see, the hooks refuse.
    r.stage("k.pem");
    let o = r.agent("git commit -m 'fix: a b'").unwrap();
    assert!(
        !o.status.success() && err(&o).contains("k.pem"),
        "{}",
        err(&o)
    );
}

#[test]
fn a_bad_plain_commit_comes_back_corrected() {
    let r = Repo::hooked();
    let long = format!("git commit -m 'fix(api): {}'", "word ".repeat(20));
    for (command, line) in [
        (
            "git commit -m 'ui: align it'",
            "cz-rs commit --type fix --scope ui --subject \"align it\"",
        ),
        (
            "git commit -m 'Add the login' -m Why.",
            "cz-rs commit --type <type> --subject \"Add the login\" --body \"<why>\"",
        ),
        (
            "git commit -m 'fix(api): wip'",
            "cz-rs commit --type fix --scope api --subject \"<what changed>\"",
        ),
        (
            &long,
            "cz-rs commit --type fix --scope api --subject \"<at most 62 characters>\"",
        ),
        (
            "git commit -m 'ui: say \"hi\"'",
            "--subject \"<same subject>\"",
        ),
        ("git commit", "cz-rs commit --type <type> [--scope"),
    ] {
        let reason = r.agent(command).unwrap_err();
        assert!(
            reason.starts_with("Commit through cz-rs. Run: "),
            "{reason}"
        );
        assert!(reason.contains(line), "{command}: {reason}");
        let chained = r.agent(&format!("git add . && {command}")).unwrap_err();
        assert!(chained.starts_with("Nothing ran, redo"), "{chained}");
        assert!(chained.len() <= 200, "{}: {chained}", chained.len());
    }
}

#[test]
fn a_plain_commit_needs_hooks_that_run() {
    let good = "git commit --allow-empty -m 'fix: a b'";
    let r = Repo::new();
    assert!(r
        .agent(good)
        .unwrap_err()
        .contains("hooks may not run here"));
    r.ok(&["setup", "--agent", "claude"]);
    r.write("sub/x", "");
    // It chose our rules and has no hooks.
    let unhooked = Repo::new();
    unhooked.stage("cz-rs.toml");
    unhooked.write("cz-rs.toml", "");
    let bare = unhooked.path().display();
    for command in [good, &format!("cd sub && {good}")] {
        assert!(r.agent(command).unwrap().status.success(), "{command}");
    }
    for command in [
        format!("cd {bare} && {good}"),
        format!("git -C {bare} commit --allow-empty -m 'fix: a b'"),
        format!("bash -c \"cd {bare}; {good}\""),
        format!("git config core.hooksPath /dev/null && {good}"),
        format!("rm .git/hooks/pre-commit; {good}"),
        format!("cz-rs setup --undo; {good}"),
        format!("GIT_CONFIG_COUNT=1 {good}"),
        "git -c core.hooksPath=/dev/null commit -m 'fix: a b'".to_string(),
        format!("{good} --no-verify"),
    ] {
        let reason = r.agent(&command).unwrap_err();
        assert!(
            reason.contains("cz-rs commit") && reason.len() <= 200,
            "{command}: {reason}"
        );
    }
    r.command("chmod", &["-x", ".git/hooks/pre-commit"])
        .status()
        .unwrap();
    assert!(r
        .agent(good)
        .unwrap_err()
        .contains("hooks may not run here"));
}

#[test]
fn a_plain_commit_still_needs_a_person_where_cz_rs_commit_does() {
    let r = Repo::hooked();
    r.user_config("mode = 'strict'\n");
    let (decision, reason) = r.decide("git commit -m 'fix: a b'", claude());
    assert!(
        decision == "ask" && reason.contains("strict mode"),
        "{reason}"
    );
}

#[test]
fn an_edited_cz_rs_toml_asks_only_where_it_is_committed() {
    let r = Repo::hooked();
    r.write("cz-rs.toml", "max_header = 90\n");
    r.write("src/a", "a");
    for command in [
        "git add src && git commit -m 'fix: a b'",
        "git add src/a && cz-rs commit -m 'fix: a b' && git status",
    ] {
        assert_eq!(r.decide(command, claude()), Default::default(), "{command}");
    }
    for command in [
        "git add . && git commit -m 'fix: a b'",
        "git add cz-rs.toml && cz-rs commit -m 'fix: a b'",
        "cz-rs commit -am 'fix: a b'",
        "cz-rs commit --retry",
    ] {
        let (decision, reason) = r.decide(command, claude());
        assert!(
            decision == "ask" && reason.contains("rules in cz-rs.toml"),
            "{command}: {reason}"
        );
    }
    r.git(&["add", "cz-rs.toml"]);
    assert_eq!(r.decide("cz-rs commit -m 'fix: a b'", claude()).0, "ask");
    r.git(&["commit", "-qm", "chore: add rules"]);
    r.write("cz-rs.toml", "max_header = 80\n");
    assert_eq!(r.decide("git commit -m 'fix: a b'", claude()).0, "");
    r.git(&["add", "cz-rs.toml"]);
    assert_eq!(r.decide("git commit -m 'fix: a b'", claude()).0, "ask");
}

#[test]
fn after_an_amend_the_named_commands_work() {
    let r = Repo::hooked();
    let remote = TempDir::new().unwrap();
    let url = remote.path().to_str().unwrap();
    r.git(&["init", "-q", "--bare", url]);
    r.git(&["remote", "add", "origin", url]);
    r.stage("a");
    r.git(&["commit", "-qm", "feat: add a"]);
    r.git(&["push", "-qu", "origin", "main"]);
    r.write("a", "changed");
    r.ok(&["commit", "-a", "--amend"]);
    assert!(!r.git(&["push"]).status.success());
    let (decision, reason) = r.decide("git push --force", claude());
    assert_eq!(decision, "deny");
    assert!(
        reason.contains("git reset --soft origin/<branch>") && reason.len() <= 200,
        "{reason}"
    );
    r.git(&["reset", "--soft", "origin/main"]);
    r.ok(&["commit", "-m", "fix: correct the text"]);
    assert!(r.git(&["push"]).status.success());
    assert_eq!(out(&r.git(&["show", "origin/main:a"])), "changed");
}

// Pause

#[test]
fn a_person_can_pause_the_guard_and_an_agent_cannot() {
    let r = Repo::new();
    let ask = |args: &[&str], key: &str| {
        let command = |program: &str, args: &[&str]| r.command(program, args);
        common::answer(command, args, "Pause the guard?", key)
    };
    let shown = ask(&["pause"], "y");
    assert!(shown.contains("git hooks are not active"), "{shown}");
    r.ok(&["setup", "--agent", "claude"]);
    assert!(r.refused(&["pause"]).contains("needs a person"));
    assert!(ask(&["pause"], "n").contains("nothing changed"));
    assert_eq!(r.decide("git push", claude()).0, "ask");
    let shown = ask(&["pause", "20m"], "y");
    assert!(shown.contains("ok paused for 20 minutes"), "{shown}");
    for command in ["git push --force", "git reset --hard", "gh pr create"] {
        assert_eq!(r.decide(command, claude()).0, "", "{command}");
    }
    let doctor = out(&r.try_cz(&["doctor"]));
    assert!(
        doctor.contains("guard is paused for 20 more minutes"),
        "{doctor}"
    );
    // What keeps the pause and the secret check safe goes on.
    for command in [
        "cz-rs pause 2h",
        "cz-rs approve",
        "git push --no-verify",
        "git reset --hard; git commit -m 'fix: a b' -n",
    ] {
        assert_eq!(r.decide(command, claude()).0, "deny", "{command}");
    }
    for command in ["cz-rs setup --undo", "cz-rs setup --global"] {
        assert_eq!(r.decide(command, claude()).0, "ask", "{command}");
    }
    // The pause is for this repo only.
    let other = Repo::new();
    let to = other.path().display();
    for command in [
        format!("pushd {to} && git reset --hard"),
        format!("git reset --hard && git -C {to} reset --hard"),
        "cd $T2 && git reset --hard".into(),
    ] {
        assert_eq!(r.decide(&command, claude()).0, "deny", "{command}");
    }
    r.stage("k.pem");
    let o = r.agent("git commit -m 'fix: a b'").unwrap();
    assert!(
        !o.status.success() && err(&o).contains("k.pem"),
        "{}",
        err(&o)
    );
    r.ok(&["pause", "--end"]);
    assert_eq!(r.decide("git push --force", claude()).0, "deny");
    // Over, or from a clock that was set back since.
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    for (from, until) in [(now - 99, now - 1), (now + 60, now + 600)] {
        r.write(".git/CZ_PAUSE", &format!("{from} {until}"));
        assert_eq!(r.decide("git push --force", claude()).0, "deny");
    }
}

#[test]
fn reading_cz_rs_toml_asks_nothing_and_writing_it_does() {
    let r = Repo::hooked();
    r.write("cz-rs.toml", "max_header = 90\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "chore: add rules"]);
    for step in [
        "cat cz-rs.toml",
        "ls cz-rs.toml",
        "git diff -- . ':!cz-rs.toml'",
    ] {
        let command = format!("{step}; git add -A; cz-rs commit -m 'fix: a b'");
        assert_eq!(r.decide(&command, claude()).0, "", "{command}");
    }
    let edit =
        "echo commit; sed -i s/9/1/ cz-rs.toml; git add cz-rs.toml; cz-rs commit -m 'fix: a b'";
    let (decision, reason) = r.decide(edit, claude());
    assert!(
        decision == "ask" && reason.contains("rules in cz-rs.toml"),
        "{reason}"
    );
}

#[test]
fn a_graphql_query_in_a_file_asks_only_when_it_changes_something() {
    let r = Repo::new();
    r.write(
        "read.graphql",
        "# no mutation\nquery { repository { mutationCount } }\n",
    );
    r.write("change.graphql", "query A { a }\nmutation B { b }\n");
    r.write("read.json", r#"{"query": "query { a }"}"#);
    r.write("change.json", r#"{"query": "mutation { a }"}"#);
    for (command, decision) in [
        ("gh api graphql -F query=@read.graphql", ""),
        ("gh api graphql -F query=@change.graphql", "ask"),
        ("gh api graphql -F query=@missing.graphql", ""),
        ("./make && gh api graphql -F query=@missing.graphql", "ask"),
        (
            "gh api graphql --paginate -f query=\"$(cat read.graphql)\"",
            "",
        ),
        ("gh api graphql -f query=\"$(cat change.graphql)\"", "ask"),
        ("gh api graphql -f query=\"$(./build)\"", "ask"),
        ("gh api graphql --input read.json", ""),
        ("gh api graphql --input change.json", "ask"),
        ("cat change.json | gh api graphql --input -", "ask"),
        ("cat read.json | gh api graphql --input -", ""),
        (
            "cat change.graphql > read.graphql; gh api graphql -F query=@read.graphql",
            "ask",
        ),
        (
            "cat <<'E' > new.graphql && gh api graphql -F query=@new.graphql\nquery { a }\nE",
            "",
        ),
        (
            "cat <<'E' > new.graphql && gh api graphql -F query=@new.graphql\nmutation { a }\nE",
            "ask",
        ),
        ("Q='query { a }'; gh api graphql -f query=\"$Q\"", ""),
        (
            "Q='mutation { a }'\ngh api graphql -f query=\"${Q}\"",
            "ask",
        ),
        ("gh api graphql -f query=\"$Q\"", "ask"),
        ("gh api graphql -f query='query { mutationCount }'", ""),
        ("gh api graphql -f query='mutation($a: Int) { b }'", "ask"),
        ("gh api repos/a/b --jq '-f'", ""),
        (
            "gh api graphql -F query=@read.graphql -F n=1 && git push",
            "ask",
        ),
    ] {
        assert_eq!(r.decide(command, claude()).0, decision, "{command}");
    }
}

// Commands that enter another repo

/// Ways to run a command of cz-rs or git in that folder.
fn entering(dir: &Path, program: &str, rest: &str) -> [String; 3] {
    let dir = dir.display();
    [
        format!("cd {dir} && {program} {rest}"),
        format!("{program} -C {dir} {rest}"),
        format!("(cd {dir}; true && {program} {rest})"),
    ]
}

#[test]
fn a_command_is_judged_by_the_repo_it_enters() {
    let (here, there) = (Repo::new(), Repo::new());
    let commit = "commit --type fix --subject 'add a thing'";
    there.write("cz-rs.toml", "mode = 'strict'\n");
    there.git(&["add", "-A"]);
    for command in entering(there.path(), "cz-rs", commit) {
        let (decision, reason) = here.decide(&command, claude());
        assert!(
            decision == "ask" && reason.contains("rules in cz-rs.toml"),
            "{command}: {reason}"
        );
    }
    there.git(&["commit", "-qm", "chore: add rules"]);
    for command in entering(there.path(), "cz-rs", commit) {
        let (decision, reason) = here.decide(&command, claude());
        assert!(
            decision == "ask" && reason.contains("strict mode"),
            "{command}: {reason}"
        );
        // The other way round, the strict repo has no say.
        let back = command.replace(
            there.path().to_str().unwrap(),
            here.path().to_str().unwrap(),
        );
        assert_eq!(there.decide(&back, claude()).0, "", "{back}");
    }
    // One strict repo is enough when a command commits in two, whichever comes first.
    let (a, b) = (here.path().display(), there.path().display());
    for (first, then) in [(&a, &b), (&b, &a)] {
        let command = format!("cd {first} && cz-rs {commit} && cd {then} && cz-rs {commit}");
        for repo in [&here, &there] {
            let (decision, reason) = repo.decide(&command, claude());
            assert!(
                decision == "ask" && reason.contains("strict mode"),
                "{command}: {reason}"
            );
        }
    }
    // After the subshell the command is back where it started.
    let command = format!("(cd {}; ls) && cz-rs {commit}", there.path().display());
    assert_eq!(here.decide(&command, claude()).0, "", "{command}");
    let r = Repo::hooked();
    let good = "commit -m 'fix: a b'";
    for command in entering(r.path(), "git", good) {
        assert_eq!(here.decide(&command, claude()).0, "", "{command}");
    }
}

#[test]
fn an_approval_belongs_to_the_repo_a_command_enters() {
    let codex = || json!({"turn_id": "t"});
    for form in 0..3 {
        let (here, there) = (Repo::new(), Repo::new());
        there.stage("theirs");
        there.git(&["commit", "-qm", "feat: only there"]);
        let command = &entering(there.path(), "git", "push")[form];
        let (decision, reason) = here.decide(command, codex());
        assert_eq!(decision, "deny");
        let named = format!("`cz-rs -C {} approve`", there.path().display());
        assert!(reason.contains(&named) && reason.len() <= 200, "{reason}");
        let shown = there.approve("y");
        assert!(shown.contains("feat: only there"), "{shown}");
        assert_eq!(here.decide(command, codex()).0, "", "{command}");
        assert_eq!(here.decide(command, codex()).0, "deny", "used once");
        there.approve("y");
        there.stage("later");
        there.git(&["commit", "-qm", "feat: added after the yes"]);
        assert_eq!(here.decide(command, codex()).0, "deny", "{command}");
    }
    // From a folder without a repo.
    let (nowhere, there) = (TempDir::new().unwrap(), Repo::new());
    let event = json!({"turn_id": "t", "cwd": nowhere.path()});
    let command = format!("cd {} && git push", there.path().display());
    let (_, reason) = there.decide(&command, event);
    assert!(reason.contains("approve`"), "{reason}");
}

// What an approval covers

#[test]
fn an_approval_covers_where_a_push_goes() {
    let codex = || json!({"turn_id": "t"});
    let r = Repo::new();
    r.git(&[
        "remote",
        "add",
        "origin",
        "https://me:hidden@git.example.com/a/b",
    ]);
    let command = "git push -u origin main";
    assert_eq!(r.decide(command, codex()).0, "deny");
    let shown = r.approve("y");
    assert!(
        shown.contains("remote origin: https://git.example.com/a/b"),
        "{shown}"
    );
    assert!(!shown.contains("hidden"), "{shown}");
    let elsewhere = "https://other.example.com/a/b";
    r.git(&["remote", "set-url", "--push", "origin", elsewhere]);
    assert_eq!(r.decide(command, codex()).0, "deny", "another address");
    assert!(r.approve("y").contains(elsewhere));
    r.git(&[
        "remote",
        "set-url",
        "origin",
        "https://git.example.com/fetch",
    ]);
    assert_eq!(r.decide(command, codex()).0, "", "a push does not go there");
}

#[test]
fn an_approval_covers_the_files_a_command_names() {
    let codex = || json!({"turn_id": "t"});
    let r = Repo::new();
    r.write("app.zip", "one");
    r.write("sub/n.md", "one");
    for (command, file) in [
        ("gh release create v1 -F sub/n.md", "sub/n.md"),
        ("gh release create v1 --notes-file=sub/n.md", "sub/n.md"),
        ("gh release upload v1 'app.zip#For Linux'", "app.zip"),
        ("cd sub && gh pr comment 1 --body-file n.md", "sub/n.md"),
        ("gh api repos/a/b/issues -F body=@sub/n.md", "sub/n.md"),
        ("gh api repos/a/b/issues --input sub/n.md", "sub/n.md"),
        ("cat sub/n.md | gh issue comment 1 -F -", "sub/n.md"),
        ("gh issue comment 1 -F - < sub/n.md", "sub/n.md"),
        ("gh pr comment 1 --body \"$(cat sub/n.md)\"", "sub/n.md"),
        ("cd sub && gh pr comment 1 -b \"$(< n.md)\"", "sub/n.md"),
    ] {
        r.write(file, "one");
        assert_eq!(r.decide(command, codex()).0, "deny", "{command}");
        let shown = r.approve("y");
        assert!(shown.contains(&format!("file {file}: content ")), "{shown}");
        r.write(file, "two");
        assert_eq!(r.decide(command, codex()).0, "deny", "{command}");
        r.write(file, "one");
        r.decide(command, codex());
        r.approve("y");
        // The same text again is no change.
        r.write(file, "one");
        assert_eq!(r.decide(command, codex()).0, "", "{command}");
    }
    // A file that was not there when the person looked.
    let command = "gh release create v1 -F late.md";
    r.decide(command, codex());
    r.approve("y");
    r.write("late.md", "x");
    assert_eq!(r.decide(command, codex()).0, "deny");
}

#[test]
fn an_approval_covers_the_commit_in_every_folder() {
    let codex = || json!({"turn_id": "t"});
    let (here, there) = (Repo::new(), Repo::new());
    let command = format!("git push && git -C {} push", there.path().display());
    here.decide(&command, codex());
    let shown = here.approve("y");
    assert!(shown.contains(" at "), "{shown}");
    there.stage("later");
    there.git(&["commit", "-qm", "feat: added after the yes"]);
    assert_eq!(here.decide(&command, codex()).0, "deny");
    here.approve("y");
    assert_eq!(here.decide(&command, codex()).0, "");
}

#[test]
fn an_agent_with_a_terminal_cannot_approve() {
    let r = Repo::new();
    r.decide("git push", json!({"turn_id": "t"}));
    let command = |program: &str, args: &[&str]| {
        let mut command = r.command(program, args);
        command.env("CLAUDECODE", "1");
        command
    };
    let shown = common::answer(command, &["approve"], "Allow this once?", "y");
    assert!(
        shown.contains("a person at a terminal that no agent"),
        "{shown}"
    );
    assert!(r.approve("y").contains("ok approved"));
}

// A folder that is not ours, or not clear

#[test]
fn a_repo_that_never_chose_cz_rs_takes_any_message() {
    let (r, fixture, nothing) = (Repo::hooked(), Repo::new(), TempDir::new().unwrap());
    let fixture = fixture.path().display();
    let nothing = nothing.path().display();
    for command in [
        format!("cd {fixture} && git add -A && git commit -qm init"),
        format!("git -C {fixture} commit -q --allow-empty -m init"),
        format!("cd {nothing} && git init -q && git commit --allow-empty -m init"),
        "mkdir -p t && cd t && git init -q && git commit -qm initial".into(),
        "D=$(mktemp -d); cd $D; git init -q; git -c user.name=t commit -qm base".into(),
        "cd \"$DIR\" && git commit -m init".into(),
    ] {
        assert_eq!(
            r.decide(&command, claude()),
            Default::default(),
            "{command}"
        );
    }
    assert_eq!(r.decide("git commit -m init", claude()).0, "deny");
    let empty = TempDir::new().unwrap();
    let event = json!({"cwd": empty.path()});
    let command = "git init -q && git commit --allow-empty -m init";
    assert_eq!(r.decide(command, event).0, "");
}

#[test]
fn a_good_plain_commit_runs_in_any_wording() {
    let r = Repo::hooked();
    let good = "git commit --allow-empty -m 'fix: a b'";
    r.write("sub/x", "");
    r.write("msg", "fix: from a file");
    for command in [
        "git commit --allow-empty -m 'docs: explain core.hooksPath and .git/hooks'".to_string(),
        format!("timeout 120 {good}"),
        format!("env GIT_COMMITTER_DATE='2020-01-01 00:00' {good}"),
        "git -c user.name=t commit --allow-empty -m 'fix: a b'".into(),
        format!("cd sub && cd \"$(git rev-parse --show-toplevel)\" && {good}"),
        format!("cd \"$PWD\" && {good}"),
        format!("bash -c \"{good}\""),
        "MSG='fix: a b'; git commit --allow-empty -m \"$MSG\"".into(),
        "git commit --allow-empty -F msg".into(),
        "git commit --allow-empty --fixup HEAD".into(),
    ] {
        if cfg!(target_os = "macos") && command.starts_with("timeout") {
            continue; // macOS has no such program.
        }
        assert!(r.agent(&command).unwrap().status.success(), "{command}");
    }
    // The hook still refuses what the guard could not read.
    let bad = r.agent("MSG=nonsense; git commit --allow-empty -m \"$MSG\"");
    assert!(!bad.unwrap().status.success());
}

#[test]
fn an_unclear_folder_is_said_and_never_approved() {
    let (here, there) = (Repo::hooked(), Repo::hooked());
    let to = there.path().display();
    for command in [
        "cd $T2 && git push".to_string(),
        format!("env -C {to} git push"),
        format!("git --git-dir={to}/.git push"),
        "cd missing && gh pr comment 1 -b x".into(),
    ] {
        let (decision, reason) = here.decide(&command, claude());
        assert!(
            decision == "ask" && reason.contains("Folder unclear"),
            "{command}: {reason}"
        );
        let (decision, reason) = here.decide(&command, json!({"turn_id": "t"}));
        assert!(
            decision == "deny" && reason.contains("fixed paths") && reason.len() <= 200,
            "{command}: {reason}"
        );
    }
    assert!(here.ok(&["approve"]).contains("nothing is waiting"));
    // Strict mode of the start repo asks about the commit too.
    let commit = "cd $T2 && git commit -m 'fix: a b'";
    assert_eq!(here.decide(commit, claude()).0, "");
    here.user_config("mode = 'strict'\n");
    assert_eq!(here.decide(commit, claude()).0, "ask");
}

#[test]
fn an_approval_to_push_covers_refs_that_are_not_checked_out() {
    let codex = || json!({"turn_id": "t"});
    let (r, remote) = (Repo::new(), TempDir::new().unwrap());
    let url = remote.path().to_str().unwrap();
    r.git(&["init", "-q", "--bare", url]);
    r.git(&["remote", "add", "origin", url]);
    r.git(&["push", "-q", "origin", "main"]);
    r.git(&["branch", "feat/x"]);
    // Commits on feat/x while main stays checked out.
    let commit = |subject: &str| {
        let tree = "feat/x^{tree}";
        let made = r.git(&["commit-tree", tree, "-p", "feat/x", "-m", subject]);
        r.git(&["update-ref", "refs/heads/feat/x", &out(&made)]);
    };
    for (at, command) in [
        "git push origin feat/x",
        "git push origin HEAD:main feat/x",
        "git push --all origin",
    ]
    .iter()
    .enumerate()
    {
        commit(&format!("feat: shown {at}"));
        assert_eq!(r.decide(command, codex()).0, "deny", "{command}");
        let shown = r.approve("y");
        assert!(shown.contains(&format!("feat: shown {at}")), "{shown}");
        commit("feat: added after the yes");
        assert_eq!(r.decide(command, codex()).0, "deny", "{command}");
        r.approve("y");
        assert_eq!(r.decide(command, codex()).0, "", "{command}");
    }
    r.git(&["tag", "v1"]);
    r.decide("git push --tags", codex());
    let shown = r.approve("y");
    assert!(shown.contains("all 1 tags"), "{shown}");
    r.git(&["tag", "v2"]);
    assert_eq!(r.decide("git push --tags", codex()).0, "deny");
}
