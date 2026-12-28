//! What the tool costs the people and agents who use it: refusals that say how to go on, and
//! questions asked once.
use std::{
    fs,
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
        let r = Repo(TempDir::new().unwrap());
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
    fn message(&self) -> String {
        out(&self.git(&["log", "-1", "--format=%B"]))
    }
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
