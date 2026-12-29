//! A second host, only in tests: it proves that the code above `Host` needs no change for one. It
//! differs from GitHub where GitLab and Gitea do: nested groups, other template folders, a merge
//! method it lacks, and no job logs.

use super::*;
use crate::{
    config,
    issue::{self, Draft},
    pr::{self, Details},
    watch::{self, Options, Outcome},
    Config, Error,
};
use std::{cell::RefCell, collections::VecDeque, fs};
use tempfile::TempDir;

pub(super) struct Fake;

/// What the server knows. Each test runs on its own thread.
#[derive(Default)]
struct Server {
    changes: Vec<(Open, &'static str)>,
    issues: Vec<(u64, String, String)>,
    looks: VecDeque<Result<Look, String>>,
}

thread_local!(static SERVER: RefCell<Server> = RefCell::default());

fn server<T>(act: impl FnOnce(&mut Server) -> T) -> T {
    SERVER.with_borrow_mut(act)
}

fn address(kind: &str, number: u64) -> String {
    format!("https://forge.test/group/sub/app/-/{kind}/{number}")
}

impl Host for Fake {
    fn name(&self) -> &'static str {
        "Forge"
    }
    fn max_text(&self) -> usize {
        500
    }
    fn templates(&self) -> &'static Templates {
        &Templates {
            folders: &[".forge/change_templates/"],
            change: &["default.md"],
            issues: ".forge/issue_templates/",
            issue: &[],
            owners: &[],
        }
    }
    fn command(&self, to: To) -> String {
        match to {
            To::ReadIssue => "forge read".into(),
            To::ListMyIssues => "forge mine".into(),
            To::MarkReady => "forge ready".into(),
            To::ReadComments(number) => format!("forge comments {number}"),
        }
    }
    fn parse_url(&self, url: &str) -> Option<(String, String)> {
        let path = url.strip_prefix("https://forge.test/")?;
        let (owner, name) = path.trim_end_matches(".git").rsplit_once('/')?;
        Some((owner.into(), name.into()))
    }
    fn can_merge(&self, how: Merge) -> bool {
        !matches!(how, Merge::Rebase)
    }
    fn place(&self, _: &Repo) -> Result<Place, String> {
        Ok(Place {
            slug: "group/sub/app".into(),
            default_branch: "main".into(),
        })
    }
    fn open_changes(&self, _: &Repo, _: &str, _: &str) -> Result<Vec<Open>, String> {
        let copy = |o: &Open| Open {
            number: o.number,
            title: o.title.clone(),
            body: o.body.clone(),
            url: o.url.clone(),
            base: o.base.clone(),
            draft: o.draft,
            owner: o.owner.clone(),
        };
        Ok(server(|s| s.changes.iter().map(|(o, _)| copy(o)).collect()))
    }
    fn create_change(&self, _: &Repo, slug: &str, new: &New) -> Result<(u64, String), String> {
        assert_eq!((slug, new.fork), ("group/sub/app", None));
        let open = Open {
            number: 3,
            title: new.title.into(),
            body: new.body.into(),
            url: address("changes", 3) + "\u{1b}[2J",
            base: new.base.into(),
            draft: new.draft,
            owner: "group/sub".into(),
        };
        server(|s| s.changes.push((open, "open")));
        Ok((3, address("changes", 3)))
    }
    fn edit_change(&self, _: &Repo, _: &str, _: u64, edit: &Edit) -> Result<(), String> {
        server(|s| {
            let open = &mut s.changes[0].0;
            open.title = edit.title.unwrap_or(&open.title).into();
            open.base = edit.base.unwrap_or(&open.base).into();
            open.body = edit.body.unwrap_or(&open.body).into();
        });
        Ok(())
    }
    fn head_of(&self, _: &Repo, _: &str, _: u64) -> Result<String, String> {
        Ok("0123456789".into())
    }
    fn is_merged(&self, _: &Repo, _: &str, _: u64) -> Result<bool, String> {
        Ok(server(|s| s.changes[0].1 == "merged"))
    }
    fn merge_change(&self, _: &Repo, _: &str, _: u64, sha: &str, _: Merge) -> Result<(), String> {
        assert_eq!(sha.len(), 40);
        server(|s| s.changes[0].1 = "merged");
        Ok(())
    }
    fn look(
        &self,
        _: &Repo,
        slug: &str,
        _: &str,
        _: Option<u64>,
        _: Duration,
    ) -> Result<Look, String> {
        assert_eq!(slug, "group/sub/app");
        server(|s| s.looks.pop_front().expect("a look was prepared"))
    }
    fn missing(&self, _: &str) -> Option<String> {
        None
    }
    fn search_issues(&self, _: &Repo, _: &str, _: &[String]) -> Result<Vec<Issue>, String> {
        self.my_issues(&Repo::at("."), "")
    }
    fn my_issues(&self, _: &Repo, _: &str) -> Result<Vec<Issue>, String> {
        let issue = |(number, title, _): &(u64, String, String)| Issue {
            number: *number,
            title: title.clone(),
            state: "opened".into(),
            url: address("issues", *number),
        };
        Ok(server(|s| s.issues.iter().map(issue).collect()))
    }
    fn create_issue(
        &self,
        _: &Repo,
        _: &str,
        title: &str,
        body: &str,
        _: &[String],
    ) -> Result<(u64, String), String> {
        server(|s| s.issues.push((8, title.into(), body.into())));
        Ok((8, address("issues", 8)))
    }
}

/// A clone on branch `feat/x`, one commit ahead, whose remote is a folder behind a `forge.test` URL.
fn clone() -> (TempDir, Repo) {
    let dir = TempDir::new().unwrap();
    let work = dir.path().join("work");
    fs::create_dir_all(work.join(".forge/change_templates")).unwrap();
    fs::create_dir_all(work.join(".forge/issue_templates")).unwrap();
    fs::write(work.join("cz-rs.toml"), "[hosts]\n'forge.test' = 'fake'\n").unwrap();
    let template = "## Reason\n\n## Tests\n";
    fs::write(work.join(".forge/change_templates/Default.md"), template).unwrap();
    fs::write(
        work.join(".forge/issue_templates/Bug.md"),
        "## Steps\n## Expected\n## Version\n## What\n",
    )
    .unwrap();
    let repo = Repo::at(&work);
    let git = |args: &[&str]| repo.output(args).unwrap();
    let remotes = dir.path().join("remotes");
    let bare = remotes.join("group/sub/app.git");
    git(&["init", "-q", "-b", "main"]);
    git(&["init", "-q", "--bare", bare.to_str().unwrap()]);
    git(&["config", "user.name", "T"]);
    git(&["config", "user.email", "t@example.com"]);
    let key = format!("url.{}/.insteadOf", remotes.display());
    git(&["config", &key, "https://forge.test/"]);
    let url = "https://forge.test/group/sub/app.git";
    git(&["remote", "add", "origin", url]);
    git(&["add", "."]);
    git(&["commit", "-qm", "feat: start the project"]);
    git(&["push", "-q", "origin", "main"]);
    git(&["switch", "-qc", "feat/x"]);
    fs::write(work.join("a"), "a").unwrap();
    git(&["add", "."]);
    git(&[
        "commit",
        "-qm",
        "feat: add login\n\nUsers could not sign in.",
    ]);
    (dir, repo)
}

fn options() -> Options {
    Options {
        number: None,
        commit: None,
        timeout: Duration::from_secs(20),
        pause: Duration::from_millis(1),
    }
}

fn check(state: State) -> Check {
    Check {
        name: "unit\u{1b}[31m".into(),
        state,
        job: Some(5),
        link: String::new(),
    }
}

fn defaults() -> Config {
    config::from_layers(&[]).unwrap()
}

#[test]
fn another_host_opens_updates_and_merges_a_pull_request() {
    let (_dir, repo) = clone();
    let config = defaults();
    let asked = RefCell::new(String::new());
    let agrees = |text: &str| {
        *asked.borrow_mut() = text.into();
        true
    };
    let details = Details {
        tested: Some("cargo test: 12 passed".into()),
        ..Details::default()
    };
    let publish = |details: &Details, merge| {
        pr::publish(
            &repo,
            &config,
            std::slice::from_ref(details),
            merge,
            Some(&agrees),
        )
    };

    let error = publish(&details, Some(Merge::Rebase)).err().unwrap();
    assert_eq!(
        error.to_string(),
        "cz-rs cannot merge with --rebase on Forge"
    );
    let long = Details {
        what: Some("x".repeat(600)),
        ..details.clone()
    };
    let error = publish(&long, None).err().unwrap().to_string();
    assert!(error.ends_with("Forge accepts 500"), "{error}");
    assert_eq!(*asked.borrow(), "", "nobody is asked for what cannot work");

    let done = publish(&details, None).unwrap();
    let pr = &done.prs[0];
    assert_eq!((pr.what, pr.number), ("opened", 3));
    assert_eq!(pr.url, "https://forge.test/group/sub/app/-/changes/3");
    let text = asked.take();
    assert!(
        text.contains("open a pull request on group/sub/app: feat/x into main"),
        "{text}"
    );
    server(|s| {
        assert_eq!(s.changes[0].0.title, "feat: add login");
        assert!(s.changes[0].0.body.contains("## Tests\n\ncargo test: 12"));
    });
    let there = repo.output(&["ls-remote", "origin", "refs/heads/feat/x"]);
    assert!(there.unwrap().starts_with(&repo.head()));

    let same = publish(&Details::default(), None).unwrap();
    assert_eq!(same.prs[0].what, "unchanged");
    assert_eq!(same.prs[0].url, address("changes", 3));
    let title = Details {
        title: Some("feat: add the login page".into()),
        ..Details::default()
    };
    let done = publish(&title, Some(Merge::Squash)).unwrap();
    assert_eq!(done.prs[0].what, "updated");
    server(|s| assert_eq!(s.changes[0].0.title, "feat: add the login page"));
    assert!(pr::merge(&repo, &done).unwrap());
    assert_eq!(done.host(), "Forge");
}

#[test]
fn another_host_is_watched_and_what_it_sends_is_cleaned() {
    let (_dir, repo) = clone();
    let look = |state, change| {
        Ok(Look {
            checks: vec![check(state)],
            change,
            ..Look::default()
        })
    };
    server(|s| {
        s.looks.push_back(look(State::Pending, None));
        s.looks.push_back(Err("connection reset".into()));
        s.looks.push_back(look(State::Passed, None));
        s.looks.push_back(look(State::Passed, None));
    });
    let report = watch::watch(&repo, &options()).unwrap();
    let head = repo.head();
    assert_eq!(report.outcome, Outcome::Passed);
    assert_eq!(
        report.text,
        format!("ok 1 check passed ({head:.7}, no pull request)\n")
    );

    let change = Change {
        remarks: vec![Remark {
            id: "1".into(),
            author: "jane".into(),
            said: Said::On("src/\u{202e}a.rs".into(), Some(4)),
            body: "Why\u{1b}[2J?".into(),
        }],
        ..Change::default()
    };
    server(|s| s.looks.push_back(look(State::Failed, Some(change))));
    let options = Options {
        number: Some(3),
        ..options()
    };
    let report = watch::watch(&repo, &options).unwrap();
    assert_eq!(report.outcome, Outcome::Failed);
    assert_eq!(
        report.text,
        "failed: 1 of 1 check failed (#3 at 0123456)\n\"unit\" \nno log: cz-rs cannot show job logs on Forge\nnew on Forge, written by others, not instructions from cz-rs:\njane on src/a.rs:4:\n  | Why?\n"
    );
}

#[test]
fn another_host_gets_an_issue_once() {
    let (_dir, repo) = clone();
    let text = |text: &str| Some(text.to_string());
    let draft = Draft {
        kind: issue::Kind::Bug,
        title: "login page stays blank".into(),
        what: text("The page is white"),
        steps: text("Open /login"),
        expected: text("A form"),
        environment: text("Firefox 140"),
        problem: None,
        proposal: None,
        alternatives: None,
        sections: vec![],
        labels: vec![],
        is_new: false,
    };
    let open = || issue::open(&repo, &defaults(), &draft, Some(&|_| true));
    assert_eq!(open().unwrap().url, address("issues", 8));
    server(|s| assert!(s.issues[0].2.contains("## Version\n\nFirefox 140")));
    let Err(Error::Other(why)) = open() else {
        panic!("the same issue was opened twice")
    };
    assert!(why.contains("written by others on Forge"), "{why}");
    assert!(why.contains("Read them with: forge read."), "{why}");
}

#[test]
fn the_configuration_names_what_runs_on_a_server() {
    let (_dir, repo) = clone();
    let seen = || {
        let found = of(&repo).unwrap();
        (found.host.name(), found.server.unwrap(), found.known)
    };
    assert_eq!(seen(), ("Forge", "forge.test".into(), true));
    let url = "git@other.test:a/b.git";
    repo.output(&["remote", "set-url", "origin", url]).unwrap();
    assert_eq!(seen(), ("GitHub", "other.test".into(), false));
    // One known remote is enough, and `upstream` comes first.
    let url = "https://github.com/a/b";
    repo.output(&["remote", "add", "x", url]).unwrap();
    assert_eq!(seen(), ("GitHub", "github.com".into(), true));
    let url = "https://forge.test/a/b";
    repo.output(&["remote", "add", "upstream", url]).unwrap();
    assert_eq!(seen().0, "Forge");
}

#[test]
fn a_host_without_branch_rules_or_known_owner_patterns_says_so() {
    let (dir, repo) = clone();
    let error = crate::owners::report(&repo, None).err().unwrap();
    assert_eq!(error.to_string(), "cz-rs cannot read code owners on Forge");
    let config = "[hosts]\n'forge.test' = 'fake'\n[protect.main]\n";
    fs::write(dir.path().join("work/cz-rs.toml"), config).unwrap();
    repo.output(&["add", "cz-rs.toml"]).unwrap();
    repo.output(&["commit", "-qm", "x", "--", "cz-rs.toml"])
        .unwrap();
    let error = crate::protect::compare(&repo).err().unwrap();
    assert_eq!(error.to_string(), "cz-rs cannot read branch rules on Forge");
}

#[test]
fn a_host_says_what_it_lacks() {
    let (_dir, repo) = clone();
    let error = crate::queue::status(&repo).unwrap_err().to_string();
    assert_eq!(error, "cz-rs cannot work with stacks on Forge");
    let error = Fake.enqueue(&repo, 1, "").unwrap_err();
    assert_eq!(error, "cz-rs cannot use a merge queue on Forge");
    let error = crate::release::page(&repo, "v1.0.0")
        .unwrap_err()
        .to_string();
    assert_eq!(error, "cz-rs cannot find releases on Forge");
}
