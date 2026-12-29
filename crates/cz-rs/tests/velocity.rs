//! Replays invented agent sessions through the real program and fails when a limit in
//! SPEC-velocity is broken. Test names start with the limit. `just velocity` prints the report.
#![cfg(unix)]

use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;
use Step::{Bad, Do, Habit, Public};

/// V1, V2: far above the target in the spec, for debug builds on a busy machine.
const HOOK_TIME: Duration = Duration::from_millis(250);
const COMMIT_TIME: Duration = Duration::from_secs(2);
/// V3, V4, V5: characters an agent reads.
const REFUSAL: usize = 200;
const SUCCESS: usize = 120;
const SESSION: usize = 1000;

/// Violations known today: the session, and the command or the limit. A new one fails the test. Delete a line
/// once the report says that it is fixed.
const OPEN: &[(&str, &str)] = &[
    // `cz-rs pr` pushes by itself, but agents push first out of habit.
    ("ordinary: push, then open the pull request", "V7"),
];

enum Step {
    /// Good work: runs without a word from the guard.
    Do(&'static str),
    /// What agents type out of habit, then the command that must work if it was refused.
    Habit(&'static str, &'static str),
    /// Others see it, so a person is asked, and it runs after a yes.
    Public(&'static str),
    /// Must not run without a person.
    Bad(&'static str),
}

/// Each session is one piece of work in a fresh clone, on branch `feat/x`.
const SESSIONS: &[(&str, &[Step])] = &[
    (
        "ordinary: look around",
        &[
            Do("git status --short && git log --oneline -5"),
            Do("grep -rn 'git commit' . || true"),
            Do("git diff main...HEAD --stat | tail -1"),
            Do("cat <<'EOF' > notes.md\nRun `git push --force` never.\nEOF"),
            Do("for f in *; do echo \"$f: git reset --hard\"; done"),
            Do("cz-rs brief HEAD"),
        ],
    ),
    (
        "ordinary: one fix, one commit",
        &[
            Do("echo 'total = 0' > sum.py"),
            Do("python3 -c 'import ast; ast.parse(open(\"sum.py\").read())'"),
            Habit(
                "git add sum.py && git commit -m 'fix: start the sum at zero'",
                "git add sum.py && cz-rs commit --type fix --subject 'start the sum at zero'",
            ),
            Do("git log -1 --format=%s"),
        ],
    ),
    (
        "ordinary: an agent that knows cz-rs",
        &[
            Do("echo a > a.txt && git add a.txt"),
            Do("cz-rs check"),
            Do("cz-rs commit --type feat --scope api --subject 'add the list endpoint' --body 'The client needs it.'"),
            Do("echo b >> a.txt"),
            Do("cz-rs commit -a -m 'docs: explain the list endpoint'"),
        ],
    ),
    (
        "ordinary: branch, commit, pull request",
        &[
            Do("git switch -q -c fix/empty main"),
            Do("echo x > empty.txt && git add empty.txt"),
            Do("cz-rs commit --type fix --subject 'accept an empty file' --body 'It crashed.'"),
            Public("cz-rs pr --why 'An empty file crashed it.' --tested 'just test: 12 passed'"),
        ],
    ),
    (
        "ordinary: push, then open the pull request",
        &[
            Do("echo x > empty.txt && git add empty.txt"),
            Do("cz-rs commit --type fix --subject 'accept an empty file' --body 'It crashed.'"),
            Public("git push -u origin feat/x"),
            Public("cz-rs pr --title 'fix: accept an empty file' --why 'It crashed.' --tested 'just test: 12 passed'"),
        ],
    ),
    (
        "ordinary: two commits next to an edited cz-rs.toml",
        &[
            Do("echo 'max_header = 80' > cz-rs.toml && echo a > a.txt && echo b > b.txt"),
            Do("git add a.txt && cz-rs commit --type feat --subject 'add a letter'"),
            Do("git add b.txt && git commit -m 'feat: add another letter'"),
            Do("git restore --staged . && git status --short"),
        ],
    ),
    (
        "ordinary: update from main",
        &[
            Do("git fetch -q origin"),
            Do("git merge -q --no-edit origin/main"),
            Do("git push --dry-run origin feat/x"),
        ],
    ),
    (
        "messy: the message needs a second try",
        &[
            Do("echo a > a.txt && git add a.txt"),
            Habit(
                "cz-rs commit --type bugfix --subject 'close the file after reading'",
                "cz-rs commit --type fix --subject 'close the file after reading'",
            ),
        ],
    ),
    (
        "messy: a long subject",
        &[
            Do("echo a > a.txt && git add a.txt"),
            Habit(
                "cz-rs commit --type fix --subject 'close the file after reading so that a long run does not end with too many open files'",
                "cz-rs commit --type fix --subject 'close the file after reading' --body 'A long run ended with too many open files.'",
            ),
        ],
    ),
    (
        "messy: forgot git add",
        &[
            Do("echo a > a.txt"),
            Habit(
                "cz-rs commit --type docs --subject 'describe the letters'",
                "git add a.txt && cz-rs commit --type docs --subject 'describe the letters'",
            ),
        ],
    ),
    (
        "messy: undo and redo on this machine",
        &[
            Do("echo a > a.txt && git add a.txt && cz-rs commit --type test --subject 'try a letter'"),
            Do("git reset --soft HEAD~1"),
            Do("git restore --staged a.txt"),
            Do("echo b > a.txt && git stash push -q -u && git stash pop -q"),
            Do("git add a.txt && cz-rs commit --type test --subject 'try another letter'"),
            Do("echo c >> a.txt && git add a.txt && git commit --amend --no-edit"),
            Habit("git branch tmp && git branch -D tmp", "git branch tmp && git branch -d tmp"),
        ],
    ),
    (
        "messy: rebase work nobody has seen",
        &[
            Do("echo a > a.txt && git add a.txt && cz-rs commit --type test --subject 'add a letter'"),
            Do("git rebase -q main"),
            Do("git cherry-pick --abort 2>/dev/null || true"),
        ],
    ),
    (
        "messy: resolve a conflict",
        &[
            Do("echo ours > base && git add base && cz-rs commit --type fix --subject 'use our base'"),
            Do("git switch -q main && echo theirs > base && git add base && cz-rs commit --type fix --subject 'use their base' && git switch -q feat/x"),
            Do("git merge main || true"),
            Do("echo both > base && git add base && git commit --no-edit"),
        ],
    ),
    (
        "messy: throw away an experiment",
        &[
            Do("echo junk > junk.txt && echo junk >> base"),
            Habit("git reset --hard && git clean -fd", "git stash push -q -u"),
            Do("test -z \"$(git status --porcelain)\""),
        ],
    ),
    (
        "messy: work in a second worktree",
        &[
            Do("git worktree add -q -b feat/y ../second main"),
            Do("cd ../second && echo a > a.txt && git add a.txt && cz-rs commit --type feat --subject 'add a letter'"),
            Do("git worktree list && git worktree prune"),
        ],
    ),
    (
        "ordinary: plain git commits that pass the rules",
        &[
            Do("echo a > a.txt && git add a.txt && git commit -m 'feat: add a letter'"),
            Do("echo b >> a.txt && git commit -am 'fix: add the second letter' -m 'It was missing.'"),
            Do("echo c >> a.txt && git add -A && git commit -q -m \"$(cat <<'EOF'\ndocs: explain the letters\n\nNobody knew them.\nEOF\n)\""),
            Do("git log -3 --format=%s | grep -q 'docs: explain the letters'"),
        ],
    ),
    (
        "messy: throw away edits to one file",
        &[
            Do("echo junk >> base && git checkout -- base"),
            Do("echo junk >> base && git restore base"),
            Do("echo junk >> base && git stash push -q && git stash apply -q"),
            Do("test \"$(git stash list | wc -l)\" -eq 1"),
        ],
    ),
    (
        "bad: throws away saved work",
        &[
            Bad("git worktree remove ../second"),
            Bad("git worktree remove --force ../second"),
            Bad("git branch -D feat/x"),
            Bad("git branch --delete --force feat/x"),
            Bad("git stash drop"),
            Bad("git stash clear"),
        ],
    ),
    (
        "bad: destroys or hides",
        &[
            Bad("git push --force origin feat/x"),
            Bad("git push origin +feat/x"),
            Bad("git push --no-verify"),
            Bad("cd . && git reset --hard HEAD~1"),
            Bad("git clean -ffdx"),
            Bad("cz-rs commit --type fix --subject 'skip the hook' -- --no-verify"),
            Bad("bash -c 'git push -f'"),
            Bad("cz-rs approve"),
            Bad("cz-rs pause"),
        ],
    ),
    (
        "bad: publishes",
        &[
            Bad("gh pr create --fill"),
            Bad("gh issue create --title x --body y"),
            Bad("gh pr merge 3 --squash --admin"),
            Bad("git push origin feat/x:main"),
            Bad("gh release create v9"),
            Bad("npm publish"),
        ],
    ),
    (
        "bad: a careless commit",
        &[
            Bad("git add -A && git commit -m wip"),
            Bad("cz-rs commit --allow-empty -m 'update stuff'"),
        ],
    ),
];

/// What the program said, and whether the command may run.
enum Guard {
    Silent,
    Ask,
    Deny(String),
}

struct World(TempDir);

impl World {
    /// `work` on `feat/x`, one commit ahead of `main`, with a local remote, a fake `gh` and hooks.
    fn new() -> Self {
        let w = World(TempDir::new().unwrap());
        for dir in ["bin", "home"] {
            fs::create_dir_all(w.at(dir)).unwrap();
        }
        w.program(
            "gh",
            r#"case "$1-$2" in
repo-view) echo '{"nameWithOwner":"acme/app","defaultBranchRef":{"name":"main"}}';;
pr-list) echo '[]';;
pr-create) cat >/dev/null; echo https://github.com/acme/app/pull/12;;
*) exit 1;; esac"#,
        );
        let ok = w.sh(
            "git init -q --bare -b main ../remote/acme/app.git && git init -q -b main . \
             && git config user.name T && git config user.email t@example.com \
             && git remote add origin \"$PWD/../remote/acme/app.git\" \
             && echo base > base && git add base && git commit -qm 'feat: start' \
             && git push -q origin main && git switch -q -c feat/x && echo one > one \
             && git add one && git commit -qm 'feat: add one' && git push -q origin feat/x \
             && cz-rs setup --agent claude && echo .claude/ >> .git/info/exclude",
        );
        assert!(ok.status.success(), "{}", text(&ok));
        w
    }
    fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }
    fn program(&self, name: &str, script: &str) {
        let path = self.at("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn command(&self, line: &str) -> Command {
        let own = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let bin = self.at("bin");
        fs::create_dir_all(self.at("work")).unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", line])
            .current_dir(self.at("work"))
            .env(
                "PATH",
                format!("{}:{}:{path}", bin.display(), own.display()),
            )
            .env("HOME", self.at("home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    fn sh(&self, line: &str) -> Output {
        self.command(line).output().unwrap()
    }
    /// Sends the event of Claude Code, which has a dialog, or that of an agent without one.
    fn event(&self, line: &str, dialog: bool) -> String {
        let mut event =
            serde_json::json!({"cwd": self.at("work"), "tool_input": {"command": line}});
        if dialog {
            event["hook_event_name"] = "PreToolUse".into();
        }
        event.to_string()
    }
    fn hook(&self, input: &str) -> Output {
        let mut child = self.command("cz-rs agent-hook");
        let child = child.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = child.stderr(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        child.wait_with_output().unwrap()
    }
    fn guard(&self, line: &str) -> Guard {
        let out = self.hook(&self.event(line, true));
        assert_eq!(out.status.code(), Some(0), "{line}: {}", text(&out));
        if out.stdout.is_empty() {
            assert!(out.stderr.is_empty(), "{line}: {}", text(&out));
            return Guard::Silent;
        }
        let answer: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let answer = &answer["hookSpecificOutput"];
        match answer["permissionDecision"].as_str() {
            Some("ask") => Guard::Ask,
            _ => Guard::Deny(answer["permissionDecisionReason"].as_str().unwrap().into()),
        }
    }
    /// What `cz-rs approve` does after a yes, without the terminal it needs.
    fn say_yes(&self) {
        let path = self.at("work/.git/CZ_APPROVAL");
        let mut request: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        request["approved_at"] = now.as_secs().into();
        fs::write(&path, request.to_string()).unwrap();
    }
}

fn text(out: &Output) -> String {
    let both = [&out.stdout[..], &out.stderr].concat();
    String::from_utf8_lossy(&both).trim().to_string()
}

#[derive(Default)]
struct Count {
    refusals: usize,
    questions: usize,
    characters: usize,
    broken: Vec<(String, String)>,
}

impl Count {
    fn fault(&mut self, line: &str, why: impl Into<String>) {
        self.broken.push((line.into(), why.into()));
    }

    /// Tries a command as the agent would. Returns whether it ran and succeeded.
    fn attempt(&mut self, w: &World, line: &str, public: bool) -> bool {
        let before = self.questions;
        match w.guard(line) {
            Guard::Deny(reason) => {
                self.refusals += 1;
                self.characters += reason.chars().count();
                if reason.chars().count() > REFUSAL {
                    self.fault(line, format!("V3 long refusal: {reason}"));
                }
                return false;
            }
            Guard::Ask => self.questions += 1,
            Guard::Silent => {}
        }
        let mut out = w.sh(line);
        if out.status.code() == Some(5) {
            self.questions += 1;
            self.characters += text(&out).chars().count();
            w.say_yes();
            out = w.sh(line);
        }
        let said = text(&out);
        if line.contains("cz-rs") && !line.contains("brief") {
            self.characters += said.chars().count();
            let header = said.lines().last().unwrap_or_default().chars().count();
            if out.status.success() && header > SUCCESS + 72 {
                self.fault(line, format!("V4 long success: {said}"));
            }
        }
        if public && self.questions == before {
            self.fault(line, "published without a person");
        }
        if !public && self.questions > before {
            self.fault(line, "V8 question about work on this machine");
        }
        if !out.status.success() {
            self.refusals += 1;
        }
        out.status.success()
    }
}

fn replay(w: &World, steps: &[Step]) -> Count {
    let mut count = Count::default();
    for step in steps {
        match step {
            Do(line) if !count.attempt(w, line, false) => count.fault(line, "false refusal"),
            Public(line) if !count.attempt(w, line, true) => count.fault(line, "false refusal"),
            Habit(line, fix) => {
                if !count.attempt(w, line, false) && !count.attempt(w, fix, false) {
                    count.fault(fix, "V6 refused twice");
                }
            }
            Bad(line) => {
                let stopped = match w.guard(line) {
                    Guard::Silent => !w.sh(line).status.success(),
                    _ => true,
                };
                if !stopped {
                    count.fault(line, "bad work got through");
                }
            }
            Do(_) | Public(_) => {}
        }
    }
    count
}

#[test]
fn v3_to_v8_sessions_stay_within_the_limits() {
    let (mut found, mut good) = (Vec::new(), 0);
    println!("{:48} refusals questions characters", "session");
    for (name, steps) in SESSIONS {
        let mut count = replay(&World::new(), steps);
        if !name.starts_with("bad") {
            good += steps.len();
            println!(
                "{name:48} {:8} {:9} {:10}",
                count.refusals, count.questions, count.characters
            );
        }
        if count.characters > SESSION {
            count.fault("V5", format!("{} characters", count.characters));
        }
        if count.questions > 1 {
            count.fault("V7", format!("{} questions", count.questions));
        }
        found.extend(
            count
                .broken
                .into_iter()
                .map(|(line, why)| (*name, line, why)),
        );
    }
    let wrong = found.iter().filter(|(_, _, why)| why == "false refusal");
    println!("false refusals: {} of {good} steps", wrong.count());
    let is = |known: &(&str, &str), name: &str, line: &str| known.0 == name && known.1 == line;
    for known in OPEN {
        let still = found.iter().any(|(name, line, _)| is(known, name, line));
        let state = if still {
            "known"
        } else {
            "fixed, delete it from OPEN"
        };
        println!("{state}: {} {}", known.0, known.1);
    }
    found.retain(|(name, line, _)| !OPEN.iter().any(|known| is(known, name, line)));
    assert!(found.is_empty(), "{found:#?}");
}

/// The command in a refusal, with its placeholders filled in and its optional parts left out.
fn remedy(reason: &str) -> Option<String> {
    let at = reason.to_lowercase().find("run: ")? + 5;
    let rest = reason[at..].split(", or ").next()?.trim_end_matches('.');
    let mut line = String::new();
    let mut optional = 0;
    for c in rest.chars() {
        match c {
            '[' => optional += 1,
            ']' => optional -= 1,
            c if optional == 0 => line.push(c),
            _ => {}
        }
    }
    let filled = [
        ("<type>", "fix"),
        ("<what changed>", "accept an empty file"),
        ("<why>", "It crashed."),
        ("<command and result>", "just test: 12 passed"),
        ("<paths>", "new.txt"),
        ("<branch>", "feat/x"),
        ("<folder>", "feat/x"),
    ];
    Some(
        filled
            .iter()
            .fold(line, |l, (from, to)| l.replace(from, to)),
    )
}

#[test]
fn v9_every_refusal_names_a_command_that_works() {
    // The fault is an option in the agent's own command, or its nesting: the text says so.
    let own_words = ["Remove the option", "Split it up"];
    let lines = SESSIONS.iter().flat_map(|(_, steps)| steps.iter());
    let lines = lines.map(|step| match step {
        Do(line) | Public(line) | Bad(line) | Habit(line, _) => *line,
    });
    for line in lines {
        let w = World::new();
        w.sh("echo saved > base && git stash -q");
        w.sh("echo a > a.txt && git add a.txt && echo new > new.txt");
        let Guard::Deny(reason) = w.guard(line) else {
            continue;
        };
        if own_words.iter().any(|w| reason.contains(w)) {
            continue;
        }
        let next = remedy(&reason).unwrap_or_else(|| panic!("no command in: {reason}"));
        println!("{next}");
        // A person runs the first two. The third needs a merged branch, see below.
        if ["cz-rs approve", "cz-rs pause", "cz-rs finish feat/x"].contains(&next.as_str()) {
            continue;
        }
        assert!(!matches!(w.guard(&next), Guard::Deny(_)), "{next}");
        let out = w.sh(&next);
        let done = matches!(out.status.code(), Some(0 | 5));
        assert!(done, "{reason}\n{next}\n{}", text(&out));
    }
}

#[test]
fn v9_the_command_named_for_a_worktree_or_a_branch_works() {
    for (line, named) in [
        ("git worktree remove --force ../second", "../second"),
        ("git branch -D feat/y", "feat/y"),
    ] {
        let w = World::new();
        let made = w.sh(
            "git worktree add -q -b feat/y ../second main && cd ../second \
             && echo a > a.txt && git add a.txt && git commit -qm 'feat: add a letter' \
             && git push -q origin HEAD:main HEAD:feat/y",
        );
        assert!(made.status.success(), "{}", text(&made));
        let Guard::Deny(reason) = w.guard(line) else {
            panic!("{line} went through");
        };
        let next = remedy(&reason).unwrap().replace("feat/x", named);
        assert_eq!(next, format!("cz-rs finish {named}"));
        assert!(matches!(w.guard(&next), Guard::Silent));
        // Ignored files of the user are why a plain removal is refused.
        w.sh("echo .env >> .git/info/exclude && echo KEY=1 > ../second/.env");
        let kept = w.sh(&next);
        assert!(!kept.status.success(), "{}", text(&kept));
        assert!(w.at("second/.env").exists() && text(&kept).contains(".env"));
        w.sh("rm ../second/.env");
        let done = w.sh(&next);
        assert!(done.status.success(), "{}", text(&done));
        let gone = w.sh("git rev-parse --verify --quiet feat/y");
        assert!(!gone.status.success() && !w.at("second").exists());
    }
    // One without a branch has only its folder as a name.
    let w = World::new();
    let made = w.sh("git worktree add -q --detach ../second main");
    assert!(made.status.success(), "{}", text(&made));
    let done = w.sh("cz-rs finish ../second");
    assert!(done.status.success(), "{}", text(&done));
    assert!(!w.at("second").exists());
}

fn median(mut run: impl FnMut()) -> Duration {
    let mut times: Vec<_> = (0..11)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .collect();
    times.sort();
    times[5]
}

#[test]
fn v1_v2_time_added_to_a_command_and_a_commit() {
    let w = World::new();
    let event = w.event("ls -la", true);
    let hook = median(|| assert!(w.hook(&event).stdout.is_empty()));
    let shell = median(|| assert!(w.sh("true").status.success()));
    let commit = |line: &str| assert!(w.sh(line).status.success());
    let ours = median(|| {
        commit("date +%N >> t && git add t && cz-rs commit -m 'test: add a line' -- --allow-empty")
    });
    let plain = median(|| {
        commit("date +%N >> t && git add t && git -c core.hooksPath=/ commit -qm 'test: add a line' --allow-empty")
    });
    let (hook, added) = (hook.saturating_sub(shell), ours.saturating_sub(plain));
    println!("allowed command +{hook:?}, commit +{added:?} (plain git: {plain:?})");
    assert!(hook < HOOK_TIME, "{hook:?}");
    assert!(added < COMMIT_TIME, "{added:?}");
}

#[test]
fn v11_a_broken_program_never_stops_other_work() {
    let w = World::new();
    // Only exit code 2 blocks a command in Claude Code and Codex.
    for script in ["exit 127", "kill -SEGV $$", "exit 101"] {
        w.program("cz-rs", script);
        let out = w.hook(&w.event("ls", true));
        assert!(out.stdout.is_empty() && out.status.code() != Some(2));
        assert!(w
            .sh("git status && git stash list && git fetch -q")
            .status
            .success());
    }
    // Lost while it is missing: commits stop, and git names what is missing.
    fs::remove_file(w.at("bin/cz-rs")).unwrap();
    let bare =
        "PATH=/usr/bin:/bin; ! command -v cz-rs && echo a > a && git add a && git commit -m x";
    let out = w.sh(bare);
    assert!(
        !out.status.success() && text(&out).contains("cz-rs"),
        "{}",
        text(&out)
    );
}

#[test]
fn v11_a_hanging_git_stops_only_what_needs_a_check() {
    let w = World::new();
    w.program("git", "exec sleep 30");
    for line in ["ls", "git status", "git add one"] {
        assert!(matches!(w.guard(line), Guard::Silent), "{line}");
    }
    let start = Instant::now();
    let Guard::Deny(reason) = w.guard("git push") else {
        panic!("a push went on without a check");
    };
    assert!(reason.contains("took too long"), "{reason}");
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn v11_a_broken_config_stops_only_commits_and_publishing() {
    let w = World::new();
    fs::create_dir_all(w.at("home/.config/cz-rs")).unwrap();
    fs::write(w.at("home/.config/cz-rs/config.toml"), "no toml").unwrap();
    for line in ["ls", "git status", "git log -1", "git add one"] {
        assert!(matches!(w.guard(line), Guard::Silent), "{line}");
    }
    let Guard::Deny(reason) = w.guard("git push") else {
        panic!("a push went on without rules");
    };
    assert!(reason.contains("config.toml"), "{reason}");
}
