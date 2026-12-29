//! `install/ci.sh`, which the GitHub action runs, in real repositories. The installer has its own
//! tests in dev/test/install.sh.
#![cfg(unix)]
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

struct World(TempDir);

impl World {
    /// `origin` with one commit, and a clone.
    fn new() -> Self {
        let w = World(TempDir::new().unwrap());
        w.sh(".", "git init -q -b main origin && cd origin && git config user.name T && git config user.email t@example.com");
        w.commit("a", "a", "chore: start");
        w
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn command(&self, dir: &str, program: &str) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let mut c = Command::new(program);
        c.current_dir(self.at(dir))
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("HOME", self.at("home"));
        c
    }
    fn sh(&self, dir: &str, line: &str) -> String {
        let o = self.command(dir, "sh").args(["-c", line]).output().unwrap();
        assert!(o.status.success(), "{line}: {o:?}");
        String::from_utf8(o.stdout).unwrap().trim().into()
    }
    fn commit(&self, file: &str, text: &str, message: &str) -> String {
        fs::write(self.at("origin").join(file), text).unwrap();
        self.sh(
            "origin",
            &format!("git add . && git commit -qm '{message}'"),
        );
        self.sh("origin", "git rev-parse HEAD")
    }
    /// Runs the script in a checkout with only the newest commit, as actions/checkout makes it.
    fn run(&self, env: &[(&str, &str)]) -> (i32, String) {
        let _ = fs::remove_dir_all(self.at("work"));
        self.sh(
            ".",
            &format!(
                "git clone -q --depth 1 file://{}/origin work",
                self.0.path().display()
            ),
        );
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install/ci.sh");
        let mut c = self.command("work", script.to_str().unwrap());
        c.env_remove("GITHUB_EVENT_NAME").env_remove("GITHUB_SHA");
        for name in ["CZ_VERSION", "CZ_REF", "CZ_TITLE", "CZ_BASE"] {
            c.env(name, "");
        }
        let o = c
            .env("CZ_JOBS", "true")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        let text = [o.stdout, o.stderr].concat();
        (o.status.code().unwrap(), String::from_utf8(text).unwrap())
    }
}

const JOB: &str = "[jobs.good]\nrun = \"! grep -l bad {files}\"\n";

#[test]
fn a_good_change_passes_with_the_default_checkout() {
    let w = World::new();
    let base = w.commit("cz-rs.toml", JOB, "chore: add a job");
    w.commit("b", "b", "feat: add b");
    let (code, text) = w.run(&[("CZ_BASE", &base), ("CZ_TITLE", "feat: add b")]);
    assert_eq!(code, 0, "{text}");
    for line in ["ok no secrets found", "ok feat: add b", "ok good "] {
        assert!(text.contains(line), "{text}");
    }
    assert!(!text.contains("error"), "{text}");
}

#[test]
fn one_run_shows_a_removed_secret_a_bad_title_and_a_failed_job() {
    let w = World::new();
    let base = w.commit("cz-rs.toml", JOB, "chore: add a job");
    let token: String = (0..36)
        .map(|i| char::from(b'a' + (i * 7 % 26) as u8))
        .collect();
    w.commit("key", &format!("ghp_{token}"), "feat: add a key");
    w.commit("key", "bad", "fix: remove the key");
    let (code, text) = w.run(&[("CZ_BASE", &base), ("CZ_TITLE", "fixed $(touch pwned)")]);
    assert_eq!(code, 1, "{text}");
    for line in [
        "key:1: GitHub token",
        "error: header is not",
        "failed good ",
    ] {
        assert!(text.contains(line), "{text}");
    }
    assert!(!text.contains(&token) && !w.at("work/pwned").exists());
}

#[test]
fn a_repo_without_jobs_or_with_jobs_off_passes() {
    let w = World::new();
    let base = w.commit("b", "bad", "feat: add b");
    assert_eq!(w.run(&[("CZ_BASE", &base)]).0, 0);
    // Also a title in a repo whose commit-msg jobs nobody can accept here.
    let jobs = format!("{JOB}[jobs.message]\non = \"commit-msg\"\nrun = \"false\"\n");
    w.commit("cz-rs.toml", &jobs, "chore: add jobs");
    let (code, text) = w.run(&[
        ("CZ_BASE", &base),
        ("CZ_TITLE", "feat: add b"),
        ("CZ_JOBS", "false"),
    ]);
    assert_eq!(code, 0, "{text}");
}

#[test]
fn a_new_branch_is_checked_as_a_whole() {
    let w = World::new();
    w.commit("cz-rs.toml", JOB, "chore: add a job");
    w.commit("b", "bad", "feat: add b");
    let (code, text) = w.run(&[("CZ_BASE", &"0".repeat(40))]);
    assert!(code == 1 && text.contains("failed good "), "{text}");
}

#[test]
fn a_pull_request_does_not_answer_for_commits_that_main_got_since() {
    let w = World::new();
    let old = w.commit("cz-rs.toml", JOB, "chore: add a job");
    w.sh("origin", "git switch -qc feat/b");
    w.commit("b", "b", "feat: add b");
    w.sh("origin", "git switch -q main");
    w.commit("c", "bad", "feat: add c");
    w.sh("origin", "git merge -q --no-edit feat/b");
    let head = w.sh("origin", "git rev-parse HEAD");
    let event = [
        ("CZ_BASE", old.as_str()),
        ("GITHUB_EVENT_NAME", "pull_request"),
    ];
    assert_eq!(w.run(&event).0, 1, "c counts without the merge commit");
    let (code, text) = w.run(&[event[0], event[1], ("GITHUB_SHA", &head)]);
    assert_eq!(code, 0, "{text}");
}

#[test]
fn pull_request_target_is_refused() {
    let (code, text) = World::new().run(&[("GITHUB_EVENT_NAME", "pull_request_target")]);
    assert!(
        code == 1 && text.contains("Use: on: pull_request"),
        "{text}"
    );
}
