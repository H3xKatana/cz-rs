//! Jobs in real repositories, through real git hooks. Test names start with the requirement in
//! docs/specs/SPEC-hooks.md.
#![cfg(unix)]
mod common;

use std::{
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct World(TempDir);

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn all(o: &Output) -> String {
    let err = String::from_utf8_lossy(&o.stderr);
    format!("{}\n{}", out(o), err.trim())
}
fn wait_for(what: &str, ready: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < end, "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl World {
    /// A repo with the hooks installed and one commit that holds this `cz-rs.toml`.
    fn new(config: &str) -> Self {
        let w = World(TempDir::new().unwrap());
        fs::create_dir_all(w.app()).unwrap();
        fs::create_dir_all(w.temp()).unwrap();
        w.git(&["init", "-q", "-b", "main"]);
        w.git(&["config", "user.name", "T"]);
        w.git(&["config", "user.email", "t@example.com"]);
        w.write("cz-rs.toml", config);
        w.write(".gitignore", "node_modules/\n");
        w.git(&["add", "."]);
        w.git(&["commit", "-qm", "chore: start"]);
        w.ok(&["setup", "--agent", "claude"]);
        w.write(".git/info/exclude", ".claude\n");
        w
    }
    /// The same, with its jobs accepted.
    fn accepted(config: &str) -> Self {
        let w = Self::new(config);
        assert!(w.accept("y").contains("ok accepted"));
        w
    }
    fn app(&self) -> PathBuf {
        self.0.path().join("my app")
    }
    fn temp(&self) -> PathBuf {
        self.0.path().join("tmp")
    }
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(self.app())
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("HOME", self.0.path().join("home"))
            .env("TMPDIR", self.temp())
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    fn run(&self, program: &str, args: &[&str]) -> Output {
        self.command(program, args).output().unwrap()
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_cz-rs"), args)
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.cz(args);
        assert!(o.status.success(), "{args:?}: {}", all(&o));
        all(&o)
    }
    fn no(&self, args: &[&str]) -> String {
        let o = self.cz(args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", all(&o));
        all(&o)
    }
    fn git(&self, args: &[&str]) -> String {
        let o = self.run("git", args);
        assert!(o.status.success(), "git {args:?}: {}", all(&o));
        out(&o)
    }
    fn accept(&self, key: &str) -> String {
        let command = |program: &str, args: &[&str]| self.command(program, args);
        common::answer(command, &["approve"], "Allow these jobs", key)
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.app().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn stage(&self, name: &str, text: &str) {
        self.write(name, text);
        self.git(&["add", "--", name]);
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.app().join(name)).unwrap()
    }
    fn exists(&self, name: &str) -> bool {
        self.app().join(name).exists()
    }
    /// Copies that a run left behind.
    fn copies(&self) -> usize {
        fs::read_dir(self.temp()).unwrap().count()
    }
    /// What the guard answers when an agent runs a good `git commit`. Empty lets it run.
    fn guard(&self) -> String {
        let event = r#"{"tool_input":{"command":"git commit -m 'fix: change the text'"}}"#;
        fs::write(self.temp().join("event"), event).unwrap();
        let line = "cz-rs agent-hook < \"$TMPDIR/event\"";
        out(&self.run("sh", &["-c", line]))
    }
    fn commit(&self) -> Output {
        self.cz(&["commit", "--type", "fix", "--subject", "change the text"])
    }
}

const NO_BAD: &str = "[jobs.no-bad]\nrun = \"! grep -n BAD {files}\"\nfiles = ['*.txt']\n";
const FIX: &str =
    "[jobs.fmt]\nrun = \"perl -pi -e 's/ugly/nice/' {files}\"\nfiles = ['*.txt']\nfix = true\n";

#[test]
fn j1_a_failed_job_stops_the_commit_and_only_its_output_is_shown() {
    let w = World::accepted(&format!(
        "{NO_BAD}[jobs.fine]\nrun = 'echo noise'\n[jobs.py]\nrun = 'x {{files}}'\nfiles = ['*.py']\n"
    ));
    w.stage("a.txt", "BAD\n");
    let text = all(&w.commit());
    assert!(
        text.contains("failed no-bad") && text.contains("1:BAD"),
        "{text}"
    );
    assert!(
        text.contains("ok fine") && !text.contains("noise"),
        "{text}"
    );
    assert!(text.contains("skipped py: no matching files"), "{text}");
    w.stage("a.txt", "good\n");
    let o = w.cz(&["commit", "--retry"]);
    assert!(o.status.success(), "{}", all(&o));
    assert_eq!(all(&o).trim().lines().count(), 1, "{}", all(&o));
}

#[test]
fn j2_jobs_that_only_look_run_side_by_side() {
    // Each waits for the other, so one after the other would run into the time limit.
    let meet = |own: &str, other: &str| {
        format!("run = 'touch \"$TMPDIR/{own}\"; until test -e \"$TMPDIR/{other}\"; do sleep 0.02; done'\ntimeout = 20\n")
    };
    let w = World::accepted(&format!(
        "[jobs.a]\n{}[jobs.b]\n{}",
        meet("a", "b"),
        meet("b", "a")
    ));
    w.stage("a.txt", "x\n");
    let text = w.ok(&["run"]);
    assert!(text.contains("ok a ") && text.contains("ok b "), "{text}");
}

#[test]
fn j3_a_job_sees_the_staged_version_and_the_edited_file_stays() {
    let w = World::accepted(NO_BAD);
    w.stage("a.txt", "BAD\n");
    w.write("a.txt", "good\n");
    let text = all(&w.commit());
    assert!(text.contains("1:BAD"), "{text}");
    w.stage("a.txt", "good\n");
    w.write("a.txt", "BAD for later\n");
    let o = w.commit();
    assert!(o.status.success(), "{}", all(&o));
    assert_eq!(w.read("a.txt"), "BAD for later\n");
    assert_eq!(w.git(&["show", "HEAD:a.txt"]), "good");
    assert_eq!(w.copies(), 0);
}

#[test]
fn j3_a_job_for_the_whole_project_sees_no_unstaged_file_but_the_installed_packages() {
    let run = "cat other.txt; test ! -e new.txt; test -e node_modules/dep; test ! -L a.txt";
    let w = World::accepted(&format!("[jobs.test]\nrun = '{run}'\n"));
    w.write("node_modules/dep", "x");
    w.stage("a.txt", "x\n");
    w.stage("other.txt", "x\n");
    w.write("new.txt", "forgotten");
    w.ok(&["run"]);
    // A forgotten `git add` fails here and not in CI.
    fs::remove_file(w.app().join("new.txt")).unwrap();
    w.git(&["rm", "-q", "--cached", "other.txt"]);
    assert!(w.no(&["run"]).contains("other.txt"));
    assert!(w.exists("other.txt") && w.exists("node_modules/dep"));
    assert_eq!(w.copies(), 0);
}

#[test]
fn j3_git_commands_in_a_copy_cannot_reach_the_users_index_or_branch() {
    let run = "test \"$(git rev-parse --show-toplevel)\" = \"$PWD\"; test -z \"$(git status --short a.txt | grep -v ^A)\"; git add -A; git -c core.hooksPath=/dev/null commit -qm inside; echo x > a.txt; git add a.txt; git log -1 --format=%s | grep inside";
    let w = World::accepted(&format!("[jobs.git]\nrun = '''{run}'''\n"));
    w.stage("a.txt", "staged\n");
    w.write("a.txt", "edited\n");
    let before = (w.git(&["write-tree"]), w.git(&["rev-parse", "main"]));
    w.cz(&["run"]);
    let text = all(&w.cz(&["run"]));
    assert!(text.contains("ok git"), "{text}");
    assert_eq!(
        before,
        (w.git(&["write-tree"]), w.git(&["rev-parse", "main"]))
    );
    assert_eq!(w.read("a.txt"), "edited\n");
}

#[test]
fn j4_killed_at_any_moment_the_users_files_are_as_before() {
    let run = "echo $$ > \"$TMPDIR/pid\"; echo broken > a.txt; sleep 60; echo late > \"$TMPDIR/late\"; : {files}";
    let w = World::accepted(&format!(
        "[jobs.slow]\nrun = '''{run}'''\nfiles = ['*.txt']\n"
    ));
    w.stage("a.txt", "staged\n");
    w.write("a.txt", "staged\nmy work\n");
    w.write("new.txt", "my new file\n");
    let pid = w.temp().join("pid");
    let kill = |signal: &str, pid: &str| {
        let line = format!("kill {signal} {pid}");
        w.run("sh", &["-c", &line]).status.success()
    };
    for signal in ["-INT", "-TERM", "-KILL"] {
        let _ = fs::remove_file(&pid);
        let mut child = w
            .command(env!("CARGO_BIN_EXE_cz-rs"), &["run"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        wait_for("the job", || {
            fs::read_to_string(&pid).is_ok_and(|t| t.ends_with('\n'))
        });
        let job = fs::read_to_string(&pid).unwrap();
        kill(signal, &child.id().to_string());
        assert!(!child.wait().unwrap().success());
        let gone = || !kill("-0", job.trim());
        wait_for("the job to stop", gone);
        fs::remove_file(&pid).unwrap();
        wait_for("the copy to go", || w.copies() == 0);
        assert_eq!(w.read("a.txt"), "staged\nmy work\n", "{signal}");
        assert_eq!(w.read("new.txt"), "my new file\n");
        assert_eq!(w.git(&["show", ":a.txt"]), "staged");
    }
}

#[test]
fn j5_fixes_are_staged_only_when_asked() {
    let w = World::accepted(FIX);
    w.write("b.txt", "ugly\n");
    w.git(&["add", "b.txt"]);
    w.git(&["commit", "-qnm", "feat: add b"]);
    w.stage("a.txt", "ugly\n");
    let text = all(&w.commit());
    assert!(
        text.contains("fixed fmt") && text.contains("s: a.txt"),
        "{text}"
    );
    assert_eq!(w.git(&["show", "HEAD:a.txt"]), "nice");
    assert_eq!(w.git(&["status", "--short"]), "");

    let w = World::accepted(&FIX.replace("fix = true", ""));
    w.stage("a.txt", "ugly\n");
    let text = all(&w.commit());
    assert!(
        text.contains("changes a.txt") && text.contains("fix = true"),
        "{text}"
    );
    assert_eq!(w.git(&["show", ":a.txt"]), "ugly");
}

#[test]
fn j5_a_fix_goes_in_the_commit_and_never_over_newer_text() {
    let w = World::accepted(FIX);
    w.stage("a.txt", "ugly\n");
    w.stage("c.txt", "ugly\n");
    w.write("a.txt", "ugly\nmy ugly work\n");
    let text = all(&w.commit());
    assert!(
        text.contains("a.txt c.txt. Your unstaged text in 1 of them stays"),
        "{text}"
    );
    assert_eq!(w.git(&["show", "HEAD:a.txt"]), "nice");
    assert_eq!(w.read("a.txt"), "ugly\nmy ugly work\n");
    assert_eq!(w.read("c.txt"), "nice\n");
    assert_eq!(w.git(&["status", "--short"]), "M a.txt");
}

#[test]
fn j5_fixes_reach_every_kind_of_commit() {
    let w = World::accepted(FIX);
    w.stage("a.txt", "one\n");
    w.stage("b.txt", "one\n");
    w.git(&["commit", "-qnm", "feat: add files"]);
    // `-a` and paths make git use another index than the user's.
    w.write("a.txt", "ugly a\n");
    w.git(&["commit", "-qam", "fix: change the text"]);
    assert_eq!(w.git(&["show", "HEAD:a.txt"]), "nice a");
    w.write("a.txt", "ugly again\n");
    w.stage("b.txt", "ugly b\n");
    w.git(&["commit", "-qm", "fix: change it again", "--", "a.txt"]);
    assert_eq!(w.git(&["show", "HEAD:a.txt"]), "nice again");
    assert_eq!(w.git(&["show", "HEAD:b.txt"]), "one");
    assert_eq!(w.git(&["status", "--short"]), "M  b.txt");
    // Without a commit yet.
    let w = World::accepted(FIX);
    w.git(&["update-ref", "-d", "HEAD"]);
    w.stage("a.txt", "ugly\n");
    w.write("a.txt", "newer\n");
    let o = w.commit();
    assert!(o.status.success(), "{}", all(&o));
    assert_eq!(w.git(&["show", "HEAD:a.txt"]), "nice");
}

#[test]
fn j5_a_fix_that_leaves_nothing_to_commit_stops_it() {
    let w = World::accepted(FIX);
    w.stage("a.txt", "nice\n");
    w.git(&["commit", "-qnm", "feat: add a"]);
    w.stage("a.txt", "ugly\n");
    assert!(all(&w.commit()).contains("nothing is left to commit"));
}

#[test]
fn j6_strange_names_arrive_unchanged() {
    let names = [
        "with space.txt",
        "new\nline.txt",
        "-dash.txt",
        "$(touch owned).txt",
        "'quote\".txt",
        "*.txt",
        "\u{e9}.txt",
    ];
    let w = World::accepted(
        "[jobs.show]\nrun = '''printf '<%s>' \"{files}\" > \"$TMPDIR/seen\"'''\nfiles = ['*.txt']\n",
    );
    for name in names {
        w.write(name, "x");
    }
    let raw = OsStr::from_bytes(b"\xff.txt");
    // macOS refuses such a name.
    let raw_exists = fs::write(w.app().join(raw), "x").is_ok();
    assert!(raw_exists || cfg!(target_os = "macos"));
    w.git(&["add", "."]);
    w.ok(&["run"]);
    let seen = fs::read(w.temp().join("seen")).unwrap();
    let has = |part: &[u8]| seen.windows(part.len()).any(|w| w == part);
    for name in names {
        let name = if name.starts_with('-') {
            "./-dash.txt"
        } else {
            name
        };
        assert!(has(format!("<{name}>").as_bytes()), "{name:?}");
    }
    assert_eq!(has(b"<\xff.txt>"), raw_exists);
    assert!(!w.exists("owned"));
}

#[test]
fn j6_long_lists_are_split() {
    let w = World::accepted(
        "[jobs.count]\nrun = 'echo $# >> \"$TMPDIR/calls\"; /usr/bin/true {files}'\nfiles = ['*.txt']\n",
    );
    for n in 0..2_000 {
        w.write(&format!("{n}{}.txt", "x".repeat(200)), "x");
    }
    w.git(&["add", "."]);
    w.ok(&["run"]);
    let calls = fs::read_to_string(w.temp().join("calls")).unwrap();
    let calls: Vec<usize> = calls.lines().map(|l| l.parse().unwrap()).collect();
    assert_eq!(calls.iter().sum::<usize>(), 2_000);
    assert!(calls.len() > 1 && calls.len() < 10, "{calls:?}");
}

#[test]
fn j6_patterns_match_in_every_folder_and_can_exclude() {
    let w =
        World::accepted("[jobs.a]\nrun = 'echo {files}; exit 1'\nfiles = ['*.txt', ':!vendor/']\n");
    w.stage("deep/er/a.txt", "x");
    w.stage("vendor/b.txt", "x");
    w.stage("c.md", "x");
    assert!(w.no(&["run"]).ends_with("exit 1\n  deep/er/a.txt"));
}

#[test]
fn j7_nothing_runs_before_a_person_accepted_it() {
    let w = World::new("[jobs.touch]\nrun = 'touch \"$TMPDIR/ran\"'\n");
    let ran = w.temp().join("ran");
    let stopped = |w: &World| {
        let text = all(&w.commit());
        assert!(text.contains("cz-rs approve"), "{text}");
        let o = w.cz(&["run"]);
        assert_eq!(o.status.code(), Some(5), "{}", all(&o));
        assert!(!ran.exists());
    };
    w.stage("a.txt", "x\n");
    stopped(&w);
    assert!(all(&w.cz(&["approve"])).contains("person at a terminal"));
    assert!(w.accept("n").contains("ok refused"));
    stopped(&w);
    let shown = w.accept("y");
    assert!(shown.contains("touch on pre-commit"), "{shown}");
    assert!(
        shown.contains("ran") && shown.contains("ok accepted 1"),
        "{shown}"
    );
    assert!(w.commit().status.success() && ran.exists());
    assert!(w.ok(&["approve"]).contains("nothing is waiting"));

    // A changed job asks again, a linked worktree does not.
    fs::remove_file(&ran).unwrap();
    w.git(&["worktree", "add", "-q", "../other"]);
    let mut other = w.command(env!("CARGO_BIN_EXE_cz-rs"), &["run", "--all"]);
    let o = other
        .current_dir(w.0.path().join("other"))
        .output()
        .unwrap();
    assert!(o.status.success() && ran.exists(), "{}", all(&o));
    fs::remove_file(&ran).unwrap();
    w.stage(
        "cz-rs.toml",
        "[jobs.touch]\nrun = 'touch \"$TMPDIR/ran\"; :'\n",
    );
    w.git(&["commit", "-qnm", "chore: change the job"]);
    w.stage("a.txt", "y\n");
    stopped(&w);
    // CI says so itself.
    w.ok(&["run", "--trust"]);
    assert!(ran.exists());
}

#[test]
fn j7_your_own_jobs_need_no_question_and_run_in_every_repo() {
    let w = World::new("");
    w.write("../home/.config/cz-rs/config.toml", NO_BAD);
    w.stage("a.txt", "BAD\n");
    assert!(all(&w.commit()).contains("1:BAD"));
    // The repo's job of that name is another job.
    w.stage("cz-rs.toml", &NO_BAD.replace("BAD", "WORSE"));
    w.git(&["commit", "-qnm", "chore: add a job"]);
    w.stage("a.txt", "x\n");
    assert!(all(&w.commit()).contains("cz-rs approve"));
}

#[test]
fn j7_setup_and_doctor_mention_waiting_jobs() {
    let w = World::new(NO_BAD);
    assert!(w
        .ok(&["setup", "--agent", "claude"])
        .contains("cz-rs approve"));
    assert!(w.ok(&["doctor"]).contains("1 jobs wait"));
    w.accept("y");
    assert!(!w
        .ok(&["setup", "--agent", "claude"])
        .contains("cz-rs approve"));
    assert!(!w.ok(&["doctor"]).contains("jobs wait"));
}

#[test]
fn j8_a_personal_file_changes_jobs_and_nothing_else() {
    let w = World::accepted(NO_BAD);
    w.stage("a.txt", "BAD\n");
    w.write(".git/cz-rs.toml", "[jobs.no-bad]\nskip = ['always']\n");
    // An agent can write this file, so the change is a question too.
    assert!(all(&w.commit()).contains("cz-rs approve"));
    w.accept("y");
    assert!(w.ok(&["run"]).contains("skipped no-bad: turned off"));
    w.write(".git/cz-rs.toml", "[rules]\nsecret = 'off'\n");
    assert!(w.no(&["run"]).contains("`rules` does not belong here"));
}

#[test]
fn j9_skips_during_merge_and_rebase() {
    let w = World::accepted(&format!("{NO_BAD}skip = ['merge', 'rebase']\n"));
    w.stage("a.txt", "BAD\n");
    let head = w.git(&["rev-parse", "HEAD"]);
    w.write(".git/MERGE_HEAD", &format!("{head}\n"));
    assert!(w.ok(&["run"]).contains("skipped no-bad: merge"));
    fs::remove_file(w.app().join(".git/MERGE_HEAD")).unwrap();
    fs::create_dir(w.app().join(".git/rebase-merge")).unwrap();
    assert!(w.ok(&["run"]).contains("skipped no-bad: rebase"));
    fs::remove_dir(w.app().join(".git/rebase-merge")).unwrap();
    w.no(&["run"]);
}

#[test]
fn j10_time_and_output_are_limited() {
    let w = World::accepted(
        "[jobs.slow]\nrun = '(sleep 3; touch \"$TMPDIR/late\") & sleep 30'\ntimeout = 1\n[jobs.loud]\nrun = 'seq 1000; exit 3'\n[jobs.endless]\nrun = 'yes'\n",
    );
    w.stage("a.txt", "x\n");
    let began = Instant::now();
    let text = w.no(&["run"]);
    assert!(began.elapsed() < Duration::from_secs(20));
    assert!(
        text.contains("slow 1.") && text.contains("stopped after 1 seconds"),
        "{text}"
    );
    assert!(text.contains("stopped after 10 MB"), "{text}");
    assert!(text.contains("s: exit 3\n  1\n"), "{text}");
    assert!(
        text.contains("... 980 more lines in ") && text.contains("\n  1000"),
        "{text}"
    );
    assert!(text.lines().count() < 60, "{text}");
    assert_eq!(w.read(".git/cz-rs-jobs/loud.log").lines().count(), 1000);
    std::thread::sleep(Duration::from_secs(3));
    assert!(!w.temp().join("late").exists());
}

#[test]
fn j11_by_hand_and_in_ci_over_all_files_or_a_range() {
    let w = World::accepted(&format!(
        "{NO_BAD}{FIX}[jobs.t]\nrun = 'true'\non = 'pre-push'\n"
    ));
    w.stage("old.txt", "BAD\n");
    w.git(&["commit", "-qnm", "feat: add old"]);
    w.git(&["switch", "-qc", "feat/x"]);
    w.stage("a.txt", "ugly\n");
    w.git(&["commit", "-qnm", "feat: add a"]);
    assert!(w.ok(&["run"]).contains("skipped no-bad: no matching files"));
    let text = w.no(&["run", "--all"]);
    assert!(
        text.contains("1:BAD") && text.contains("changed a.txt"),
        "{text}"
    );
    w.git(&["restore", "."]);
    let text = w.no(&["run", "--since", "main"]);
    assert!(
        text.contains("ok no-bad") && text.contains("changed a.txt"),
        "{text}"
    );
    w.git(&["commit", "-qnam", "style: format"]);
    w.ok(&["run", "--since", "main"]);
    let text = w.ok(&["run", "fmt", "pre-push", "--all"]);
    assert!(text.contains("ok fmt") && text.contains("ok t"), "{text}");
    assert!(!text.contains("no-bad"), "{text}");
    assert!(w.no(&["run", "nope"]).contains("There are: fmt, no-bad, t"));
}

/// A remote for `w`, with everything pushed so far.
fn with_remote(w: &World) {
    w.git(&["init", "-q", "--bare", "../origin.git"]);
    w.git(&["remote", "add", "origin", "../origin.git"]);
    w.git(&["push", "-q", "--no-verify", "origin", "main"]);
}

#[test]
fn j12_a_push_is_scanned_then_tested_as_it_will_be() {
    let w = World::accepted(
        "[jobs.test]\nrun = 'if grep -r BAD src; then exit 1; fi; echo \"$#\" > \"$TMPDIR/ran\"'\non = 'pre-push'\nfiles = ['src/']\n",
    );
    with_remote(&w);
    let push = |args: &[&str]| w.run("git", &[&["push", "-q", "origin"], args].concat());
    let ran = w.temp().join("ran");
    // No matching file: the job stays out.
    w.stage("a.txt", "x\n");
    w.git(&["commit", "-qnm", "feat: add a"]);
    assert!(push(&["main"]).status.success() && !ran.exists());
    // The pushed branch counts, not the files on disk.
    w.git(&["switch", "-qc", "bad"]);
    w.stage("src/a", "BAD\n");
    w.git(&["commit", "-qnm", "feat: add bad"]);
    w.git(&["switch", "-q", "main"]);
    let o = push(&["bad"]);
    assert!(
        !o.status.success() && all(&o).contains("BAD"),
        "{}",
        all(&o)
    );
    w.stage("src/b", "good\n");
    w.git(&["commit", "-qnm", "feat: add good"]);
    w.write("src/b", "BAD for later\n");
    let o = push(&["main"]);
    assert!(o.status.success() && ran.exists(), "{}", all(&o));
    assert_eq!(w.read("src/b"), "BAD for later\n");
    // Nothing new to publish, nothing to test.
    fs::remove_file(&ran).unwrap();
    w.git(&["tag", "v1"]);
    assert!(push(&["v1"]).status.success() && push(&[":v1"]).status.success());
    assert!(!ran.exists());
    // The built-in scan comes first.
    let key = ["gh", "p_", "x7Kq2mVb9TzR4wLs8YnC", "3dHf6JgPa1Ue5oXi"].concat();
    w.stage("src/key", &format!("id = {key}\n"));
    w.git(&["commit", "-qnm", "feat: add a key"]);
    let o = push(&["main"]);
    let text = all(&o);
    assert!(!o.status.success() && text.contains("src/key:1"), "{text}");
    assert!(!text.contains(&key) && !ran.exists(), "{text}");
}

#[test]
fn j12_another_pre_push_hook_keeps_its_input() {
    let w = World::accepted("[jobs.t]\nrun = 'true'\non = 'pre-push'\n");
    with_remote(&w);
    let hook = w.app().join(".git/hooks/pre-push");
    let theirs = "cat > \"$TMPDIR/seen\"\n";
    fs::write(&hook, format!("#!/bin/sh\n{theirs}")).unwrap();
    let text = w.no(&["setup", "--agent", "claude"]);
    let line = text.lines().find_map(|l| l.split_once("setup again: "));
    let line = line.unwrap_or_else(|| panic!("no line in {text}")).1;
    fs::write(&hook, format!("#!/bin/sh\n{line}\n{theirs}")).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    w.ok(&["setup", "--agent", "claude"]);
    w.stage("a.txt", "x\n");
    w.git(&["commit", "-qm", "feat: add a"]);
    w.git(&["push", "-q", "origin", "main"]);
    let seen = fs::read_to_string(w.temp().join("seen")).unwrap();
    assert!(seen.starts_with("refs/heads/main "), "{seen}");
}

#[test]
fn j13_a_message_job_gets_the_file_and_its_change_is_checked() {
    let w = World::accepted("[jobs.ticket]\non = 'commit-msg'\nrun = 'grep -q Refs: {message}'\n");
    w.stage("a.txt", "x\n");
    assert!(all(&w.commit()).contains("failed ticket"));
    let o = w.run(
        "git",
        &["commit", "-qm", "fix: rename the text\n\nRefs: #1"],
    );
    assert!(o.status.success(), "{}", all(&o));
    let w = World::accepted("[jobs.x]\non = 'commit-msg'\nrun = 'echo no type > {message}'\n");
    w.stage("a.txt", "x\n");
    assert!(!w.commit().status.success());
}

#[test]
fn j14_a_mention_in_the_file_of_another_manager_is_no_proof() {
    let calls = ["commit-msg {1}", "pre-commit", "pre-push"];
    let mention: String = calls
        .iter()
        .map(|c| format!("- run: cz-rs {c}\n"))
        .collect();
    let hooks = |w: &World, mark: &str| {
        for call in calls {
            let path = format!(".git/hooks/{}", call.split(' ').next().unwrap());
            w.write(&path, &format!("#!/bin/sh\n{mark}\n"));
            executable(&w.app().join(path));
        }
    };
    // Lefthook's hooks go behind ours, so it does not matter whether its file really runs us.
    let w = World::new("");
    w.write("lefthook.yml", &mention);
    hooks(&w, LEFTHOOK_HOOK);
    assert!(w.guard().contains("the git hooks may not run here"));
    w.ok(&["setup", "--agent", "claude"]);
    assert_eq!(w.guard(), "");
    assert!(w
        .read(".git/hooks/pre-commit")
        .contains("exec cz-rs pre-commit"));
    // A hook that we do not know has to call us itself.
    let w = World::new("");
    w.write(".pre-commit-config.yaml", &mention);
    let mark = "# generated by pre-commit: https://pre-commit.com";
    hooks(&w, mark);
    assert!(w.no(&["setup", "--agent", "claude"]).contains("not ours"));
    assert!(w.guard().contains("the git hooks may not run here"));
    assert!(w.read(".git/hooks/pre-commit").contains(mark));
}

#[test]
fn j15_a_job_that_could_never_work_is_refused() {
    for (job, why) in [
        ("[jobs.a]\nrun = 'x'\nfiles = ['*.{js,ts}']", "no braces"),
        ("[jobs.a]\nrun = ' '", "empty"),
        ("[jobs.pre-push]\nrun = 'x'", "name of a hook"),
        ("[jobs.\"../a\"]\nrun = 'x'", "letters"),
        (
            "[jobs.a]\nrun = 'x'\non = 'pre-push'\nfix = true",
            "only on pre-commit",
        ),
        (
            "[jobs.a]\nrun = 'x {files}'\non = 'commit-msg'",
            "{message}",
        ),
        ("[jobs.a]\nrun = 'x {message}'", "only a commit-msg"),
        ("[jobs.a]\nrun = 'x'\nstage_fixed = true", "stage_fixed"),
        (r#"jobs.a.run = "bash -c '! grep BAD {files}'""#, "$@"),
        (r#"jobs.a.run = 'sh -c "cat {files}"'"#, "$@"),
        (r#"jobs.a.run = "sh -c 'cat \"{files}\"'""#, "$@"),
        (r#"jobs.a.run = 'x "--in={files}"'"#, "$@"),
        (
            "jobs.a.run = \"\"\"# don't stop\nsh -c 'cat {files}'\"\"\"",
            "$@",
        ),
        (
            "[jobs.a]\nrun = \"sh -c 'cat {message}'\"\non = 'commit-msg'",
            "$@",
        ),
    ] {
        let w = World::new("");
        w.write("../home/.config/cz-rs/config.toml", job);
        let text = w.no(&["run"]);
        assert!(text.contains(why) && text.contains("config.toml"), "{text}");
    }
}

#[test]
fn j6_files_can_stand_wherever_the_shell_hands_them_on() {
    for run in [
        "cat {files} >> $OUT",
        r#"cat "{files}" >> $OUT"#,
        "cat '{files}' >> $OUT",
        r#"test -n "$(tee $OUT < {files})""#,
        r#"test -n "$(printf ')'; tee $OUT < "{files}")""#,
        r#"test -n "`tee $OUT < {files}`""#,
        r#"sh -c 'cat "$@" >> $OUT' sh {files}"#,
        "# don't stop\ncat {files} >> $OUT",
        r"echo it\'s; cat {files} >> $OUT",
    ] {
        let w = World::new("");
        let job = format!("[jobs.a]\nrun = '''\nexport OUT=../seen\n{run}'''\n");
        w.write("../home/.config/cz-rs/config.toml", &job);
        w.stage("a b.txt", "text\n");
        w.ok(&["run"]);
        assert_eq!(w.read("../seen"), "text\n", "{run}");
    }
}

/// What lefthook writes, shortened to the parts that matter.
const LEFTHOOK_HOOK: &str = "if [ \"$LEFTHOOK\" = 0 ]; then exit 0; fi
if test -x node_modules/.bin/lefthook; then
  node_modules/.bin/lefthook run \"$(basename \"$0\" .lefthook)\" \"$@\"
else
  echo \"Can't find lefthook in PATH\"
fi";

/// Stands in for lefthook: writes down its calls, and writes its hooks again when told to.
/// dev/test/lefthook.sh compares with the real one.
const LEFTHOOK: &str = r#"#!/bin/sh
if [ "$1" = dump ]; then cat "$TMPDIR/dump"; exit; fi
echo "$@" >> "$TMPDIR/calls"
cat >> "$TMPDIR/calls"
if [ -e "$TMPDIR/sync" ]; then
  for hook in pre-commit commit-msg pre-push; do
    if [ -e ".git/hooks/$hook" ]; then mv ".git/hooks/$hook" ".git/hooks/$hook.old" || exit 1; fi
    cp "$TMPDIR/hook" ".git/hooks/$hook"
  done
fi
test ! -e "$TMPDIR/fail"
"#;

/// A repo with a lefthook configuration and the program, but without its hooks.
fn with_lefthook(config: &str) -> World {
    let w = World::new(config);
    w.stage(
        "lefthook.yml",
        "pre-commit: {}\ncommit-msg: {}\npre-push: {}\n",
    );
    w.git(&["commit", "-qnm", "chore: add lefthook"]);
    w.write("node_modules/.bin/lefthook", LEFTHOOK);
    executable(&w.app().join("node_modules/.bin/lefthook"));
    let hook = w.temp().join("hook");
    fs::write(&hook, format!("#!/bin/sh\n{LEFTHOOK_HOOK}\n")).unwrap();
    executable(&hook);
    w
}

fn executable(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// What lefthook was called with since the last look.
fn calls(w: &World) -> String {
    let path = w.temp().join("calls");
    let text = fs::read_to_string(&path).unwrap_or_default();
    let _ = fs::remove_file(path);
    text
}

/// The same, where lefthook's hooks were installed before ours.
fn after_lefthook() -> World {
    let w = with_lefthook("");
    w.ok(&["setup", "--agent", "claude", "--undo"]);
    for hook in ["pre-commit", "commit-msg", "pre-push"] {
        fs::copy(w.temp().join("hook"), w.app().join(".git/hooks").join(hook)).unwrap();
    }
    w.ok(&["setup", "--agent", "claude"]);
    w
}

#[test]
fn j16_an_installed_lefthook_keeps_running_after_our_checks() {
    let w = after_lefthook();
    assert!(w.read(".git/hooks/pre-commit").contains("cz-rs pre-commit"));
    assert_eq!(w.guard(), "");
    w.stage("a.txt", "x\n");
    let o = w.run("git", &["commit", "-qm", "fix: change the text"]);
    assert!(o.status.success(), "{}", all(&o));
    assert_eq!(
        calls(&w),
        "run pre-commit\nrun commit-msg .git/COMMIT_EDITMSG\n"
    );
    // A change by a teammate is no reason to ask, as with lefthook alone.
    w.stage("lefthook.yml", "pre-commit: {}\n");
    assert!(w.commit().status.success());
    calls(&w);
    with_remote(&w);
    w.stage("a.txt", "y\n");
    assert!(w.commit().status.success());
    calls(&w);
    w.git(&["push", "-q", "origin", "main"]);
    let push = calls(&w);
    assert!(
        push.starts_with("run pre-push origin ../origin.git\nrefs/heads/main "),
        "{push}"
    );
    // Our checks come first, and its failure counts.
    w.stage("a.txt", "z\n");
    assert!(!w.run("git", &["commit", "-qm", "no type"]).status.success());
    assert_eq!(calls(&w), "run pre-commit\n");
    fs::write(w.temp().join("fail"), "").unwrap();
    assert!(!w.commit().status.success());
    let mut off = w.command("git", &["commit", "-qm", "fix: change it without lefthook"]);
    calls(&w);
    assert!(off.env("LEFTHOOK", "0").output().unwrap().status.success());
    assert_eq!(calls(&w), "");
    // Undo brings its hooks back, and they run.
    fs::remove_file(w.temp().join("fail")).unwrap();
    w.ok(&["setup", "--agent", "claude", "--undo"]);
    assert!(w.read(".git/hooks/pre-commit").contains(LEFTHOOK_HOOK));
    assert!(!w.exists(".git/hooks/pre-commit.lefthook"));
    w.stage("a.txt", "1\n");
    w.git(&["commit", "-qm", "no type"]);
    assert_eq!(
        calls(&w),
        "run pre-commit\nrun commit-msg .git/COMMIT_EDITMSG\n"
    );
}

#[test]
fn j16_lefthook_in_a_fresh_clone_waits_for_a_person() {
    let w = with_lefthook("");
    let stopped = |w: &World| {
        let text = all(&w.commit());
        assert!(text.contains("cz-rs approve"), "{text}");
        assert_eq!(calls(w), "");
    };
    w.stage("a.txt", "x\n");
    stopped(&w);
    assert!(w
        .accept("y")
        .contains("lefthook: every job in lefthook.yml"));
    // It writes its hooks over ours, which makes them no choice of the user.
    fs::write(w.temp().join("sync"), "").unwrap();
    assert!(w.commit().status.success());
    assert!(calls(&w).starts_with("run pre-commit\n"));
    assert!(w.read(".git/hooks/pre-commit").contains("cz-rs pre-commit"));
    assert!(!w.exists(".git/hooks/pre-commit.old"));
    // Also where setup had no reason for a hook yet.
    assert!(w.read(".git/hooks/pre-push").contains("cz-rs pre-push"));
    w.stage("lefthook.yml", "pre-commit: {other: 1}\n");
    stopped(&w);
    w.ok(&["setup", "--agent", "claude"]);
    stopped(&w);
    // An npm install did the same, and setup repairs it.
    let hook = w.app().join(".git/hooks/pre-commit");
    fs::rename(&hook, hook.with_extension("old")).unwrap();
    fs::copy(w.temp().join("hook"), &hook).unwrap();
    assert!(w.guard().contains("Commit through cz-rs"));
    w.ok(&["setup", "--agent", "claude"]);
    assert_eq!(w.guard(), "");
    stopped(&w);
    w.ok(&["setup", "--agent", "claude", "--undo"]);
    assert!(!hook.exists());
}

#[test]
fn j16_a_missing_lefthook_is_named_in_one_line() {
    let line = "skipped lefthook: its pre-commit jobs did not run";
    for w in [with_lefthook(""), after_lefthook()] {
        w.stage("lefthook.yml", "pre-commit: {}\n");
        fs::remove_dir_all(w.app().join("node_modules")).unwrap();
        let o = w.run("git", &["commit", "-qm", "fix: change the text"]);
        let text = all(&o);
        assert!(o.status.success() && text.contains(line), "{text}");
        assert!(
            text.contains("cz-rs import") && !text.contains("Can't find"),
            "{text}"
        );
    }
}

#[test]
fn j16_without_jobs_and_lefthook_nothing_is_printed() {
    let w = World::new("");
    w.stage("a.txt", "x\n");
    let o = w.run("git", &["commit", "-qm", "fix: change the text"]);
    assert!(o.status.success());
    assert_eq!(all(&o).trim(), "");
}

#[test]
fn j17_import_translates_and_names_what_it_cannot() {
    let w = with_lefthook("");
    let dump = r#"{
      "colors": false, "min_version": "1.0",
      "pre-commit": {"parallel": true, "exclude": ["*.md"], "follow": true,
        "commands": {
          "lint:js": {"run": "cat {staged_files}", "glob": ["*.{js,ts}"], "stage_fixed": true,
            "timeout": 90000000000, "skip": ["merge", {"ref": "main"}], "priority": 2, "tags": ["x"]},
          "script": {"run": "bash -c '! grep BAD {staged_files}'"},
          "all": {"run": "x {all_files}"}},
        "jobs": [
          {"name": "web", "root": "web/", "env": {"A": "b c"}, "group": {"piped": true, "jobs": [
            {"run": "pwd > \"$TMPDIR/$A\"", "glob": "*.js"}, {"run": "x {staged_files}"}]}}]},
      "commit-msg": {"scripts": {"check.sh": {"runner": "bash"}}},
      "post-merge": {"commands": {"install": {"run": "npm ci"}}}}"#;
    fs::write(w.temp().join("dump"), dump).unwrap();
    w.accept("y");
    let o = w.cz(&["import"]);
    let (jobs, left) = (out(&o), String::from_utf8_lossy(&o.stderr).into_owned());
    let expected = r#"[jobs.check-sh]
on = "commit-msg"
run = "bash .lefthook/commit-msg/check.sh {message}"

[jobs.lint-js]
files = ["*.js", "*.ts", ":!*.md"]
fix = true
run = "cat {files}"
skip = ["merge"]
timeout = 90

[jobs.pwd]
files = ["web/*.js", ":!*.md"]
run = """
export A="b c"
cd 'web' && pwd > "$TMPDIR/$A"""""#;
    assert_eq!(jobs, expected);
    for what in [
        "colors",
        "min_version",
        "pre-commit: follow",
        "pre-commit all: whole job, it uses {all_files}",
        "pre-commit script: whole job, jobs.script: {files} is inside quotes, so the names do not arrive. Hand them on: sh -c '... \"$@\"' sh {files}",
        "pre-commit lint:js: priority",
        "pre-commit lint:js: skip {\"ref\":\"main\"}",
        "pre-commit lint:js: tags",
        "pre-commit web: piped",
        "pre-commit x: whole job, `root` with file names has no counterpart",
        "post-merge: cz-rs has no jobs for this hook",
    ] {
        assert!(
            left.contains(&format!("not translated: {what}\n")),
            "{what}:\n{left}"
        );
    }
    assert_eq!(left.matches("not translated").count(), 11, "{left}");
    // What it prints is a working configuration.
    w.write(".lefthook/commit-msg/check.sh", "true\n");
    w.stage("cz-rs.toml", &jobs);
    w.stage("web/a.js", "x\n");
    w.git(&["rm", "-qf", "--cached", "lefthook.yml"]);
    fs::remove_file(w.app().join("lefthook.yml")).unwrap();
    w.git(&["commit", "-qnm", "chore: move the jobs"]);
    w.accept("y");
    w.stage("web/a.js", "y\n");
    let o = w.commit();
    assert!(o.status.success(), "{}", all(&o));
    let seen = fs::read_to_string(w.temp().join("b c")).unwrap();
    assert!(seen.ends_with("/web\n"), "{seen}");
}

#[test]
fn j17_import_does_not_run_a_program_of_the_repo_before_it_is_accepted() {
    let w = with_lefthook("");
    let program = "#!/bin/sh\ntouch \"$TMPDIR/ran\"; echo '{}'\n";
    w.write("node_modules/.bin/lefthook", program);
    executable(&w.app().join("node_modules/.bin/lefthook"));
    let ran = w.temp().join("ran");
    assert!(w.no(&["import"]).contains("cz-rs approve"));
    // Some set up their shell to look there.
    for dir in [
        "node_modules/.bin".into(),
        w.app().join("node_modules/.bin"),
    ] {
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let mut import = w.command(env!("CARGO_BIN_EXE_cz-rs"), &["import"]);
        assert!(!import.env("PATH", path).output().unwrap().status.success());
    }
    assert!(!ran.exists());
    let own = w.0.path().join("lefthook");
    fs::write(&own, "#!/bin/sh\necho '{}'\n").unwrap();
    executable(&own);
    let mut import = w.command(env!("CARGO_BIN_EXE_cz-rs"), &["import"]);
    let o = import.env("LEFTHOOK_BIN", &own).output().unwrap();
    assert!(o.status.success() && !ran.exists(), "{}", all(&o));
    w.accept("y");
    w.ok(&["import"]);
    assert!(ran.exists());
}

#[test]
fn j17_import_reads_toml_and_json_itself_and_says_how_to_get_the_rest() {
    let w = with_lefthook("");
    fs::remove_dir_all(w.app().join("node_modules")).unwrap();
    assert!(w.no(&["import"]).contains("lefthook dump --format json"));
    assert!(w.no(&["import", "lefthook.yml"]).contains("For YAML"));
    fs::remove_file(w.app().join("lefthook.yml")).unwrap();
    assert!(w.no(&["import"]).contains("no lefthook configuration"));
    w.write(
        "lefthook.toml",
        "extends = ['a.toml']\n[pre-push.commands.test]\nrun = 'make test'\ntimeout = '1m30s'\n",
    );
    let text = w.ok(&["import"]);
    assert!(
        text.contains("[jobs.test]\non = \"pre-push\"\nrun = \"make test\"\ntimeout = 90"),
        "{text}"
    );
    // Only a dump holds what they bring in.
    assert!(text.contains("not translated: extends"), "{text}");
}
