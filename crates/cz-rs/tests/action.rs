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
                "git clone -q --depth 1 --no-single-branch file://{}/origin work",
                self.0.path().display()
            ),
        );
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install/ci.sh");
        let mut c = self.command("work", script.to_str().unwrap());
        c.env_remove("GITHUB_EVENT_NAME").env_remove("GITHUB_SHA");
        c.env("CZ_DEFAULT", "main");
        for name in ["CZ_VERSION", "CZ_TITLE", "CZ_BASE"] {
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
    for line in ["ok no secrets found", "ok title", "ok good "] {
        assert!(text.contains(line), "{text}");
    }
    assert!(!text.contains("error"), "{text}");
}

#[test]
fn one_run_shows_a_removed_secret_a_bad_title_and_a_failed_job() {
    let w = World::new();
    let base = w.commit("cz-rs.toml", JOB, "chore: add a job");
    let token = token();
    w.commit("key", &token, "feat: add a key");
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

/// Not a real token, and built here so that no scanner takes this file for a leak.
fn token() -> String {
    let end: String = (0..36)
        .map(|i| char::from(b'a' + (i * 7 % 26) as u8))
        .collect();
    format!("ghp_{end}")
}

#[test]
fn a_first_push_is_checked_from_where_the_branch_left_main() {
    let w = World::new();
    w.commit("cz-rs.toml", JOB, "chore: add a job");
    w.commit("old", "bad", "feat: add old");
    w.sh("origin", "git switch -qc feat/b");
    w.commit("b", "b", "feat: add b");
    let zeros = "0".repeat(40);
    let (code, text) = w.run(&[("CZ_BASE", &zeros)]);
    assert_eq!(code, 0, "old is not from this branch: {text}");
    w.commit("key", &token(), "feat: add a key");
    w.commit("key", "", "fix: remove the key");
    for base in [zeros.as_str(), &"1".repeat(40), ""] {
        let (code, text) = w.run(&[("CZ_BASE", base)]);
        assert!(code == 1 && text.contains("key:1: GitHub token"), "{text}");
    }
}

#[test]
fn a_first_push_of_main_reads_its_whole_history() {
    let w = World::new();
    w.commit("key", &token(), "feat: add a key");
    w.commit("key", "", "fix: remove the key");
    let (code, text) = w.run(&[]);
    assert!(code == 1 && text.contains("key:1: GitHub token"), "{text}");
}

#[test]
fn a_title_that_only_a_local_commit_may_have_is_refused() {
    let w = World::new();
    let base = w.commit("b", "b", "feat: add b");
    for title in [
        "#12 fix thing",
        "  ",
        "fixup! feat: a",
        "squash! x",
        "amend! x",
    ] {
        let (code, text) = w.run(&[("CZ_BASE", &base), ("CZ_TITLE", title)]);
        assert!(
            code == 1 && text.contains("error: the title"),
            "{title}: {text}"
        );
    }
}

#[test]
fn it_installs_the_version_of_the_action_and_then_checks() {
    let w = World::new();
    let base = w.commit("b", "b", "feat: add b");
    let place = format!("releases/download/v{}", env!("CARGO_PKG_VERSION"));
    fs::create_dir_all(w.at(&place)).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
    let make = format!(
        "for t in x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-apple-darwin aarch64-apple-darwin; do
           tar -czf cz-rs-$t.tar.gz -C '{}' cz-rs; done
         (sha256sum *.gz || shasum -a 256 *.gz) > SHA256SUMS",
        bin.display()
    );
    w.sh(&place, &make);
    let releases = format!("file://{}", w.at("releases").display());
    let temp = w.at("temp").display().to_string();
    let path = std::env::var("PATH").unwrap();
    let env = [
        ("PATH", path.as_str()),
        ("CZ_RS_RELEASES", &releases),
        ("RUNNER_TEMP", &temp),
        ("CZ_BASE", &base),
    ];
    let (code, text) = w.run(&env);
    assert_eq!(code, 0, "{text}");
    for line in [" installed in ", "ok no secrets found"] {
        assert!(text.contains(line), "{text}");
    }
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
