//! Usage counts, against the built binary. Every test has its own home folder.
mod common;

use cz_core::metrics::{Approval, Caller, Command as Counted, Commit, Hook, HookTime, Rule, Week};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// Everything private in the test repo carries this word.
const MARK: &str = "zqmarker";
const COMMIT: [&str; 5] = ["commit", "--type", "feat", "--subject", "add login"];
const HOOK: &str = r#"{"hook_event_name":"PreToolUse","tool_input":{"command":"ls"}}"#;

struct Place {
    all: TempDir,
}

impl Place {
    fn new() -> Self {
        let place = Self {
            all: TempDir::new().unwrap(),
        };
        fs::create_dir(place.home()).unwrap();
        fs::create_dir(place.repo()).unwrap();
        place.git(&["init", "-q", "-b", "main"]);
        place.git(&["config", "user.name", "T"]);
        place.git(&["config", "user.email", "t@example.com"]);
        place
    }
    fn home(&self) -> PathBuf {
        self.all.path().join("home")
    }
    fn repo(&self) -> PathBuf {
        self.all.path().join(format!("{MARK}-repo"))
    }
    fn store(&self) -> PathBuf {
        self.home().join(".local/state/cz-rs/metrics")
    }
    fn settings(&self, text: &str) {
        fs::create_dir_all(self.home().join(".config/cz-rs")).unwrap();
        fs::write(self.home().join(".config/cz-rs/metrics.toml"), text).unwrap();
    }
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = format!("{}:/usr/local/bin:/usr/bin:/bin", bin.display());
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.home())
            .stdin(Stdio::null());
        c
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.command("cz-rs", args).output().unwrap()
    }
    fn git(&self, args: &[&str]) -> Output {
        self.command("git", args).output().unwrap()
    }
    fn stage(&self, name: &str, text: &str) {
        fs::write(self.repo().join(name), text).unwrap();
        self.git(&["add", "-f", name]);
    }
    /// Counts of the current week, straight from the files.
    fn count(&self, label: &str) -> u64 {
        let file = self.store().join(Week::now().to_string()).join(label);
        fs::metadata(file).map_or(0, |m| m.len())
    }
    /// Puts counts into last week, which is the one that can be shared.
    fn last_week(&self, label: &str, count: usize) {
        let dir = self.store().join(Week::last().to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(label), ".".repeat(count)).unwrap();
    }
}

fn feed(mut command: Command, input: &str) -> Output {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn event(command: &str) -> String {
    serde_json::json!({ "tool_input": { "command": command } }).to_string()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

/// Every path and all content under a folder.
fn dump(dir: &Path, into: &mut String) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        *into += &format!("{}\n", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            dump(&entry.path(), into);
        } else {
            *into += &String::from_utf8_lossy(&fs::read(entry.path()).unwrap());
        }
    }
}

#[test]
fn u1_nothing_private_is_stored_or_shared() {
    let p = Place::new();
    let mail = format!("{MARK}@{MARK}.dev");
    p.git(&["config", "user.name", MARK]);
    p.git(&["config", "user.email", &mail]);
    p.git(&["checkout", "-qb", &format!("{MARK}-branch")]);
    let remote = format!("https://github.com/{MARK}/{MARK}.git");
    p.git(&["remote", "add", "origin", &remote]);
    p.cz(&["setup", "--agent", "claude"]);
    p.stage(&format!("{MARK}.txt"), MARK);
    // Refused by a rule, by the scanner, by git, then accepted.
    let subject = format!("add {MARK} login");
    let refused = p.cz(&[
        "commit",
        "--type",
        MARK,
        "--scope",
        MARK,
        "--subject",
        &subject,
    ]);
    assert_eq!(refused.status.code(), Some(1));
    let secret = ["gh", "p_", "a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN1q"].concat();
    p.stage(&format!("{MARK}.env"), &format!("{MARK}={secret}\n{mail}"));
    p.cz(&["commit", "--type", "feat", "--subject", &subject]);
    p.cz(&["check"]);
    p.git(&["rm", "-qf", "--cached", &format!("{MARK}.env")]);
    p.git(&["commit", "-qm", MARK]);
    let made = p.cz(&[
        "commit",
        "--type",
        "feat",
        "--scope",
        MARK,
        "--subject",
        &subject,
    ]);
    assert!(made.status.success(), "{}", err(&made));
    p.cz(&["log", MARK]);
    p.cz(&["pr", "--why", MARK, "--tested", MARK, "--title", MARK]);
    p.cz(&["issue", "bug", "--title", MARK]);
    p.cz(&["stack", "create", &format!("{MARK}-stack")]);
    p.cz(&["brief", MARK]);
    p.cz(&["-c", &format!("user.name={MARK}"), "status"]);
    for command in [
        "git commit -m",
        "git push origin",
        "gh pr create -t",
        "ls",
        "$(",
    ] {
        feed(
            p.command("cz-rs", &["agent-hook"]),
            &event(&format!("{command} {MARK}")),
        );
    }
    feed(p.command("cz-rs", &["agent-hook"]), MARK);
    let mut agent = p.command("cz-rs", &["check"]);
    agent.env("AI_AGENT", MARK).output().unwrap();

    // The store did see all of it.
    for label in [
        "refused.unknown-type",
        "refused.risky-file",
        "refused.raw-commit",
        "commit.after-retry",
        "command.git",
        "command.pr",
        "command.issue",
        "command.stack",
        "command.brief",
        "refused.raw-pr",
        "hook.asked",
        "caller.other-agent",
    ] {
        assert!(p.count(label) > 0, "{label}");
    }
    let mut stored = String::new();
    dump(&p.home(), &mut stored);
    assert!(!stored.to_lowercase().contains(MARK), "{stored}");
    let week = p.store().join(Week::now().to_string());
    for file in fs::read_dir(&week).unwrap().flatten() {
        let bytes = fs::read(file.path()).unwrap();
        assert!(bytes.iter().all(|b| *b == b'.'), "{:?}", file.path());
    }

    // Files that something else put there do not reach the output.
    fs::write(week.join(format!("refused.{MARK}")), "..........").unwrap();
    fs::write(week.join("refused.secret"), MARK.repeat(3)).unwrap();
    let last = p.store().join(Week::last().to_string());
    fs::create_dir_all(&last).unwrap();
    for file in fs::read_dir(&week).unwrap().flatten() {
        fs::write(last.join(file.file_name()), MARK.repeat(3)).unwrap();
    }
    for args in [&["stats"][..], &["stats", "--json"], &["stats", "share"]] {
        let o = p.cz(args);
        assert!(
            out(&o).contains("raw-commit"),
            "{args:?} {} {}",
            out(&o),
            err(&o)
        );
        let text = format!("{}{}", out(&o), err(&o)).to_lowercase();
        assert!(!text.contains(MARK), "{text}");
    }
}

#[test]
fn u2_sharing_is_off_until_a_person_turns_it_on() {
    let p = Place::new();
    p.last_week("command.commit", 30);
    assert!(out(&p.cz(&["stats", "share"])).starts_with("sharing: off"));
    let o = p.cz(&["stats", "share", "send"]);
    assert!(!o.status.success() && err(&o).contains("sharing is off"));
    // Without a terminal there is no question and no change.
    let o = p.cz(&["stats", "share", "on", "https://example.com"]);
    assert!(!o.status.success() && err(&o).contains("only a person"));
    // An agent can hold a terminal too, and must not answer for the user.
    let agent = |program: &str, args: &[&str]| {
        let mut c = p.command(program, args);
        c.env("TERM", "xterm").env("CLAUDECODE", "1");
        c
    };
    let text = common::answer(agent, &["stats", "share", "on"], "Allow sharing", "y");
    assert!(text.contains("only a person"), "{text}");
    assert!(!p.home().join(".config").exists());
}

impl Place {
    /// Answers the question that `share on` asks.
    fn share_on(&self, key: &str, address: &[&str]) -> String {
        let args = [&["stats", "share", "on"], address].concat();
        let command = |program: &str, args: &[&str]| {
            let mut c = self.command(program, args);
            c.env("TERM", "xterm");
            c
        };
        common::answer(command, &args, "Allow sharing", key)
    }
}

#[test]
fn u2_a_person_can_turn_sharing_on_and_off() {
    let p = Place::new();
    p.last_week("command.commit", 30);
    p.share_on("n", &["https://example.com"]);
    assert!(out(&p.cz(&["stats", "share"])).starts_with("sharing: off"));
    let text = p.share_on("y", &[]);
    assert!(text.contains("\"commit\": 20"), "{text}");
    let o = p.cz(&["stats", "share", "send"]);
    assert!(
        err(&o).contains("nothing was sent: no address is set"),
        "{}",
        err(&o)
    );
    p.share_on("y", &["https://example.com"]);
    assert!(out(&p.cz(&["stats", "share"])).starts_with("sharing: on"));
    p.cz(&["stats", "share", "off"]);
    assert!(out(&p.cz(&["stats", "share"])).starts_with("sharing: off"));
}

const SHARING: &str = "share = true\naddress = 'http://127.0.0.1:9'";

#[test]
fn u6_do_not_track_and_ci_win_over_an_opt_in() {
    for (name, value) in [("DO_NOT_TRACK", "1"), ("CI", "true"), ("TF_BUILD", "True")] {
        let p = Place::new();
        p.settings(SHARING);
        p.last_week("command.commit", 30);
        let run = |args: &[&str]| p.command("cz-rs", args).env(name, value).output().unwrap();
        run(&["check"]);
        assert_eq!(p.count("command.check"), 0, "{name}");
        let o = run(&["stats", "share", "send"]);
        assert!(err(&o).contains("nothing was sent"), "{name} {}", err(&o));
        assert!(out(&run(&["stats", "share"])).starts_with("sharing: off"));
        // `0` means that tracking is allowed.
        p.command("cz-rs", &["check"])
            .env(name, "0")
            .output()
            .unwrap();
        assert_eq!(p.count("command.check"), 1, "{name}");
    }
}

#[test]
fn u7_a_repo_cannot_turn_anything_on() {
    let p = Place::new();
    p.last_week("command.commit", 30);
    p.settings("record = false");
    fs::write(p.repo().join("metrics.toml"), SHARING).unwrap();
    for text in ["[metrics]\nshare = true", "share = true\nrecord = true"] {
        p.stage("cz-rs.toml", text);
        p.git(&["commit", "-qm", "x"]);
        assert!(err(&p.cz(&["check"])).contains("unknown field"));
        assert_eq!(p.count("command.check"), 0);
        assert!(out(&p.cz(&["stats", "share"])).starts_with("sharing: off"));
        let o = p.cz(&["stats", "share", "send"]);
        assert!(err(&o).contains("sharing is off"), "{}", err(&o));
    }
}

#[test]
fn u8_many_writers_lose_nothing() {
    let p = Place::new();
    p.git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    let tree = p.all.path().join("tree");
    p.git(&["worktree", "add", "-q", tree.to_str().unwrap()]);
    std::thread::scope(|s| {
        for worker in 0..16 {
            let (p, tree) = (&p, &tree);
            s.spawn(move || {
                for _ in 0..15 {
                    let mut c = p.command("cz-rs", &["agent-hook"]);
                    if worker % 2 == 0 {
                        c.current_dir(tree);
                    }
                    assert!(feed(c, HOOK).status.success());
                }
            });
        }
    });
    assert_eq!(p.count("hook.allowed"), 240);
    assert_eq!(p.count("caller.claude"), 240);
}

/// A name, and how to break the store of a new place.
type Broken = (&'static str, fn(&Place));

/// The same answers with and without a place to write, and never a wait.
#[test]
fn u10_a_store_that_fails_changes_nothing_else() {
    use std::os::unix::fs::PermissionsExt;
    let cases: [Broken; 6] = [
        ("read-only home", |p| {
            fs::set_permissions(p.home(), fs::Permissions::from_mode(0o555)).unwrap();
        }),
        ("home is missing", |p| fs::remove_dir(p.home()).unwrap()),
        ("a file in the way", |p| {
            fs::write(p.home().join(".local"), "").unwrap()
        }),
        ("named pipe as a count", |p| {
            fs::create_dir_all(p.store().join(Week::now().to_string())).unwrap();
            for label in ["caller.other-agent", "hook.refused", "refused.raw-commit"] {
                let pipe = p.store().join(Week::now().to_string()).join(label);
                p.command("mkfifo", &[pipe.to_str().unwrap()])
                    .output()
                    .unwrap();
            }
        }),
        ("named pipe as settings", |p| {
            p.settings("");
            let file = p.home().join(".config/cz-rs/metrics.toml");
            fs::remove_file(&file).unwrap();
            p.command("mkfifo", &[file.to_str().unwrap()])
                .output()
                .unwrap();
        }),
        ("broken settings", |p| p.settings("recrd = no")),
    ];
    let run = |p: &Place, home: bool| {
        p.stage("a", "a");
        let mut seen = Vec::new();
        for (args, input) in [
            (&["agent-hook"][..], event("git commit -m x")),
            (&["agent-hook"], event("ls")),
            (
                &["commit", "--type", "nope", "--subject", "add login"],
                String::new(),
            ),
            (&["check"], String::new()),
        ] {
            let mut c = p.command("cz-rs", args);
            if !home {
                c.env_remove("HOME");
            }
            let o = feed(c, &input);
            seen.push((o.status.code(), out(&o), err(&o)));
        }
        seen
    };
    let expected = run(&Place::new(), true);
    let started = Instant::now();
    for (name, break_it) in cases {
        let p = Place::new();
        break_it(&p);
        assert_eq!(run(&p, true), expected, "{name}");
        let _ = fs::set_permissions(p.home(), fs::Permissions::from_mode(0o755));
    }
    assert_eq!(run(&Place::new(), false), expected, "no HOME");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn u10_a_missing_or_relative_home_is_not_created() {
    let p = Place::new();
    let mut c = p.command("cz-rs", &["check"]);
    c.env("HOME", p.all.path().join("nobody")).output().unwrap();
    assert!(!p.all.path().join("nobody").exists());
    let mut c = p.command("cz-rs", &["check"]);
    c.env("XDG_STATE_HOME", "state").output().unwrap();
    assert!(!p.repo().join("state").exists());
}

#[test]
fn u5_the_folder_stays_bounded() {
    let p = Place::new();
    let old = p.store().join("2020-01-06");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("command.check"), ".").unwrap();
    p.last_week("command.check", 1);
    p.cz(&["check"]);
    assert!(!old.exists(), "a new week deletes the old ones");
    assert!(p.store().join(Week::last().to_string()).exists());
    let file = p
        .store()
        .join(Week::now().to_string())
        .join("command.check");
    fs::write(&file, ".".repeat(100_000)).unwrap();
    p.cz(&["check"]);
    assert_eq!(p.count("command.check"), 100_000);
}

#[test]
fn u3_every_label_is_documented() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = fs::read_to_string(root.join("docs/telemetry.md")).unwrap();
    let mut labels: Vec<_> = Counted::ALL.iter().map(|x| x.label()).collect();
    labels.extend(Caller::ALL.iter().map(|x| x.label()));
    labels.extend(Commit::ALL.iter().map(|x| x.label()));
    labels.extend(Rule::ALL.iter().map(|x| x.label()));
    labels.extend(Hook::ALL.iter().map(|x| x.label()));
    labels.extend(HookTime::ALL.iter().map(|x| x.label()));
    labels.extend(Approval::ALL.iter().map(|x| x.label()));
    for label in labels {
        assert!(
            page.contains(&format!("`{label}`")),
            "telemetry.md lacks {label}"
        );
    }
}

#[test]
fn u4_a_retry_is_told_from_a_first_try() {
    let p = Place::new();
    p.stage("a", "a");
    assert!(p.cz(&COMMIT).status.success());
    p.stage("b", "b");
    p.cz(&["commit", "--type", "feature", "--subject", "add login"]);
    assert!(p.cz(&COMMIT).status.success());
    p.stage("c", "c");
    assert!(p.cz(&COMMIT).status.success());
    assert_eq!(
        (p.count("commit.first-time"), p.count("commit.after-retry")),
        (2, 1)
    );
    let text = out(&p.cz(&["stats"]));
    assert!(
        text.contains("commits: 3, 2 at the first try, 1 after a refusal"),
        "{text}"
    );
    assert!(text.contains("refused by: unknown-type 1"), "{text}");
    assert!(text.lines().count() <= 9, "{text}");
}

#[test]
fn u4_refusals_keep_their_rule_on_every_path() {
    let p = Place::new();
    let hook = |input: &str| feed(p.command("cz-rs", &["agent-hook"]), input);
    hook(r#"{"agent_id":"a","tool_input":{"command":"git push"}}"#);
    assert_eq!(p.count("refused.subagent-publish"), 1);
    hook(&event("git push && cz-rs pr --tested x"));
    assert_eq!(p.count("refused.double-push"), 1);
    p.stage("a", "a");
    p.cz(&["commit", "-m", "Added a login page"]);
    assert_eq!(p.count("refused.message-form"), 1);
    p.cz(&["setup", "--agent", "claude"]);
    p.git(&["commit", "-qm", "Added a login page"]);
    assert_eq!(p.count("refused.message-form"), 2);
    p.stage(".env", "A=1");
    p.cz(&COMMIT);
    assert_eq!(p.count("refused.risky-file"), 1);
    assert_eq!(p.count("refused.other"), 0);
}

#[test]
fn u4_newer_commands_and_rules_have_their_label() {
    let p = Place::new();
    p.git(&["commit", "-q", "--allow-empty", "-m", "feat: x"]);
    p.cz(&["start", "feat/add-login", "--offline"]);
    p.cz(&["trees"]);
    p.cz(&["scan"]);
    p.cz(&["pause"]);
    for label in ["start", "trees", "scan", "pause"] {
        assert_eq!(p.count(&format!("command.{label}")), 1, "{label}");
    }
    let hook = |command: &str| feed(p.command("cz-rs", &["agent-hook"]), &event(command));
    hook("cz-rs pause");
    assert_eq!(p.count("refused.needs-person"), 1);
    hook("git stash clear");
    assert_eq!(p.count("refused.stash-drop"), 1);

    let origin = p.all.path().join("origin");
    p.git(&["init", "-q", "--bare", origin.to_str().unwrap()]);
    p.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    p.git(&["switch", "-q", "main"]);
    p.git(&["push", "-q", "origin", "main"]);
    p.stage(
        "cz-rs.toml",
        "[rules]\nbranch-name = \"block\"\n[protect.main]\npull_request = true\n",
    );
    p.git(&["commit", "-qm", "feat: y"]);
    p.cz(&["setup", "--agent", "claude"]);
    let o = hook("git push origin main");
    assert_eq!(p.count("refused.protected-branch"), 1, "{}", out(&o));
    let o = p.git(&["push", "origin", "main"]);
    assert!(!o.status.success(), "{}", err(&o));
    assert_eq!(p.count("refused.protected-branch"), 2);
    assert_eq!(p.count("command.pre-push"), 1);
    p.git(&["switch", "-qc", "nonsense"]);
    p.stage("a", "a");
    p.cz(&COMMIT);
    assert_eq!(p.count("refused.branch-name"), 1);
    assert_eq!(
        p.count("refused.other"),
        1,
        "only the pause without a terminal"
    );
}

#[test]
fn u4_a_plain_commit_counts_like_ours() {
    let p = Place::new();
    p.cz(&["setup", "--agent", "claude"]);
    p.stage("a", "a");
    p.git(&["commit", "-qm", "Added a login page"]);
    assert!(p
        .git(&["commit", "-qm", "feat: add login"])
        .status
        .success());
    p.stage("b", "b");
    assert!(p.git(&["commit", "-qm", "feat: add b"]).status.success());
    let tries = || (p.count("commit.first-time"), p.count("commit.after-retry"));
    assert_eq!(tries(), (1, 1));
    p.stage("c", "c");
    assert!(p.cz(&COMMIT).status.success());
    assert_eq!(tries(), (2, 1));
}

#[test]
fn u4_a_failed_job_and_a_stuck_hook_are_counted() {
    let p = Place::new();
    p.stage("cz-rs.toml", "[jobs.lint]\nrun = \"false\"\n");
    p.git(&["commit", "-qm", "feat: x"]);
    p.cz(&["setup", "--agent", "claude"]);
    let person = |program: &str, args: &[&str]| {
        let mut c = p.command(program, args);
        c.env("TERM", "xterm");
        c
    };
    let text = common::answer(person, &["approve"], "Allow these jobs", "y");
    assert_eq!(p.count("approval.granted"), 1, "{text}");
    p.stage("a", "a");
    assert!(!p.git(&["commit", "-qm", "feat: add a"]).status.success());
    assert_eq!(p.count("refused.job-failed"), 1);

    // Input that never ends.
    let mut hook = p.command("cz-rs", &["agent-hook"]);
    let hook = hook.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut hook = hook.spawn().unwrap();
    let _open = hook.stdin.take();
    let mut said = String::new();
    hook.stdout
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert!(said.contains("deny") && hook.wait().unwrap().success());
    assert_eq!(p.count("refused.hook-failed"), 1);
}

#[test]
fn u4_hooks_inside_a_commit_are_not_counted_twice() {
    let p = Place::new();
    p.cz(&["setup", "--agent", "claude"]);
    p.stage("a", "write to ann@corp.dev");
    assert!(p.cz(&COMMIT).status.success());
    assert_eq!(p.count("warned.personal-data"), 1);
    assert_eq!(p.count("command.pre-commit"), 0);
    p.stage("b", "b");
    p.git(&["commit", "-qm", "feat: add b"]);
    assert_eq!(p.count("command.pre-commit"), 1);
}

#[test]
fn u12_off_and_reset_take_one_command() {
    let p = Place::new();
    let notice = out(&p.cz(&["setup", "--agent", "claude"]));
    assert!(notice.contains("cz-rs stats off"), "{notice}");
    p.settings("share = true");
    assert!(out(&p.cz(&["stats", "off"])).starts_with("ok "));
    p.cz(&["check"]);
    assert_eq!(p.count("command.check"), 0);
    assert!(out(&p.cz(&["stats", "share"])).starts_with("sharing: off"));
    assert!(out(&p.cz(&["stats", "reset"])).starts_with("ok "));
    assert!(!p.store().exists());
    assert!(out(&p.cz(&["stats", "reset"])).starts_with("ok "));
    p.cz(&["stats", "on"]);
    p.cz(&["check"]);
    assert_eq!(p.count("command.check"), 1);
    let all: serde_json::Value = serde_json::from_str(&out(&p.cz(&["stats", "--json"]))).unwrap();
    assert_eq!(all["weeks"][0]["counts"]["command"]["check"], 1);
    assert_eq!(
        (&all["counting"], &all["sharing"]),
        (&true.into(), &false.into())
    );
}

/// Answers each request with the next status, and returns the requests.
fn server(statuses: &'static [&str]) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for status in statuses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut input = BufReader::new(stream.try_clone().unwrap());
            let (mut request, mut size) = (String::new(), 0);
            loop {
                let mut line = String::new();
                input.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    size = n.trim().parse().unwrap();
                }
                request += &line;
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; size];
            input.read_exact(&mut body).unwrap();
            request += &String::from_utf8(body).unwrap();
            let head = format!("HTTP/1.1 {status}\r\nLocation: /other\r\n");
            let tail = "Content-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all((head + tail).as_bytes()).unwrap();
            seen.push(request);
        }
        seen
    });
    (address, thread)
}

#[test]
fn u11_sends_exactly_what_it_shows_and_only_once() {
    let (address, thread) = server(&["500 No", "302 Found", "204 No Content"]);
    let p = Place::new();
    p.settings(&format!("share = true\naddress = '{address}'"));
    // The user's curl settings could add a login or a name.
    fs::write(p.home().join(".curlrc"), "user = \"ann:pw\"\n").unwrap();
    let o = p.cz(&["stats", "share", "send"]);
    assert!(
        out(&o).contains("nothing to send"),
        "{} {}",
        out(&o),
        err(&o)
    );
    p.last_week("command.commit", 37);
    p.last_week("refused.secret", 4);
    let shown = out(&p.cz(&["stats", "share"]));
    let shown = &shown[shown.find('{').unwrap()..];
    assert!(
        shown.contains("\"commit\": 20") && !shown.contains("secret"),
        "{shown}"
    );
    for status in ["500", "302"] {
        let o = p.cz(&["stats", "share", "send"]);
        assert!(
            err(&o).contains(&format!("answered {status}")),
            "{}",
            err(&o)
        );
    }
    let o = p.cz(&["stats", "share", "send"]);
    assert!(out(&o).starts_with("ok sent the week of"), "{}", err(&o));
    assert!(out(&p.cz(&["stats", "share", "send"])).contains("already sent"));
    for request in thread.join().unwrap() {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(body, shown);
        let mut names: Vec<_> = head
            .lines()
            .skip(1)
            .filter_map(|l| l.split(':').next())
            .collect();
        names.sort();
        let expected = [
            "Accept",
            "Content-Length",
            "Content-Type",
            "Host",
            "User-Agent",
        ];
        assert_eq!(names, expected);
        assert!(head.contains("User-Agent: cz-rs\r\n"), "{head}");
    }
}

#[test]
fn u11_other_commands_never_send() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let p = Place::new();
    let address = listener.local_addr().unwrap();
    p.settings(&format!("share = true\naddress = 'http://{address}'"));
    p.last_week("command.commit", 30);
    p.cz(&["setup", "--agent", "claude"]);
    p.stage("a", "a");
    assert!(p.cz(&COMMIT).status.success());
    for args in [
        &["check"][..],
        &["stats"],
        &["stats", "--json"],
        &["stats", "share"],
    ] {
        p.cz(args);
    }
    feed(p.command("cz-rs", &["agent-hook"]), HOOK);
    assert!(listener.accept().is_err());
}
