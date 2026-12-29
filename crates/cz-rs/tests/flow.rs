//! Branches, worktrees, undo and releases in real repositories with a local bare remote.
//! Test names start with the requirement in SPEC-flow.md or SPEC-release.md.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

mod common;

/// A folder with `origin.git` and one clone, `app`.
struct World(TempDir);

/// Under the real path, as git prints it. On macOS the temp folder is behind a link.
fn folder() -> TempDir {
    let base = std::env::temp_dir().canonicalize().unwrap();
    TempDir::new_in(base).unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}
fn write(path: impl AsRef<Path>, text: &str) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

impl World {
    /// Without a remote.
    fn local() -> Self {
        let w = World(folder());
        w.run(w.0.path(), "git", &["init", "-q", "-b", "main", "app"]);
        w.git(&["config", "user.name", "T"]);
        w.git(&["config", "user.email", "t@example.com"]);
        w.save(&w.app(), "base", "one\ntwo\nthree\n", "chore: start");
        w
    }
    fn new() -> Self {
        let w = Self::local();
        w.run(
            w.0.path(),
            "git",
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        let origin = w.0.path().join("origin.git");
        w.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
        w.git(&["push", "-q", "-u", "origin", "main"]);
        w
    }
    fn app(&self) -> PathBuf {
        self.0.path().join("app")
    }
    fn tree(&self, name: &str) -> PathBuf {
        self.0.path().join("app-worktrees").join(name)
    }
    fn command(&self, dir: &Path, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(dir)
            .env(
                "PATH",
                format!(
                    "{}:{}:{path}",
                    self.0.path().join("bin").display(),
                    bin.display()
                ),
            )
            .env("HOME", self.0.path().join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    fn run(&self, dir: &Path, program: &str, args: &[&str]) -> Output {
        self.command(dir, program, args).output().unwrap()
    }
    fn cz_in(&self, dir: &Path, args: &[&str]) -> Output {
        self.run(dir, env!("CARGO_BIN_EXE_cz-rs"), args)
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.cz_in(&self.app(), args)
    }
    /// Runs `cz-rs`, expects success and returns what it printed.
    fn ok_in(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.cz_in(dir, args);
        assert!(o.status.success(), "{args:?}: {} {}", out(&o), err(&o));
        out(&o)
    }
    fn ok(&self, args: &[&str]) -> String {
        self.ok_in(&self.app(), args)
    }
    /// Runs `cz-rs`, expects it to refuse and returns everything it printed.
    fn no_in(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.cz_in(dir, args);
        assert_eq!(
            o.status.code(),
            Some(1),
            "{args:?}: {} {}",
            out(&o),
            err(&o)
        );
        format!("{}\n{}", out(&o), err(&o))
    }
    fn no(&self, args: &[&str]) -> String {
        self.no_in(&self.app(), args)
    }
    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.run(dir, "git", args);
        assert!(o.status.success(), "git {args:?}: {}", err(&o));
        out(&o)
    }
    fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.app(), args)
    }
    /// Writes a file and commits it with plain git.
    fn save(&self, dir: &Path, name: &str, text: &str, message: &str) {
        write(dir.join(name), text);
        self.git_in(dir, &["add", name]);
        self.git_in(dir, &["commit", "-qm", message]);
    }
    fn branches(&self) -> String {
        self.git(&["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"])
            .replace('\n', " ")
    }
    /// Someone else squash-merges a branch into the remote's main.
    fn squash(&self, branch: &str) {
        let other = self.0.path().join("other");
        if !other.exists() {
            self.git_in(self.0.path(), &["clone", "-q", "origin.git", "other"]);
            self.git_in(&other, &["config", "user.name", "O"]);
            self.git_in(&other, &["config", "user.email", "o@example.com"]);
        }
        self.git_in(&other, &["pull", "-q"]);
        self.git_in(&other, &["fetch", "-q", "../app", branch]);
        self.git_in(&other, &["merge", "-q", "--squash", "FETCH_HEAD"]);
        self.git_in(
            &other,
            &["commit", "-qm", &format!("feat: squash {branch}")],
        );
        self.git_in(&other, &["push", "-q"]);
    }
    /// Someone else commits to the remote's main.
    fn upstream(&self, name: &str, text: &str) {
        let other = self.0.path().join("other");
        if !other.exists() {
            self.git_in(self.0.path(), &["clone", "-q", "origin.git", "other"]);
            self.git_in(&other, &["config", "user.name", "O"]);
            self.git_in(&other, &["config", "user.email", "o@example.com"]);
        }
        self.git_in(&other, &["pull", "-q"]);
        self.save(&other, name, text, "feat: upstream work");
        self.git_in(&other, &["push", "-q"]);
    }
}

// Start

#[test]
fn f1_names_follow_conventional_branch() {
    let w = World::new();
    let text = w.ok(&["start", "feat/Add  Login_page!", "--issue", "12"]);
    assert!(
        text.starts_with("ok feat/issue-12-add-login-page from origin/main "),
        "{text}"
    );
    assert_eq!(text.lines().count(), 1);
    assert!(w
        .no(&["start", "doc/readme"])
        .contains("use one of: build chore ci docs feat fix"));
    assert!(w.no(&["start", "login"]).contains("<type>/"));
    assert!(w.no(&["start", "feat/!!"]).contains("after the slash"));
    w.ok(&["start", "release/v1.2.0"]);
}

#[test]
fn f2_f5_starts_from_the_fetched_base_without_upstream() {
    let w = World::new();
    w.upstream("new", "x");
    w.ok(&["start", "feat/a"]);
    assert!(w.app().join("new").exists());
    assert!(!w
        .run(&w.app(), "git", &["rev-parse", "@{u}"])
        .status
        .success());
}

#[test]
fn f2_an_unreachable_remote_stops_unless_offline() {
    let w = World::new();
    fs::rename(w.0.path().join("origin.git"), w.0.path().join("gone")).unwrap();
    let text = w.no(&["start", "feat/a"]);
    assert!(
        text.contains("could not fetch origin/main") && text.contains("--offline"),
        "{text}"
    );
    assert_eq!(w.branches(), "main");
    w.ok(&["start", "feat/a", "--offline"]);
}

#[test]
fn f2_works_without_a_remote_and_with_an_empty_one() {
    let w = World::local();
    assert!(w.ok(&["start", "feat/a"]).contains("from main "));
    w.run(w.0.path(), "git", &["init", "-q", "--bare", "empty.git"]);
    w.git(&["remote", "add", "origin", "../empty.git"]);
    assert!(w.ok(&["start", "feat/b"]).contains("from main "));
}

#[test]
fn f2_the_base_can_be_configured() {
    let w = World::new();
    w.git(&["branch", "next"]);
    w.git(&["push", "-q", "origin", "next"]);
    w.save(
        &w.app(),
        "cz-rs.toml",
        "[branch]\nbase = 'next'\n",
        "chore: configure",
    );
    assert!(w.ok(&["start", "feat/a"]).contains("from origin/next "));
}

#[test]
fn f3_many_agents_start_at_once() {
    let w = World::new();
    w.upstream("new", "x");
    let start = |name: &str| {
        let mut c = w.command(
            &w.app(),
            env!("CARGO_BIN_EXE_cz-rs"),
            &["start", name, "-w"],
        );
        c.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let names: Vec<_> = (0..16).map(|n| format!("feat/task-{n}")).collect();
    let running: Vec<_> = names.iter().map(|n| start(n)).collect();
    for child in running {
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", err(&o));
    }
    for n in 0..16 {
        let dir = w.tree(&format!("feat-task-{n}"));
        assert_eq!(
            w.git_in(&dir, &["branch", "--show-current"]),
            format!("feat/task-{n}")
        );
        assert!(dir.join("new").exists());
        assert_eq!(w.git_in(&dir, &["status", "--porcelain"]), "");
    }
    assert_eq!(w.git(&["branch", "--show-current"]), "main");

    let running: Vec<_> = (0..8).map(|_| start("fix/same")).collect();
    let won = running
        .into_iter()
        .filter_map(|c| c.wait_with_output().ok());
    assert_eq!(won.filter(|o| o.status.success()).count(), 1);
    assert_eq!(
        w.git_in(&w.tree("fix-same"), &["branch", "--show-current"]),
        "fix/same"
    );
}

#[test]
fn f4_a_dirty_tree_stays_unless_carried() {
    let w = World::new();
    write(w.app().join("draft"), "x");
    let text = w.no(&["start", "feat/a"]);
    assert!(
        text.contains("--worktree") && text.contains("--carry"),
        "{text}"
    );
    w.ok(&["start", "feat/a", "--worktree"]);
    assert!(!w.tree("feat-a").join("draft").exists());
    w.ok(&["start", "feat/b", "--carry"]);
    assert!(w.app().join("draft").exists());
}

#[test]
fn f6_a_failed_start_leaves_nothing() {
    let w = World::new();
    write(w.app().join("../taken/file"), "x");
    w.no(&["start", "feat/a", "--worktree=../taken"]);
    assert_eq!(w.branches(), "main");
    // An uncommitted change that the new branch would overwrite.
    w.upstream("base", "theirs\n");
    write(w.app().join("base"), "mine\n");
    w.no(&["start", "feat/a", "--carry"]);
    assert_eq!(w.branches(), "main");
    assert_eq!(fs::read_to_string(w.app().join("base")).unwrap(), "mine\n");
}

#[test]
fn f6_a_failing_or_killed_start_can_be_cleaned_up() {
    let w = World::new();
    let hook = w.app().join(".git/hooks/post-checkout");
    write(&hook, "#!/bin/sh\necho broken >&2; exit 1\n");
    w.run(&w.app(), "chmod", &["+x", hook.to_str().unwrap()]);
    assert!(w.no(&["start", "feat/a", "-w"]).contains("broken"));
    assert!(w.branches() == "main" && !w.tree("feat-a").exists());
    // Nothing is forced: what the hook wrote stays, and so does the branch.
    write(
        &hook,
        "#!/bin/sh\necho x > notes; echo broken >&2; exit 1\n",
    );
    let text = w.no(&["start", "feat/c", "-w"]);
    assert!(
        text.contains("feat/c and ") && text.contains("stay, look"),
        "{text}"
    );
    assert!(w.tree("feat-c").join("notes").exists());

    if !cfg!(target_os = "linux") {
        return; // The next part needs /proc.
    }
    // The hook kills cz-rs, its grandparent, once the folder exists.
    write(
        &hook,
        "#!/bin/sh\nkill -9 $(cut -d' ' -f4 /proc/$PPID/stat)\n",
    );
    assert_eq!(w.cz(&["start", "feat/a", "-w"]).status.code(), None);
    fs::remove_file(&hook).unwrap();
    let text = w.no(&["start", "feat/a", "-w"]);
    assert!(text.contains(w.tree("feat-a").to_str().unwrap()), "{text}");
    // What `trees open` advises for a folder that git had not finished.
    let dir = w.tree("feat-a");
    w.run(
        &w.app(),
        "git",
        &["worktree", "unlock", dir.to_str().unwrap()],
    );
    let all = ["restore", "--source=HEAD", "--staged", "--worktree", ":/"];
    w.git_in(&dir, &all);
    assert_eq!(w.git_in(&dir, &["status", "--porcelain"]), "");
    w.ok(&["start", "feat/b", "-w"]);
    assert!(w
        .no(&["finish", "feat/a"])
        .contains("no commits of its own"));
}

#[test]
fn start_from_a_linked_worktree_or_a_detached_head() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    w.ok_in(&w.tree("feat-a"), &["start", "feat/b", "-w"]);
    assert!(w.tree("feat-b").exists());
    w.git(&["switch", "-q", "--detach"]);
    w.ok(&["start", "feat/c"]);
    assert!(w.ok(&["undo"]).contains("removed feat/c"));
    assert_eq!(w.git(&["branch", "--show-current"]), "");
}

// Sync

#[test]
fn f7_sync_merges_and_keeps_every_commit() {
    let w = World::new();
    w.ok(&["start", "feat/a"]);
    w.save(&w.app(), "a", "a", "feat: add a");
    w.git(&["push", "-q", "-u", "origin", "feat/a"]);
    let own = w.git(&["rev-parse", "HEAD"]);
    assert!(w.ok(&["sync"]).contains("already has all"));
    w.upstream("new", "x");
    assert!(w.ok(&["sync"]).contains("1 new commits from origin/main"));
    assert_eq!(w.git(&["rev-parse", "HEAD^1"]), own);
    w.git(&["push", "-q"]);
    assert!(w.no(&["undo"]).contains("already pushed"));
}

#[test]
fn f7_the_base_only_fast_forwards() {
    let w = World::new();
    w.upstream("new", "x");
    w.ok(&["sync"]);
    assert!(w.app().join("new").exists());
    w.save(&w.app(), "mine", "x", "feat: on main by mistake");
    w.upstream("newer", "x");
    assert!(w.no(&["sync"]).contains("git switch -c"));
    assert!(!w.app().join("newer").exists());
}

#[test]
fn f8_sync_refuses_before_it_changes_anything() {
    let w = World::new();
    w.ok(&["start", "feat/a"]);
    w.upstream("new", "x");
    write(w.app().join("base"), "mine\n");
    assert!(w.no(&["sync"]).contains("Commit them first"));
    w.git(&["checkout", "-q", "base"]);
    w.git(&["switch", "-q", "--detach"]);
    assert!(w.no(&["sync"]).contains("detached"));
    assert!(!w.app().join("new").exists());
}

#[test]
fn f9_a_conflict_names_the_files_and_both_ways_out() {
    let w = World::new();
    w.ok(&["start", "feat/a"]);
    w.save(&w.app(), "base", "mine\n", "feat: change base");
    w.upstream("base", "theirs\n");
    let text = w.no(&["sync"]);
    assert!(text.contains("conflicts in: base"), "{text}");
    assert!(
        text.contains("git commit --no-edit") && text.contains("git merge --abort"),
        "{text}"
    );
    assert!(w.no(&["sync"]).contains("a merge is in progress"));
    assert!(w.no(&["undo"]).contains("git merge --abort"));
    w.git(&["merge", "--abort"]);
    assert_eq!(fs::read_to_string(w.app().join("base")).unwrap(), "mine\n");
}

// Finish

#[test]
fn f10_f13_finish_removes_a_squash_merged_branch_and_undo_restores_it() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, "a", "a\n", "feat: add a");
    w.save(&dir, "base", "ONE\ntwo\nthree\n", "feat: change base");
    let tip = w.git_in(&dir, &["rev-parse", "HEAD"]);
    assert!(w
        .no(&["finish", "feat/a"])
        .contains("2 commits are not merged"));
    w.squash("feat/a");
    // The base moves on and changes the same line again.
    w.upstream("base", "One!\ntwo\nthree\n");
    write(dir.join("target/debug/app"), "x");
    write(w.app().join(".git/info/exclude"), "target/\n");
    w.age(&dir);
    assert!(w
        .ok(&["finish", "--all", "--dry-run"])
        .contains("would remove feat/a"));
    assert!(dir.exists());
    let text = w.ok(&["finish", "feat/a"]);
    assert!(
        text.contains(&format!("git branch feat/a {}", &tip[..9])),
        "{text}"
    );
    assert!(!dir.exists() && !dir.parent().unwrap().exists());
    assert_eq!(w.branches(), "main");
    assert_eq!(w.ok(&["undo"]), "ok restored feat/a");
    assert_eq!(w.git_in(&dir, &["rev-parse", "HEAD"]), tip);
}

#[test]
fn f10_only_proven_merges_count() {
    let w = World::new();
    let app = w.app();
    // Fresh, and fresh after a sync: another agent may be about to use it.
    w.ok(&["start", "feat/fresh", "-w"]);
    w.upstream("new", "x");
    w.ok_in(&w.tree("feat-fresh"), &["sync"]);
    // Squash-merged, then one more commit.
    w.ok(&["start", "feat/more"]);
    w.save(&app, "m", "m\n", "feat: add m");
    w.squash("feat/more");
    w.save(&app, "m2", "m\n", "feat: add m2");
    // Commits that cancel each other out.
    w.ok(&["start", "feat/zero"]);
    w.save(&app, "z", "z\n", "feat: add z");
    w.git(&["rm", "-q", "z"]);
    w.git(&["commit", "-qm", "fix: remove z"]);
    // Same lines, other indentation.
    w.ok(&["start", "fix/indent"]);
    w.save(&app, "py", "if a:\n    b()\n    c()\n", "fix: add py");
    w.upstream("py", "if a:\n    b()\nc()\n");
    w.git(&["switch", "-q", "main"]);
    let text = w.ok(&["finish", "--all"]);
    for kept in [
        "kept feat/fresh: no commits of its own",
        "kept feat/more: 2 commits are not merged",
        "kept feat/zero: its commits change nothing",
        "kept fix/indent: 1 commits are not merged",
    ] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    assert!(!text.contains("removed"), "{text}");
}

#[test]
fn f10b_work_after_a_squash_merge_is_kept() {
    let w = World::new();
    w.save(
        &w.app(),
        "on",
        "debug=0\n\n\n\nend\n",
        "chore: add settings",
    );
    w.save(&w.app(), "NOTES.md", "base\n", "docs: add notes");
    w.save(
        &w.app(),
        ".gitattributes",
        "NOTES.md merge=ours\n",
        "chore: keep our notes",
    );
    w.git(&["config", "merge.ours.driver", "true"]);
    w.git(&["push", "-q"]);
    for name in ["back", "leak", "part", "again", "synced", "ours"] {
        w.ok(&["start", &format!("feat/{name}"), "-w"]);
    }
    // Merged, then a part is taken back.
    let dir = w.tree("feat-back");
    w.save(&dir, "feature", "x\n", "feat: add feature");
    w.save(&dir, "on", "debug=1\n\n\n\nend\n", "feat: turn it on");
    w.squash("feat/back");
    w.save(&dir, "on", "debug=0\n\n\n\nend\n", "fix: turn it off again");
    // The first commit alone was merged, and a file of it is gone since.
    let dir = w.tree("feat-leak");
    w.save(&dir, "leak", "x\n", "feat: add leak");
    w.save(&dir, "leak2", "x\n", "feat: add leak2");
    w.squash("feat/leak");
    w.git_in(&dir, &["rm", "-q", "leak"]);
    w.git_in(&dir, &["commit", "-qm", "fix: remove leak"]);
    // Merged twice. The second squash has the new line, and the base keeps the old one.
    let dir = w.tree("feat-part");
    w.save(&dir, "part", "debug=1\n\n\n\nend\n", "feat: add part");
    w.squash("feat/part");
    w.save(&dir, "part", "debug=0\n\n\n\nend\n", "fix: turn it off");
    w.upstream("part", "debug=1\n\n\n\nend\n\n");
    // Never merged, and the driver says that the base has it all.
    let dir = w.tree("feat-ours");
    w.save(
        &dir,
        "NOTES.md",
        "of the branch\n",
        "docs: add to the notes",
    );
    w.upstream("NOTES.md", "of the base\n");
    // Merged as a whole after a line changed twice.
    let dir = w.tree("feat-again");
    w.save(&dir, "again", "1\n", "feat: add again");
    w.save(&dir, "again", "2\n", "fix: change again");
    w.squash("feat/again");
    // The same, with a sync in between and more work on the same file of the base around it.
    let dir = w.tree("feat-synced");
    w.save(&dir, "synced", "1\n", "feat: add synced");
    w.upstream("base", "one\ntwo\nthree\nfour\n");
    w.ok_in(&dir, &["sync"]);
    w.save(&dir, "synced", "2\n", "fix: change synced");
    w.upstream("base", "one\ntwo\nthree\nfive\n");
    w.squash("feat/synced");

    for name in ["back", "leak", "part", "ours"] {
        let text = w.no(&["finish", &format!("feat/{name}")]);
        assert!(text.contains("commits are not merged"), "{text}");
    }
    for name in ["again", "synced"] {
        let text = w.ok(&["finish", &format!("feat/{name}")]);
        assert!(text.contains("removed"), "{text}");
    }
    let text = w.ok(&["trees"]);
    assert_eq!(text.matches(", not merged").count(), 4, "{text}");
}

#[test]
fn f10_merge_commits_rebases_and_fast_forwards_count() {
    let w = World::new();
    let app = w.app();
    for (name, how) in [("merge", "--no-ff"), ("fast", "--ff-only")] {
        w.ok(&["start", &format!("feat/{name}")]);
        w.save(&app, name, name, "feat: add it");
        w.git(&["switch", "-q", "main"]);
        w.git(&["pull", "-q"]);
        w.git(&["merge", "-q", "--no-edit", how, &format!("feat/{name}")]);
        w.git(&["push", "-q"]);
    }
    w.ok(&["start", "feat/rebase"]);
    w.save(&app, "r1", "1", "feat: add r1");
    w.save(&app, "r2", "2", "feat: add r2");
    w.upstream("new", "x");
    w.git(&["fetch", "-q"]);
    w.git(&["switch", "-q", "main"]);
    w.git(&["pull", "-q"]);
    w.git(&["cherry-pick", "feat/rebase~1", "feat/rebase"]);
    w.git(&["push", "-q"]);
    let text = w.ok(&["finish", "--all"]);
    assert_eq!(text.matches("removed ").count(), 3, "{text}");
    assert_eq!(w.branches(), "main");
}

#[test]
fn f11_f12_f14_finish_keeps_what_cannot_be_restored() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, "a", "a\n", "feat: add a");
    w.save(
        &dir,
        ".gitignore",
        ".env\nnode_modules/\n*.db\n*.log\n",
        "chore: ignore",
    );
    w.squash("feat/a");
    let finish = ["finish", "feat/a"];
    write(dir.join("notes"), "x");
    assert!(w.no(&finish).contains("uncommitted or untracked"));
    fs::remove_file(dir.join("notes")).unwrap();
    write(dir.join("a"), "changed\n");
    assert!(w.no(&finish).contains("uncommitted or untracked"));
    w.git_in(&dir, &["update-index", "--skip-worktree", "a"]);
    assert!(w.no(&finish).contains("a is hidden from git status"));
    w.git_in(&dir, &["update-index", "--no-skip-worktree", "a"]);
    w.git_in(&dir, &["checkout", "-q", "a"]);
    w.git(&["worktree", "lock", dir.to_str().unwrap()]);
    assert!(w.no(&finish).contains("is locked"));
    w.git(&["worktree", "unlock", dir.to_str().unwrap()]);
    write(dir.join("node_modules/x/index.js"), "x");
    write(dir.join(".env"), "s3cret");
    write(dir.join("app.db"), "s3cret");
    write(dir.join("debug.log"), "s3cret");
    let text = w.no(&finish);
    assert!(
        text.contains("restore: .env, app.db, debug.log. Save") && !text.contains("s3cret"),
        "{text}"
    );
    assert!(dir.join("node_modules/x/index.js").exists());
    let discard = ["finish", "feat/a", "--discard-ignored"];
    assert!(w.asks(&discard).contains("nothing was done"));
    w.approve(&w.app());
    w.ok(&discard);
    assert!(!dir.exists());
}

#[test]
fn f12b_work_inside_build_folders_is_not_lost() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, "a", "a\n", "feat: add a");
    w.save(
        &dir,
        ".gitignore",
        "target/\nnode_modules/\nbuild/*\n",
        "chore: ignore",
    );
    w.squash("feat/a");
    let origin = w.0.path().join("origin.git");
    // What a build or an install leaves: a clone with nothing of its own, and keys of a package.
    fs::create_dir_all(dir.join("target/deps")).unwrap();
    w.git_in(
        &dir,
        &["clone", "-q", origin.to_str().unwrap(), "target/deps/lib"],
    );
    write(dir.join("target/debug/app"), "x");
    write(dir.join("node_modules/tls/test/key.pem"), "x");
    let finish = ["finish", "feat/a"];
    assert!(w.ok(&["finish", "feat/a", "-n"]).contains("would remove"));

    let names = |says: &str| {
        let text = w.no(&finish);
        assert!(
            text.contains(&format!("restore: {says}. Save")),
            "{says}: {text}"
        );
    };
    for file in ["target/debug/.env", "node_modules/.env", "build/.env"] {
        write(dir.join(file), "s3cret");
        names(file);
        fs::remove_file(dir.join(file)).unwrap();
    }
    let lib = dir.join("target/deps/lib");
    write(lib.join("base"), "changed\n");
    names("target/deps/lib/");
    w.git_in(&lib, &["checkout", "-q", "base"]);
    w.git_in(&lib, &["config", "user.name", "T"]);
    w.git_in(&lib, &["config", "user.email", "t@example.com"]);
    w.save(&lib, "only-here", "x", "feat: only here");
    names("target/deps/lib/");
    fs::remove_dir_all(&lib).unwrap();
    // Someone may work in a worktree, also when nothing is changed there.
    w.git_in(
        &dir,
        &["worktree", "add", "-q", "-b", "feat/in", "target/in"],
    );
    names("target/in/");
    w.git(&[
        "worktree",
        "remove",
        dir.join("target/in").to_str().unwrap(),
    ]);
    w.ok(&finish);
}

#[test]
fn f12a_only_a_person_can_discard_ignored_files() {
    let w = World::new();
    for name in ["a", "b"] {
        w.ok(&["start", &format!("feat/{name}"), "-w"]);
        let dir = w.tree(&format!("feat-{name}"));
        if name == "a" {
            w.save(&dir, ".gitignore", ".env\nkeys/\n", "chore: ignore");
        }
        w.save(&dir, name, "x\n", "feat: add it");
        w.squash(&format!("feat/{name}"));
    }
    let (a, b) = (w.tree("feat-a"), w.tree("feat-b"));
    write(a.join(".env"), "s3cret");
    write(a.join("keys/one"), "s3cret");
    w.age(&a);
    w.age(&b);
    let finish = ["finish", "--discard-ignored", "feat/a"];
    let clean = ["trees", "clean", "--discard-ignored", "--apply"];
    for command in [&finish[..], &clean] {
        let text = w.asks(command);
        assert!(text.contains("`cz-rs approve`"), "{text}");
        assert!(a.join(".env").exists() && b.exists());
    }
    // Looking needs nobody.
    w.ok(&["finish", "-n", "--discard-ignored", "feat/a"]);
    w.ok(&["trees", "clean", "--discard-ignored"]);

    let shown = w.approve(&w.app());
    assert!(shown.contains(a.to_str().unwrap()), "{shown}");
    assert!(shown.contains(".env") && shown.contains("keys/one"));
    assert!(!shown.contains("feat-b") && !shown.contains("s3cret"));
    // The yes was for that list. A new file needs a new one, also inside a listed folder.
    write(a.join("keys/two"), "s3cret");
    w.asks(&clean);
    assert!(a.join("keys/two").exists());
    assert!(w.approve(&w.app()).contains("keys/two"));
    w.ok(&clean);
    assert!(!a.exists() && !b.exists());

    // Nothing to lose, so nothing to ask.
    w.ok(&["start", "feat/c", "-w"]);
    w.save(&w.tree("feat-c"), "c", "x\n", "feat: add c");
    w.squash("feat/c");
    w.ok(&["finish", "--discard-ignored", "feat/c"]);
}

#[test]
fn f12a_a_person_at_the_terminal_is_asked() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, ".gitignore", ".env*\n", "chore: ignore");
    w.squash("feat/a");
    write(dir.join(".env"), "s3cret");
    // The second file appears while the person reads, so the yes does not cover it.
    for (key, late, says) in [
        ("n", false, "not approved, nothing was done"),
        ("y", true, "cannot restore: .env2. Save"),
        ("y", false, "removed feat/a"),
    ] {
        let command = |program: &str, args: &[&str]| w.command(&w.app(), program, args);
        let finish = ["finish", "feat/a", "--discard-ignored"];
        let first = || {
            if late {
                write(dir.join(".env2"), "");
            }
        };
        let shown = common::answer_after(command, &finish, "Go ahead?", key, first);
        assert!(shown.contains(".env") && shown.contains(says), "{shown}");
        assert_eq!(dir.exists(), !says.starts_with("removed"), "{shown}");
    }
}

#[test]
fn f12a_a_long_list_is_cut_but_the_yes_covers_all_of_it() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, ".gitignore", ".env\nkeys/\n", "chore: ignore");
    w.squash("feat/a");
    for n in 0..150 {
        write(dir.join(format!("keys/{n:03}")), "x");
    }
    write(dir.join(".env"), "x");
    let finish = ["finish", "feat/a", "--discard-ignored"];
    w.asks(&finish);
    let shown = w.approve(&w.app());
    assert!(shown.contains(".env") && shown.contains("151 files in all, list "));
    assert!(!shown.contains("keys/149"));
    fs::rename(dir.join("keys/149"), dir.join("keys/new")).unwrap();
    w.asks(&finish);
    assert!(dir.exists());
}

#[test]
fn f11_an_operation_in_progress_keeps_the_worktree() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, "a", "a\n", "feat: add a");
    w.squash("feat/a");
    w.git_in(&dir, &["bisect", "start"]);
    assert!(w
        .no(&["finish", "feat/a"])
        .contains("bisect is in progress"));
    assert!(dir.exists());
}

#[test]
fn finish_the_current_branch() {
    let w = World::new();
    assert!(w.no(&["finish"]).contains("main branch"));
    w.ok(&["start", "feat/a"]);
    w.save(&w.app(), "a", "a\n", "feat: add a");
    w.squash("feat/a");
    assert!(w.ok(&["finish", "--all"]).contains("in use"));
    w.ok(&["finish"]);
    assert_eq!(w.git(&["branch", "--show-current"]), "main");
    w.ok(&["undo"]);
    assert_eq!(w.git(&["branch", "--show-current"]), "feat/a");

    w.ok(&["start", "feat/b", "-w"]);
    let dir = w.tree("feat-b");
    w.save(&dir, "b", "b\n", "feat: add b");
    w.squash("feat/b");
    let text = w.ok_in(&dir, &["finish"]);
    assert!(
        text.contains(&format!("cd '{}'", w.app().display())),
        "{text}"
    );
    assert!(!dir.exists());
    w.ok(&["undo"]);
    assert!(dir.join("b").exists());
}

#[test]
fn finish_a_branch_whose_folder_was_deleted_by_hand() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    w.save(&w.tree("feat-a"), "a", "a\n", "feat: add a");
    w.squash("feat/a");
    fs::remove_dir_all(w.tree("feat-a")).unwrap();
    w.ok(&["finish", "feat/a"]);
    assert_eq!(w.branches(), "main");
}

#[test]
fn f10a_finish_all_leaves_a_worktree_that_may_be_in_use() {
    let w = World::new();
    for name in ["recent", "running", "old"] {
        w.ok(&["start", &format!("feat/{name}"), "-w"]);
        let dir = w.tree(&format!("feat-{name}"));
        w.save(&dir, name, "x\n", "feat: add it");
        w.squash(&format!("feat/{name}"));
    }
    w.age(&w.tree("feat-running"));
    w.age(&w.tree("feat-old"));
    let folder = w.tree("feat-running").join("deep");
    fs::create_dir(&folder).unwrap();
    let mut process = w.command(&folder, "sleep", &["60"]).spawn().unwrap();
    let shown = w.ok(&["finish", "--all", "--dry-run"]);
    let done = w.ok(&["finish", "--all"]);
    let cleaned = w.ok(&["trees", "clean", "--apply", "--idle", "0"]);
    if cfg!(target_os = "linux") {
        w.ok(&["finish", "feat/running"]); // Elsewhere the process is not seen, and it is gone.
    }
    process.kill().unwrap();
    process.wait().unwrap();
    for text in [&shown, &done] {
        let kept = "kept feat/recent: merged, but used just now. Remove it anyway: cz-rs finish feat/recent";
        assert!(text.contains(kept), "{text}");
        assert!(text.contains("feat/old and "), "{text}");
        if cfg!(target_os = "linux") {
            let kept = format!("kept feat/running: merged, but process {} is", process.id());
            assert!(text.contains(&kept), "{text}");
        }
    }
    if cfg!(target_os = "linux") {
        assert!(cleaned.contains("kept feat/running: process "), "{cleaned}");
    }
    assert!(!w.tree("feat-running").exists());
}

// Undo

const ADD: [&str; 5] = ["commit", "--type", "feat", "--subject", "add a"];

#[test]
fn f15_undo_a_commit_keeps_its_changes_staged() {
    let w = World::new();
    w.ok(&["start", "feat/a"]);
    let before = w.git(&["rev-parse", "HEAD"]);
    write(w.app().join("a"), "a");
    w.git(&["add", "a"]);
    w.ok(&ADD);
    write(w.app().join("a"), "edited later");
    assert!(w.ok(&["undo"]).contains("changes are staged"));
    assert_eq!(w.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(w.git(&["show", ":a"]), "a");
    assert_eq!(
        fs::read_to_string(w.app().join("a")).unwrap(),
        "edited later"
    );
    assert!(w.no(&["undo"]).contains("nothing to undo"));
}

#[test]
fn f15_undo_the_first_commit_and_an_amend() {
    let w = World(folder());
    w.run(w.0.path(), "git", &["init", "-q", "-b", "main", "app"]);
    w.git(&["config", "user.name", "T"]);
    w.git(&["config", "user.email", "t@example.com"]);
    write(w.app().join("a"), "a");
    w.git(&["add", "a"]);
    w.ok(&ADD);
    w.ok(&["undo"]);
    assert_eq!(w.git(&["status", "--porcelain"]), "A  a");
    w.ok(&ADD);
    let first = w.git(&["rev-parse", "HEAD"]);
    w.ok(&[
        "commit",
        "--type",
        "fix",
        "--subject",
        "correct a",
        "--amend",
    ]);
    w.ok(&["undo"]);
    assert_eq!(w.git(&["rev-parse", "HEAD"]), first);
}

#[test]
fn f16_undo_refuses_published_or_later_work() {
    let w = World::new();
    w.ok(&["start", "feat/a"]);
    write(w.app().join("a"), "a");
    w.git(&["add", "a"]);
    w.ok(&ADD);
    w.git(&["push", "-q", "origin", "feat/a"]);
    let text = w.no(&["undo"]);
    assert!(
        text.contains("published") && text.contains("git revert"),
        "{text}"
    );
    w.save(&w.app(), "b", "b", "feat: add b");
    assert!(w.no(&["undo"]).contains("came after"));

    w.ok(&["start", "feat/b", "-w"]);
    let dir = w.tree("feat-b");
    write(dir.join("draft"), "x");
    assert!(w.no_in(&dir, &["undo"]).contains("untracked"));
    fs::remove_file(dir.join("draft")).unwrap();
    w.save(&dir, "b", "b", "feat: add b");
    assert!(w.no_in(&dir, &["undo"]).contains("came after"));
}

#[test]
fn f17_undo_a_start_only_in_its_own_worktree() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    w.ok(&["start", "feat/b", "-w"]);
    assert!(w.no(&["undo"]).contains("nothing to undo in this worktree"));
    assert!(w
        .ok_in(&w.tree("feat-a"), &["undo"])
        .contains("removed feat/a"));
    assert_eq!(w.branches(), "feat/b main");
    assert!(!w.tree("feat-a").exists() && w.tree("feat-b").exists());
}

#[test]
fn undo_a_sync_keeps_uncommitted_changes() {
    let w = World::new();
    w.ok(&["start", "feat/a"]);
    w.save(&w.app(), "a", "a", "feat: add a");
    let before = w.git(&["rev-parse", "HEAD"]);
    w.upstream("new", "x");
    w.ok(&["sync"]);
    write(w.app().join("a"), "edited");
    w.ok(&["undo"]);
    assert_eq!(w.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(fs::read_to_string(w.app().join("a")).unwrap(), "edited");
}

// Branch name rule

impl World {
    /// Commits something and returns what `cz-rs` said on stderr.
    fn commit_says(&self) -> String {
        let n = self.git(&["rev-list", "--count", "HEAD"]);
        self.stage(&format!("file-{n}"), "x");
        let o = self.cz(&ADD);
        assert!(o.status.success(), "{}", err(&o));
        err(&o)
    }
}

#[test]
fn f18_a_branch_name_is_questioned_once() {
    let w = World::new();
    for (name, better) in [
        ("My_Branch", "feat/my-branch"),
        ("Fix_Login", "fix/login"),
        ("docs/Read_Me", "docs/read-me"),
        ("someone/new page", "feat/new-page"),
        ("patch-1", "feat/patch-1"),
    ] {
        let name = name.replace(' ', "+");
        w.git(&["switch", "-q", "-c", &name, "main"]);
        let wanted = format!("warning: branch {name:?} is not <type>/<lowercase-words>. Rename it: git branch -m {better}");
        assert_eq!(w.commit_says(), wanted);
        assert_eq!(w.commit_says(), "", "{name}");
        // The command works as printed, and then nothing is left to say.
        w.git(&["switch", "-q", "main"]);
        w.git(&["branch", "-qD", &name]);
        w.git(&["switch", "-q", "-c", &name]);
        w.git(&["branch", "-m", better]);
        assert_eq!(w.commit_says(), "");
        w.git(&["switch", "-q", "main"]);
        w.git(&["branch", "-qD", better]);
    }
}

#[test]
fn f18_the_suggested_name_has_the_type_of_the_commit() {
    let w = World::new();
    let says = |branch: &str, message: &str| {
        w.git(&["switch", "-q", "-c", branch, "main"]);
        w.stage(branch, "x");
        err(&w.cz(&["commit", "-m", message]))
    };
    assert!(says("readme", "docs: describe the flags").ends_with("git branch -m docs/readme"));
    assert!(says("ann/parser", "fix(cli)!: read quotes").ends_with("git branch -m fix/parser"));
    // The branch says its type itself.
    assert!(says("Perf_Cache", "test: cover the cache").ends_with("git branch -m perf/cache"));
}

#[test]
fn f18_every_commit_type_and_the_usual_names_pass() {
    let w = World::new();
    for name in [
        "feat/a",
        "feature/a",
        "docs/read-me",
        "perf/x1.2",
        "develop",
        "release/2026_Q1",
        "hotfix/Now",
        "dependabot/npm_and_yarn/x-1.2.3",
        "renovate/Major_x",
        "123-add-login",
        "Issue-12",
        "ann/ABC-123_Login",
    ] {
        w.git(&["switch", "-q", "-c", name, "main"]);
        assert_eq!(w.commit_says(), "", "{name}");
    }
    w.git(&["switch", "-q", "--detach"]);
    assert_eq!(w.commit_says(), "");
    // `start` takes from the same list.
    w.git(&["switch", "-q", "main"]);
    w.ok(&["start", "docs/readme"]);
}

#[test]
fn f18_shared_branches_are_left_alone() {
    let w = World::new();
    // Published, with and without an upstream, or fetched from a fork.
    w.git(&["switch", "-q", "-c", "My_Branch"]);
    w.git(&["push", "-q", "origin", "My_Branch"]);
    assert_eq!(w.commit_says(), "");
    let fork = w.0.path().join("other.git");
    w.git(&["switch", "-q", "-c", "Their_Branch", "main"]);
    let name = fork.to_str().unwrap();
    w.git(&["config", "branch.Their_Branch.remote", name]);
    w.git(&["config", "branch.Their_Branch.merge", "refs/heads/patch-1"]);
    assert_eq!(w.commit_says(), "");
    // Starting from the base is not publishing.
    w.git(&["switch", "-q", "--track", "-c", "Mine", "origin/main"]);
    assert!(w.commit_says().contains("git branch -m feat/mine"));
}

#[test]
fn f18_a_project_can_block_or_ignore_names() {
    let w = World::new();
    w.git(&["switch", "-q", "-c", "Bad"]);
    let config = "[types]\ntask = 'Work'\n[rules]\nbranch-name = 'block'\n";
    w.save(&w.app(), "cz-rs.toml", config, "chore: configure");
    // Also on a branch that has commits already.
    w.stage("a", "x");
    let task = ["commit", "--type", "task", "--subject", "add a"];
    assert!(w.no(&task).contains("git branch -m task/bad"));
    w.git(&["branch", "-m", "task/bad"]);
    w.ok(&task);
    w.git(&["switch", "-q", "-c", "Quiet", "main"]);
    let config = "[rules]\nbranch-name = 'off'\n";
    write(w.0.path().join("home/.config/cz-rs/config.toml"), config);
    assert_eq!(w.commit_says(), "");
}

// Approval

impl World {
    /// Answers `cz-rs approve` in a real pseudo-terminal.
    fn approve(&self, dir: &Path) -> String {
        let command = |program: &str, args: &[&str]| self.command(dir, program, args);
        let shown = common::answer(command, &["approve"], "Allow this once?", "y");
        assert!(shown.contains("ok approved"), "{shown}");
        shown
    }
    fn stage(&self, name: &str, text: &str) {
        write(self.app().join(name), text);
        self.git(&["add", "--", name]);
    }
}

// Release

const CARGO: &str = "[package]\nname = \"app\" # the app\nversion = \"0.1.0\"\n";

impl World {
    /// A pushed project with release v0.1.0 and one feature after it.
    fn released() -> Self {
        let w = Self::new();
        w.save(&w.app(), "Cargo.toml", CARGO, "build: add manifest");
        w.git(&["tag", "-a", "v0.1.0", "-m", "v0.1.0"]);
        w.save(&w.app(), "a", "a", "feat: add login");
        w.git(&["push", "-q", "origin", "main", "v0.1.0"]);
        w
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.app().join(name)).unwrap()
    }
    fn remote(&self, args: &[&str]) -> String {
        self.git_in(&self.0.path().join("origin.git"), args)
    }
    fn hook(&self, path: PathBuf, text: &str) {
        write(&path, text);
        self.run(self.0.path(), "chmod", &["+x", path.to_str().unwrap()]);
    }
    /// Runs a command that must stop for approval, and returns what it says.
    fn asks(&self, args: &[&str]) -> String {
        let o = self.cz(args);
        assert_eq!(o.status.code(), Some(5), "{} {}", out(&o), err(&o));
        err(&o)
    }
    /// Asks for the push, approves it as the person, and repeats the command.
    fn push_release(&self, args: &[&str]) -> Output {
        assert!(self.asks(args).contains("cz-rs approve"));
        let shown = self.approve(&self.app());
        assert!(
            shown.contains("notes:") && shown.contains("release"),
            "{shown}"
        );
        self.cz(args)
    }
}

#[test]
fn l1_l3_l5_a_release_is_shown_approved_and_pushed() {
    let w = World::released();
    let head = w.git(&["rev-parse", "HEAD"]);
    let text = w.ok(&["release"]);
    for part in [
        "release 0.1.1 (last release: v0.1.0)",
        "Cargo.toml CHANGELOG.md",
        "tag v0.1.1",
        "- Add login",
        "CI: unknown",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let push = ["release", "--push"];
    assert!(w.asks(&push).contains("needs the user"));
    assert_eq!(
        w.git(&["rev-parse", "HEAD"]),
        head,
        "nothing before approval"
    );
    assert_eq!(
        w.git(&["status", "--porcelain"]) + &w.git(&["tag"]),
        "v0.1.0"
    );
    let o = w.push_release(&push);
    assert!(
        o.status.success() && out(&o) == "ok pushed v0.1.1",
        "{}",
        err(&o)
    );
    assert_eq!(
        w.remote(&["log", "-1", "--format=%s", "main"]),
        "chore: release v0.1.1"
    );
    assert_eq!(
        w.remote(&["rev-parse", "v0.1.1^{commit}"]),
        w.remote(&["rev-parse", "main"])
    );
    let tag = w.remote(&["tag", "-l", "--format=%(contents)", "v0.1.1"]);
    assert!(tag.contains("### Added\n\n- Add login"), "{tag}");
    assert_eq!(w.read("Cargo.toml"), CARGO.replace("0.1.0", "0.1.1"));
    let today = out(&w.run(&w.app(), "date", &["-u", "+%F"]));
    assert!(w
        .read("CHANGELOG.md")
        .contains(&format!("## [0.1.1] - {today}\n\n### Added")));
    assert!(w
        .no(&["release"])
        .contains("nothing to release since 0.1.1"));
    assert!(w.no(&["undo"]).contains("nothing to undo"));
}

#[test]
fn l3_says_everything_that_is_not_ready() {
    let w = World::released();
    w.upstream("new", "x");
    write(w.app().join("a"), "changed");
    let text = w.no(&["release"]);
    assert!(
        text.contains("not ready: there are uncommitted changes"),
        "{text}"
    );
    assert!(text.contains("1 commits behind origin/main"), "{text}");
    assert!(w.no(&["release", "--push"]).contains("uncommitted changes"));
    w.git(&["checkout", "-q", "a"]);
    w.ok(&["start", "feat/x"]);
    assert!(w.no(&["release"]).contains("Run: git switch main"));
    assert!(World::local().no(&["release"]).contains("no remote"));
}

impl World {
    /// A `gh` that knows one check on the commit `of`, and the page of v0.1.1 if `page`.
    fn fake_gh(&self, of: &str, status: &str, result: &str, page: bool) {
        let check = format!(
            r#"{{"__typename":"CheckRun","name":"build","status":"{status}","conclusion":"{result}"}}"#
        );
        let look = format!(
            r#"{{"data":{{"repository":{{"object":{{"statusCheckRollup":{{"contexts":{{"totalCount":1,"nodes":[{check}]}}}}}}}}}}}}"#
        );
        let page = match page {
            true => "echo '{\"url\":\"https://github.com/acme/app/releases/tag/v0.1.1\"}'",
            false => "echo 'release not found' >&2; exit 1",
        };
        let gh = format!(
            r#"#!/bin/sh
case "$*" in
  "repo view"*) echo '{{"nameWithOwner":"acme/app","defaultBranchRef":{{"name":"main"}}}}' ;;
  "release view v0.1.1 --repo acme/app"*) {page} ;;
  *"oid=$(git rev-parse '{of}')"*) echo '{look}' ;;
  "api graphql"*) echo '{{}}' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#
        );
        self.hook(self.0.path().join("bin/gh"), &gh);
    }
}

#[test]
fn l3_ci_must_have_passed() {
    let w = World::released();
    w.fake_gh("HEAD", "COMPLETED", "FAILURE", false);
    let text = w.no(&["release"]);
    assert!(
        text.contains("not ready: CI failed on ") && text.contains(": build"),
        "{text}"
    );
    w.fake_gh("HEAD", "IN_PROGRESS", "", false);
    assert!(w.no(&["release"]).contains("still running"));
    w.fake_gh("HEAD", "WAITING", "", false);
    assert!(w.no(&["release"]).contains("waits for a person"));
    w.fake_gh("HEAD", "COMPLETED", "SUCCESS", false);
    assert!(w.ok(&["release"]).contains("CI: 1 check passed"));
    w.fake_gh("HEAD~1", "COMPLETED", "SUCCESS", false);
    assert!(w.ok(&["release"]).contains("CI: no checks for"));
}

#[test]
fn l7_the_run_after_the_tag_is_watched() {
    let page = "release: https://github.com/acme/app/releases/tag/v0.1.1";
    for (result, has_page, code, says, last) in [
        ("SUCCESS", true, 0, "ok 1 check passed", page),
        (
            "SUCCESS",
            false,
            0,
            "ok 1 check passed",
            "no release page for v0.1.1 yet",
        ),
        (
            "FAILURE",
            false,
            3,
            "failed: 1 of 1 check failed",
            "no release page for v0.1.1 yet",
        ),
    ] {
        let w = World::released();
        w.fake_gh("v0.1.1^{commit}", "COMPLETED", result, has_page);
        let o = w.push_release(&["release", "--push", "--every", "1s"]);
        let text = out(&o);
        assert_eq!(o.status.code(), Some(code), "{text} {}", err(&o));
        assert!(text.starts_with("ok pushed v0.1.1\n"), "{text}");
        assert!(text.contains(says) && text.ends_with(last), "{text}");
    }
}

#[test]
fn l1_version_can_be_chosen_but_not_reused() {
    let w = World::released();
    assert!(w
        .ok(&["release", "--version", "1.0.0"])
        .contains("release 1.0.0"));
    assert!(w
        .ok(&["release", "--version", "v0.2.0-rc.1"])
        .contains("tag v0.2.0-rc.1"));
    assert!(w
        .no(&["release", "--version", "0.1.0"])
        .contains("not newer"));
    assert!(w
        .no(&["release", "--version", "next"])
        .contains("not a version"));
    // Another clone tagged it on a branch we do not have.
    let other = w.0.path().join("other");
    w.upstream("new", "x");
    w.git_in(&other, &["switch", "-q", "-c", "side"]);
    w.save(&other, "s", "s", "feat: side");
    w.git_in(&other, &["tag", "v0.3.0"]);
    w.git_in(&other, &["push", "-q", "origin", "v0.3.0"]);
    w.ok(&["sync"]);
    assert!(w
        .no(&["release", "--version", "0.3.0"])
        .contains("tag v0.3.0 exists already"));
}

#[test]
fn l2a_changelog_drafts_once_and_keeps_edits() {
    let w = World::released();
    assert_eq!(w.ok(&["changelog"]), "### Added\n\n- Add login");
    assert!(w.ok(&["changelog", "--write"]).contains("1 drafts added"));
    let edited = w
        .read("CHANGELOG.md")
        .replace("- Add login", "- People can log in");
    write(w.app().join("CHANGELOG.md"), &edited);
    assert!(w.ok(&["changelog", "--write"]).contains("nothing new"));
    w.git(&["add", "-A"]);
    w.git(&["commit", "-qm", "docs: edit the changelog"]);
    w.save(&w.app(), "b", "b", "fix: correct logout");
    assert!(w
        .ok(&["release"])
        .contains("not in the changelog yet: 1 newer changes"));
    w.ok(&["changelog", "--write"]);
    let text = w.read("CHANGELOG.md");
    assert!(text.contains("- People can log in") && text.contains("### Fixed\n\n- Correct logout"));
    assert!(!text.contains("- Add login"), "{text}");
    w.git(&["commit", "-qam", "docs: edit the changelog"]);
    let plan = w.ok(&["release"]);
    assert!(
        plan.contains("- People can log in") && plan.contains("also pushes 3 commits"),
        "{plan}"
    );
}

#[test]
fn l4_all_version_files_move_together_and_nothing_else_changes() {
    let w = World::new();
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"1.0.0\" # shared\n\n[workspace.dependencies]\ncore = { path = \"crates/core\", version = \"1.0.0\" }\nserde = \"1.0.0\"\n"),
        ("crates/core/Cargo.toml", "[package]\nname = \"core\"\nversion.workspace = true\n"),
        ("crates/cli/Cargo.toml", "[package]\nname = 'cli'\nversion = '1.0.0'\n"),
        ("crates/own/Cargo.toml", "[package]\nname = \"own\"\nversion = \"0.3.0\"\n"),
        ("fixtures/x/Cargo.toml", "[package]\nname = \"x\"\nversion = \"1.0.0\"\n"),
        ("Cargo.lock", "version = 4\n\n[[package]]\nname = \"cli\"\nversion = \"1.0.0\"\ndependencies = [\n \"core 1.0.0\",\n]\n\n[[package]]\nname = \"core\"\nversion = \"1.0.0\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry\"\n"),
        ("package.json", "{\n    \"name\": \"x\", \"version\": \"1.0.0\",\n    \"dependencies\": {\"y\": \"1.0.0\"}\n}\n"),
        ("package-lock.json", "{\"version\": \"1.0.0\", \"packages\": {\"\": {\"version\": \"1.0.0\"}, \"y\": {\"version\": \"1.0.0\"}}}"),
        ("pyproject.toml", "[project]\nname = \"p\"\nversion = \"1.0.0\"\n"),
        ("uv.lock", "[[package]]\nname = \"p\"\nversion = \"1.0.0\"\nsource = { editable = \".\" }\n"),
        ("install.sh", "VERSION=v1.0.0\nOTHER=11.0.0\n"),
        ("cz-rs.toml", "[release]\nfiles = ['install.sh']\n"),
    ];
    for (name, text) in files {
        write(w.app().join(name), text);
    }
    w.git(&["add", "-A"]);
    w.git(&["commit", "-qm", "build: add files"]);
    w.git(&["tag", "v1.0.0"]);
    w.save(&w.app(), "a", "a", "feat: add login");
    w.git(&["push", "-q", "origin", "main", "v1.0.0"]);
    w.ok(&["release", "--branch"]);
    assert_eq!(w.git(&["branch", "--show-current"]), "release/v1.1.0");
    let same = [
        "crates/core/Cargo.toml",
        "crates/own/Cargo.toml",
        "fixtures/x/Cargo.toml",
        "cz-rs.toml",
    ];
    for (name, old) in files {
        let wanted = match name {
            n if same.contains(&n) => old.into(),
            "Cargo.toml" => old.replacen("1.0.0", "1.1.0", 2),
            "Cargo.lock" => old.replacen("1.0.0", "1.1.0", 3),
            "package-lock.json" => old.replacen("1.0.0", "1.1.0", 2),
            _ => old.replacen("1.0.0", "1.1.0", 1),
        };
        assert_eq!(w.read(name), wanted, "{name}");
    }
    let mut changed: Vec<_> = files
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| !same.contains(n))
        .collect();
    changed.push("CHANGELOG.md");
    changed.sort_unstable();
    let mut committed: Vec<String> = w
        .git(&["show", "--format=", "--name-only"])
        .lines()
        .map(String::from)
        .collect();
    committed.sort_unstable();
    assert_eq!(committed, changed);
}

#[test]
fn l4_l6_a_failed_commit_puts_every_file_back() {
    let w = World::released();
    w.hook(
        w.app().join(".git/hooks/pre-commit"),
        "#!/bin/sh\necho broken >&2; exit 1\n",
    );
    assert!(w.no(&["release", "--branch"]).contains("broken"));
    assert_eq!(w.git(&["status", "--porcelain"]), "");
    assert_eq!(w.branches(), "main");
    assert_eq!(w.read("Cargo.toml"), CARGO);
}

#[test]
fn l6_a_merged_release_branch_is_tagged_where_it_landed() {
    let w = World::released();
    w.ok(&["release", "--branch"]);
    w.squash("release/v0.1.1");
    let merged = w.remote(&["rev-parse", "main"]);
    w.upstream("later", "x");
    w.git(&["switch", "-q", "main"]);
    w.ok(&["sync"]);
    let plan = w.ok(&["release"]);
    assert!(
        plan.contains(&format!("commit: {}, made before", &merged[..9])),
        "{plan}"
    );
    let o = w.push_release(&["release", "--push"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(w.remote(&["rev-parse", "v0.1.1^{commit}"]), merged);
}

#[test]
fn l6_a_refused_push_changes_nothing() {
    let w = World::released();
    let before = w.git(&["rev-parse", "HEAD"]);
    w.hook(
        w.0.path().join("origin.git/hooks/pre-receive"),
        "#!/bin/sh\necho protected >&2; exit 1\n",
    );
    let text = err(&w.push_release(&["release", "--push"]));
    assert!(
        text.contains("nothing changed") && text.contains("protected"),
        "{text}"
    );
    assert_eq!(w.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(
        w.git(&["tag"]) + &w.git(&["status", "--porcelain"]),
        "v0.1.0"
    );
    assert_eq!(w.remote(&["tag"]), "v0.1.0");
}

#[cfg(target_os = "linux")] // The hook needs /proc.
#[test]
fn l6_a_killed_release_continues() {
    let w = World::released();
    // The hook kills git's parent, cz-rs, and then refuses.
    let hook = w.app().join(".git/hooks/pre-push");
    w.hook(
        hook.clone(),
        "#!/bin/sh\nkill -9 $(cut -d' ' -f4 /proc/$PPID/stat); exit 1\n",
    );
    assert_eq!(w.push_release(&["release", "--push"]).status.code(), None);
    fs::remove_file(hook).unwrap();
    let ready = w.git(&["rev-parse", "HEAD"]);
    assert_eq!(w.git(&["tag"]), "v0.1.0\nv0.1.1");
    assert!(w.ok(&["release"]).contains("made before"));
    let o = w.push_release(&["release", "--push"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(w.remote(&["rev-parse", "main"]), ready);
    assert_eq!(w.remote(&["rev-parse", "v0.1.1^{commit}"]), ready);
}

#[cfg(target_os = "linux")] // The shim kills its parent, cz-rs.
#[test]
fn l6_a_release_killed_before_its_commit_continues() {
    let w = World::released();
    let shim = w.0.path().join("bin/git");
    let half = |args: &[&str]| {
        if args[1] == "--push" {
            w.asks(args);
            w.approve(&w.app());
        }
        let kill = "#!/bin/sh\nPATH=\"${PATH#*:}\"\n[ \"$1\" = commit ] && kill -9 $PPID && exit\nexec git \"$@\"\n";
        w.hook(shim.clone(), kill);
        let o = w.cz(args);
        fs::remove_file(&shim).unwrap();
        assert_eq!(o.status.code(), None, "{} {}", out(&o), err(&o));
        assert!(!w.git(&["status", "--porcelain"]).is_empty());
    };
    // What a person changed since is not taken back.
    half(&["release", "--push"]);
    write(w.app().join("CHANGELOG.md"), "mine\n");
    assert!(w.no(&["release", "--push"]).contains("uncommitted changes"));
    assert_eq!(w.read("CHANGELOG.md"), "mine\n");
    w.git(&["reset", "-q", "--hard"]);

    half(&["release", "--branch"]);
    assert!(w.no(&["release", "--branch"]).contains("git switch main"));
    assert_eq!(w.git(&["status", "--porcelain"]), "");
    w.git(&["switch", "-q", "main"]);
    w.ok(&["release", "--branch"]);
    w.git(&["switch", "-q", "main"]);

    half(&["release", "--push"]);
    let o = w.push_release(&["release", "--push"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(w.git(&["status", "--porcelain"]), "");
    assert_eq!(w.remote(&["tag"]), "v0.1.0\nv0.1.1");
    assert_eq!(
        w.remote(&["log", "-1", "--format=%s", "main"]),
        "chore: release v0.1.1"
    );
}

#[test]
fn l5_approval_is_for_this_version_and_these_notes() {
    let w = World::released();
    w.asks(&["release", "--push"]);
    w.approve(&w.app());
    assert!(w
        .asks(&["release", "--push", "--version", "0.9.0"])
        .contains("needs the user"));
    assert_eq!(w.remote(&["tag"]), "v0.1.0");
}

// Split

#[test]
fn f25_f26_split_prints_commands_that_work_and_changes_nothing() {
    let w = World::new();
    assert!(w.ok(&["split"]).contains("nothing has changed"));
    write(w.app().join("src/it's [a].rs"), "x");
    fs::remove_file(w.app().join("base")).unwrap();
    assert!(w.ok(&["split"]).contains("one commit is enough"));
    write(w.app().join("README.md"), "x");
    let before = w.git(&["status", "--porcelain"]);
    let text = w.ok_in(&w.app().join("src"), &["split"]);
    assert_eq!(w.git(&["status", "--porcelain"]), before);
    let script = text.lines().skip(1).collect::<Vec<_>>().join("\n");
    let script = script
        .replace("<type>", "feat")
        .replace("<what changed>", "add parser");
    let o = w.run(&w.app().join("src"), "sh", &["-ec", &script]);
    assert!(o.status.success(), "{script}\n{}", err(&o));
    assert_eq!(w.git(&["status", "--porcelain"]), "");
    let log = w.git(&["log", "-2", "--format=%s"]);
    assert_eq!(log, "feat: add parser\ndocs: add parser");
    w.stage("b", "x");
    assert!(w.no(&["split"]).contains("staged already"));
}

impl World {
    /// What the agent hook answers when an agent in `dir` wants to run `command`.
    fn decide(&self, dir: &Path, command: &str) -> String {
        let event = serde_json::json!({ "tool_input": { "command": command }, "cwd": dir });
        let file = self.0.path().join("event");
        write(&file, &event.to_string());
        let ask = ["-c", "cz-rs agent-hook <\"$0\"", file.to_str().unwrap()];
        let o = self.run(dir, "sh", &ask);
        assert!(o.status.success(), "{}", err(&o));
        out(&o)
    }
}

#[test]
fn f18_strict_mode_does_not_block_a_branch_name() {
    let w = World::new();
    w.git(&["switch", "-q", "-c", "patch-1"]);
    w.git(&[
        "remote",
        "add",
        "upstream",
        w.0.path().join("origin.git").to_str().unwrap(),
    ]);
    w.stage("a", "x");
    let o = w.cz(&ADD);
    assert!(
        o.status.success() && err(&o).contains("patch-1"),
        "{}",
        err(&o)
    );
}

#[test]
fn l5_a_release_branch_needs_approval_in_strict_mode() {
    let w = World::released();
    let branch = "cz-rs release --version 0.2.0 --branch";
    assert_eq!(w.decide(&w.app(), branch), "");
    write(
        w.0.path().join("home/.config/cz-rs/config.toml"),
        "mode = 'strict'\n",
    );
    let answer = w.decide(&w.app(), branch);
    assert!(
        answer.contains("deny") && answer.contains("strict mode"),
        "{answer}"
    );
    assert_eq!(w.decide(&w.app(), "cz-rs release"), "");
}

#[test]
fn f6a_a_new_worktree_keeps_the_guard() {
    let raw = "git commit -m x";
    // The files are untracked, or change a settings file that is committed.
    for committed in [false, true] {
        let w = World::new();
        if committed {
            w.save(
                &w.app(),
                ".claude/settings.json",
                "{\n  \"model\": \"x\"\n}\n",
                "chore: configure",
            );
            w.git(&["push", "-q"]);
        }
        w.ok(&["setup", "--agent", "claude", "--agent", "opencode"]);
        let text = w.ok(&["start", "feat/a", "-w"]);
        assert!(
            text.contains("agent hooks installed there: claude opencode"),
            "{text}"
        );
        let dir = w.tree("feat-a");
        assert!(dir.join(".opencode/plugins/cz-rs.ts").exists());
        // Runs the command that the agent would find in its settings.
        let settings = fs::read_to_string(dir.join(".claude/settings.json")).unwrap();
        let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
        let hook = settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert_eq!(hook, "cz-rs agent-hook");
        assert!(w.decide(&dir, raw).contains("deny"));
        // Our own files are no reason to refuse sync or finish.
        w.save(&dir, "a", "a\n", "feat: add a");
        w.upstream("new", "x");
        w.ok_in(&dir, &["sync"]);
        w.squash("feat/a");
        w.ok(&["finish", "feat/a"]);
        assert!(!dir.exists());
        assert!(w.app().join(".claude/settings.json").exists());
        // Other content in the same file is.
        w.ok(&["start", "feat/b", "-w"]);
        let dir = w.tree("feat-b");
        w.save(&dir, "b", "b\n", "feat: add b");
        w.squash("feat/b");
        write(dir.join(".claude/settings.json"), "{\"mine\": 1}");
        assert!(w
            .no(&["finish", "feat/b"])
            .contains("uncommitted or untracked"));
    }
    // These two run no hook in a folder that nobody approved.
    let w = World::new();
    w.ok(&["setup", "--agent", "codex", "--agent", "pi"]);
    let text = w.ok(&["start", "feat/a", "-w"]);
    let step = "codex: approve the hook there with /hooks; pi: trust the new folder when asked. The hook is off until then";
    assert_eq!(text.lines().last(), Some(step), "{text}");
    // Committed hooks come with the checkout.
    let w = World::new();
    w.ok(&["setup", "--agent", "claude"]);
    w.git(&["add", "-A"]);
    w.git(&["commit", "-qm", "chore: add agent hooks"]);
    w.git(&["push", "-q"]);
    let text = w.ok(&["start", "feat/a", "-w"]);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert_eq!(w.git_in(&w.tree("feat-a"), &["status", "--porcelain"]), "");
}

// Trees

impl World {
    fn trees(&self) -> Vec<serde_json::Value> {
        serde_json::from_str(&self.ok(&["trees", "--json"])).unwrap()
    }
    fn tree_of(&self, branch: &str) -> serde_json::Value {
        let mut all = self.trees().into_iter();
        all.find(|t| t["branch"] == branch).unwrap()
    }
    /// Makes a worktree look unused since the year 2001.
    fn age(&self, dir: &Path) {
        let git = self.git_in(dir, &["rev-parse", "--absolute-git-dir"]);
        let files = [format!("{git}/HEAD"), format!("{git}/logs/HEAD")];
        self.run(dir, "touch", &["-t", "200101010000", &files[0], &files[1]]);
    }
}

#[test]
fn f27_the_overview_shows_every_worktree() {
    let w = World::new();
    w.ok(&["start", "feat/work", "-w"]);
    let work = w.tree("feat-work");
    w.save(&work, "a", "a\n", "feat: add a");
    write(work.join("b"), "x");
    w.ok(&["start", "feat/done", "-w"]);
    w.save(&w.tree("feat-done"), "d", "d\n", "feat: add d");
    w.squash("feat/done");
    w.git(&["fetch", "-q"]);
    w.ok(&["start", "feat/gone", "-w"]);
    fs::remove_dir_all(w.tree("feat-gone")).unwrap();
    w.ok(&["start", "feat/kept", "-w"]);
    w.git(&[
        "worktree",
        "lock",
        "--reason",
        "on a disk",
        w.tree("feat-kept").to_str().unwrap(),
    ]);
    w.git(&["worktree", "add", "-q", "--detach", "../loose"]);

    let text = w.ok(&["trees"]);
    let line = |name: &str| text.lines().find(|l| l.contains(name)).unwrap().to_string();
    assert_eq!(text.lines().count(), 6);
    assert!(
        line("main:").starts_with("* main: clean, 1 behind, base branch, just now, "),
        "{text}"
    );
    assert!(
        line("feat/work").contains("1 changed, 1 ahead, 1 behind, not merged, just now"),
        "{text}"
    );
    assert!(line("feat/done").contains(", merged, "), "{text}");
    assert!(
        line("feat/gone").contains("FOLDER MISSING, no commits yet"),
        "{text}"
    );
    assert!(line("feat/kept").contains("locked (on a disk)"), "{text}");
    assert!(line("loose").contains("no branch"), "{text}");

    let work = w.tree_of("feat/work");
    assert_eq!(
        (&work["changed"], &work["ahead"], &work["state"]),
        (&1.into(), &1.into(), &"unmerged".into())
    );
    assert!(work["last_activity"].as_u64().unwrap() > 1_700_000_000);
    assert!(
        w.tree_of("feat/gone")["missing"] == true && w.tree_of("feat/gone")["changed"].is_null()
    );
    assert_eq!(w.trees()[0]["main"], true);
    // An index that someone else holds does not matter.
    write(w.app().join(".git/index.lock"), "");
    w.ok(&["trees"]);
}

#[test]
fn f28_open_reuses_waits_and_makes() {
    let w = World::new();
    let open = |branch: &str| w.ok(&["trees", "open", branch]);
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    assert_eq!(open("feat/a"), dir.display().to_string());
    assert_eq!(open("main"), w.app().display().to_string());
    // The folder was deleted by hand, the commits were not.
    w.save(&dir, "a", "a", "feat: add a");
    fs::remove_dir_all(&dir).unwrap();
    open("feat/a");
    assert!(dir.join("a").exists());
    // Only on the remote, pushed by someone else.
    w.upstream("new", "x");
    let other = w.0.path().join("other");
    w.git_in(&other, &["switch", "-q", "-c", "fix/theirs"]);
    w.save(&other, "t", "t", "fix: correct it");
    w.git_in(&other, &["push", "-q", "origin", "fix/theirs"]);
    let theirs = open("fix/theirs");
    assert!(Path::new(&theirs).join("t").exists());
    assert_eq!(
        w.git_in(Path::new(&theirs), &["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/fix/theirs"
    );
    assert!(w
        .no(&["trees", "open", "feat/none"])
        .contains("cz-rs start feat/none"));
    // Many at once get one folder, with every file in it.
    w.git(&["branch", "feat/shared"]);
    let running: Vec<_> = (0..8)
        .map(|_| {
            let mut c = w.command(
                &w.app(),
                env!("CARGO_BIN_EXE_cz-rs"),
                &["trees", "open", "feat/shared"],
            );
            c.stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in running {
        let o = child.wait_with_output().unwrap();
        assert_eq!(
            out(&o),
            w.tree("feat-shared").display().to_string(),
            "{}",
            err(&o)
        );
    }
    assert_eq!(
        w.git_in(&w.tree("feat-shared"), &["status", "--porcelain"]),
        ""
    );
}

#[test]
fn f29_clean_removes_only_what_nobody_misses() {
    let w = World::new();
    for name in ["merged", "dirty", "open", "new", "old", "gone", "locked"] {
        w.ok(&["start", &format!("feat/{name}"), "-w"]);
    }
    for name in ["merged", "dirty", "locked"] {
        w.save(
            &w.tree(&format!("feat-{name}")),
            name,
            "x\n",
            "feat: add it",
        );
        w.squash(&format!("feat/{name}"));
    }
    write(w.tree("feat-dirty").join("draft"), "x");
    w.git(&["worktree", "lock", w.tree("feat-locked").to_str().unwrap()]);
    w.save(&w.tree("feat-open"), "o", "x\n", "feat: add o");
    w.save(&w.tree("feat-gone"), "g", "x\n", "feat: add g");
    fs::remove_dir_all(w.tree("feat-gone")).unwrap();
    w.age(&w.tree("feat-old"));
    w.age(&w.tree("feat-open"));
    assert!(w
        .ok(&["trees", "clean"])
        .contains("kept feat/merged: merged in origin/main"));
    w.age(&w.tree("feat-merged"));
    w.git(&["worktree", "add", "-q", "--detach", "../loose"]);
    // A plain `git worktree remove` would leave this commit without any name.
    let loose = w.0.path().join("loose");
    w.save(&loose, "l", "x", "feat: work without a branch");
    w.age(&loose);
    let lone = w.git_in(&loose, &["rev-parse", "HEAD"]);
    let before = w.git(&["worktree", "list"]) + &w.branches();

    let text = w.ok(&["trees", "clean"]);
    for part in [
        "would remove feat/merged and ",
        "would remove feat/old and ",
        "would remove feat/gone and ",
        "kept feat/dirty: uncommitted or untracked",
        "kept feat/open: 1 commits are not merged",
        "kept feat/new: never used, but made just now",
        "kept feat/locked: locked",
        &format!(
            "no branch, so its commits may exist nowhere else. Name them: git branch <name> {}",
            &lone[..9]
        ),
        "ok 3 can go. Remove them: cz-rs trees clean --apply",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert_eq!(w.git(&["worktree", "list"]) + &w.branches(), before);

    let tip = w.git(&["rev-parse", "feat/merged"]);
    // From inside a worktree, that one stays.
    let text = w.ok_in(
        &w.tree("feat-new"),
        &["trees", "clean", "--apply", "--idle", "0"],
    );
    assert!(
        text.contains("kept feat/new: in use here") && text.contains("ok removed 3"),
        "{text}"
    );
    assert_eq!(
        w.branches(),
        "feat/dirty feat/gone feat/locked feat/new feat/open main"
    );
    assert!(!w.tree("feat-merged").exists() && w.tree("feat-dirty").join("draft").exists());
    assert_eq!(w.git_in(&loose, &["rev-parse", "HEAD"]), lone);
    w.ok_in(&w.tree("feat-new"), &["undo"]);
    assert_eq!(
        w.git_in(&w.tree("feat-merged"), &["rev-parse", "HEAD"]),
        tip
    );
}

#[test]
fn f30_ignored_files_come_along_only_when_named() {
    let w = World::new();
    let config = "[trees]\ncopy = ['.env', 'conf/local.ini', 'absent', 'base', '../outside', 'modules']\nlink = ['node_modules/']\n";
    write(w.app().join("cz-rs.toml"), config);
    write(
        w.app().join(".gitignore"),
        ".env\n*.ini\nnode_modules\nmodules\nabsent\nother\n",
    );
    w.git(&["add", "-A"]);
    w.git(&["commit", "-qm", "chore: configure"]);
    w.git(&["push", "-q"]);
    let app = w.app();
    write(app.join(".env"), "KEY=hidden-value\n");
    write(app.join("conf/local.ini"), "x");
    write(app.join("node_modules/x/index.js"), "x");
    write(app.join("modules/m"), "x");
    write(app.join("other"), "x");
    write(app.join("../outside"), "x");
    w.run(&app, "chmod", &["600", ".env"]);
    let o = w.cz(&["start", "feat/a", "-w"]);
    let text = out(&o) + &err(&o);
    assert!(
        o.status.success() && text.contains("3 files or folders from [trees]"),
        "{text}"
    );
    assert!(!text.contains("hidden-value"));
    assert!(
        text.contains("../outside is not in the new worktree: it must be a path inside"),
        "{text}"
    );
    assert!(
        text.contains("modules is not in the new worktree: it is a folder"),
        "{text}"
    );
    let dir = w.tree("feat-a");
    assert_eq!(
        fs::read_to_string(dir.join(".env")).unwrap(),
        "KEY=hidden-value\n"
    );
    assert_eq!(
        out(&w.run(&dir, "ls", &["-l", ".env"])).get(..10),
        Some("-rw-------")
    );
    assert!(dir.join("node_modules").is_symlink() && dir.join("conf/local.ini").exists());
    assert!(!dir.join("other").exists());
    assert_eq!(w.git_in(&dir, &["status", "--porcelain"]), "");
    // Unchanged copies can go, and a link does not take the shared folder with it.
    w.save(&dir, "a", "a\n", "feat: add a");
    w.squash("feat/a");
    write(dir.join(".env"), "KEY=changed\n");
    assert!(w.no(&["finish", "feat/a"]).contains("restore: .env. Save"));
    write(dir.join(".env"), "KEY=hidden-value\n");
    w.ok(&["finish", "feat/a"]);
    assert!(!dir.exists() && app.join("node_modules/x/index.js").exists());
    assert!(app.join(".env").exists());
}

#[test]
fn many_agents_start_finish_and_look_at_once() {
    let w = World::new();
    let agent = |n: usize| {
        let branch = format!("feat/t-{n}");
        w.ok(&["start", &branch, "-w"]);
        let dir = w.tree(&format!("feat-t-{n}"));
        write(dir.join(format!("f{n}")), "x\n");
        w.git_in(&dir, &["add", "-A"]);
        w.ok_in(
            &dir,
            &["commit", "--type", "feat", "--subject", "add a file"],
        );
        if n % 2 == 1 {
            return;
        }
        // Squash onto the remote, again when another agent was faster.
        for _ in 0..60 {
            w.ok_in(&dir, &["sync"]);
            let base = w.git_in(&dir, &["merge-base", "origin/main", "HEAD"]);
            let tree = w.git_in(&dir, &["rev-parse", "HEAD^{tree}"]);
            let squash = w.git_in(&dir, &["commit-tree", &tree, "-p", &base, "-m", "feat: x"]);
            let push = ["push", "-q", "origin", &format!("{squash}:refs/heads/main")];
            if w.run(&dir, "git", &push).status.success() {
                w.ok_in(&dir, &["finish"]);
                return;
            }
        }
        panic!("agent {n} never got its push through");
    };
    std::thread::scope(|s| {
        for n in 0..10 {
            s.spawn(move || agent(n));
        }
        for _ in 0..5 {
            s.spawn(|| {
                w.ok(&["trees"]);
                w.ok(&["trees", "clean", "--apply"]);
            });
        }
    });
    assert_eq!(
        w.branches(),
        "feat/t-1 feat/t-3 feat/t-5 feat/t-7 feat/t-9 main"
    );
    let files = w.remote(&["ls-tree", "--name-only", "main"]);
    assert_eq!(files.lines().count(), 1 + 5, "{files}");
}

/// A `git` that meets, once for each command, a worktree that another agent has half removed: git
/// still finds its record, and the folder that the record names is gone.
const HALF_REMOVED: &str = r#"#!/bin/sh
w="$(dirname "$0")/.."; record="$w/app/.git/worktrees/feat-ghost/commondir"
case "$PWD $*" in
  */feat-ghost*" status "*)
    # The folder goes while someone looks at it.
    if [ -e "$w/remove" ]; then rm "$w/remove"; rm -rf "$w/app-worktrees/feat-ghost" "$w/app/.git/worktrees/feat-ghost"; fi ;;
esac
if [ ! -e "$record" ]; then
  PATH="${PATH#*:}" exec git "$@"
elif [ "${PWD##*/}" != feat-ghost ] && mkdir "$w/seen/$(echo "$PWD $*" | cksum | tr ' ' -)" 2>/dev/null; then
  echo gone/../.. >"$record"
else
  echo ../.. >"$record"
fi
PATH="${PATH#*:}" git "$@" 2>"$w/said.$$"; code=$?
echo ../.. >"$record"
grep -q 'worktrees/feat-ghost' "$w/said.$$" && echo "$1" >>"$w/met"
cat "$w/said.$$" >&2; rm "$w/said.$$"
exit $code
"#;

#[test]
fn f28a_a_worktree_that_vanishes_meanwhile_stops_no_command() {
    let w = World::new();
    w.ok(&["start", "feat/ghost", "-w"]);
    w.save(&w.tree("feat-ghost"), "g", "x\n", "feat: add g");
    let shim = w.0.path().join("bin/git");
    // Only `cz-rs` meets it, so that a failure is its own.
    let met = |dir: &Path, args: &[&str]| {
        fs::create_dir_all(w.0.path().join("seen")).unwrap();
        w.hook(shim.clone(), HALF_REMOVED);
        let o = w.cz_in(dir, args);
        fs::remove_file(&shim).unwrap();
        fs::remove_dir_all(w.0.path().join("seen")).unwrap();
        assert!(o.status.success(), "{args:?}: {} {}", out(&o), err(&o));
        assert!(!err(&o).contains("feat-ghost/gone"), "{}", err(&o));
        out(&o)
    };
    let app = w.app();
    met(&app, &["start", "feat/a", "-w"]);
    let a = w.tree("feat-a");
    w.save(&a, "a", "x\n", "feat: add a");
    w.upstream("new", "x");
    met(&a, &["sync"]);
    met(&a, &["undo"]);
    assert!(met(&app, &["trees"]).contains("feat/a: clean, 1 ahead"));
    w.squash("feat/a");
    met(&app, &["finish", "feat/a"]);
    met(&app, &["undo"]);
    assert!(a.exists());
    w.age(&a);
    assert!(met(&app, &["trees", "clean", "--apply"]).contains("removed feat/a"));
    met(&app, &["start", "feat/b"]);
    met(&app, &["undo"]);
    w.git(&["branch", "feat/b"]);
    met(&app, &["trees", "open", "feat/b"]);
    met(&app, &["stack", "create", "feat/c"]);
    w.save(&app, "c", "x\n", "feat: add c");
    met(&app, &["stack", "create", "feat/d"]);
    w.save(&app, "d", "x\n", "feat: add d");
    w.upstream("newer", "x");
    met(&app, &["stack", "restack", "--latest"]);
    met(&app, &["stack", "undo"]);
    met(&app, &["stack"]);
    met(&app, &["scan", "--history"]);
    write(w.0.path().join("remove"), "");
    let text = met(&app, &["trees"]);
    assert!(
        text.contains("feat/b: ") && !text.contains("feat/ghost"),
        "{text}"
    );
    let met = fs::read_to_string(w.0.path().join("met")).unwrap();
    for command in ["fetch", "for-each-ref", "rev-list", "switch", "worktree"] {
        assert!(met.lines().any(|l| l == command), "{command}: {met}");
    }
}

#[test]
fn f13a_a_killed_finish_can_be_undone() {
    let w = World::new();
    for name in ["a", "b"] {
        w.ok(&["start", &format!("feat/{name}"), "-w"]);
        let dir = w.tree(&format!("feat-{name}"));
        w.save(&dir, name, "x\n", "feat: add it");
        w.squash(&format!("feat/{name}"));
    }
    // Kills `cz-rs` once the second branch is gone.
    let kill = "#!/bin/sh\n[ \"$1\" = prepared ] || [ \"$1\" = committed ] || exit 0\n\
        case \"$(cat)\" in *refs/heads/feat/b*) ;; *) exit 0 ;; esac\n\
        [ \"$1\" = committed ] && kill -9 $(ps -o ppid= -p $PPID || cut -d' ' -f4 /proc/$PPID/stat)\nexit 0\n";
    let hook = w.app().join(".git/hooks/reference-transaction");
    w.hook(hook.clone(), kill);
    let o = w.cz(&["finish", "feat/a", "feat/b"]);
    assert!(o.status.code().is_none(), "{} {}", out(&o), err(&o));
    fs::remove_file(hook).unwrap();
    assert_eq!(w.branches(), "main");
    assert_eq!(w.ok(&["undo"]), "ok restored feat/a feat/b");
    assert!(w.tree("feat-a").join("a").exists() && w.tree("feat-b").join("b").exists());
}

#[test]
fn f13a_a_failed_removal_leaves_the_last_record() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, "a", "x\n", "feat: add a");
    // Git never removes a worktree with a submodule.
    write(w.app().join(".git/worktrees/feat-a/modules/m/HEAD"), "x");
    w.squash("feat/a");
    let record = w.app().join(".git/CZ_LAST_ACTION");
    for before in [None, Some("the last action")] {
        if let Some(text) = before {
            fs::write(&record, text).unwrap();
        }
        assert!(w.no(&["finish", "feat/a"]).contains("submodule"));
        assert_eq!(fs::read_to_string(&record).ok().as_deref(), before);
    }
}

#[test]
fn f29a_a_worktree_without_a_branch_can_go_when_its_commit_stays() {
    let w = World::new();
    let app = w.app();
    let cmp = w.0.path().join("cmp");
    w.git(&["worktree", "add", "-q", "--detach", "../cmp"]);
    let finish = ["finish", "../cmp"];
    write(cmp.join("notes"), "x");
    assert!(w.no(&finish).contains("uncommitted or untracked"));
    fs::remove_file(cmp.join("notes")).unwrap();
    write(app.join(".git/info/exclude"), ".env\n");
    write(cmp.join(".env"), "x");
    assert!(w.no(&finish).contains("restore: .env. Save"));
    fs::remove_file(cmp.join(".env")).unwrap();
    w.save(&cmp, "l", "x", "feat: work without a branch");
    assert!(w.no(&finish).contains("Name them: git branch <name> "));
    w.git_in(&cmp, &["checkout", "-q", "--detach", "main"]);
    w.git(&["worktree", "lock", "../cmp"]);
    assert!(w.no(&finish).contains("is locked"));
    w.git(&["worktree", "unlock", "../cmp"]);

    let text = w.ok(&finish);
    let place = cmp.display();
    assert!(
        text.contains(&format!("removed {place}: its commit is on main.")),
        "{text}"
    );
    assert!(
        text.contains(&format!("git worktree add --detach '{place}' ")),
        "{text}"
    );
    assert!(!cmp.exists() && w.branches() == "main");
    assert_eq!(w.ok(&["undo"]), format!("ok restored {place}"));
    assert_eq!(w.git_in(&cmp, &["branch", "--show-current"]), "");

    assert!(w
        .ok(&["trees", "clean"])
        .contains("its commit is on main, but used just now"));
    w.age(&cmp);
    assert!(w
        .ok(&["trees", "clean", "--apply"])
        .contains("its commit is on main"));
    assert!(!cmp.exists());
    // The folder of a branch means the branch.
    w.ok(&["start", "feat/a", "-w"]);
    let text = w.no(&["finish", w.tree("feat-a").to_str().unwrap()]);
    assert!(
        text.contains("kept feat/a: no commits of its own yet"),
        "{text}"
    );
}

#[test]
fn f29a_trees_clean_leaves_out_a_worktree_that_goes_meanwhile() {
    // Another call removes it, or removes it and makes it anew.
    for again in ["", "git -C \"$w/app\" worktree add -q --detach ../cmp"] {
        let w = World::new();
        w.git(&["worktree", "add", "-q", "--detach", "../cmp"]);
        let shim = w.0.path().join("bin/git");
        let gone = "#!/bin/sh\nPATH=\"${PATH#*:}\"; w=\"$(dirname \"$0\")/..\"\n\
            case \"$PWD\" in */cmp) [ -e \"$w/met\" ] || { touch \"$w/met\"\n\
            git -C \"$w/app\" worktree remove --force ../cmp; AGAIN\n} ;; esac\nexec git \"$@\"\n";
        w.hook(shim.clone(), &gone.replace("AGAIN", again));
        let o = w.cz(&["trees", "clean"]);
        fs::remove_file(shim).unwrap();
        assert!(w.0.path().join("met").exists());
        assert!(
            o.status.success() && !out(&o).contains("fatal"),
            "{}",
            out(&o)
        );
        assert!(!out(&o).contains("kept"), "{}", out(&o));
    }
    // One whose folder went long ago is named, in words that help.
    let w = World::new();
    w.git(&["worktree", "add", "-q", "--detach", "../cmp"]);
    fs::remove_dir_all(w.0.path().join("cmp")).unwrap();
    let text = w.ok(&["trees", "clean"]);
    assert!(
        text.contains("its folder is gone. Run: git worktree prune"),
        "{text}"
    );
}

#[test]
fn f12d_a_file_written_while_finish_runs_is_not_lost() {
    // An agent writes it by its path, after the first or the second look.
    for look in [1, 2] {
        let w = World::new();
        w.ok(&["start", "feat/a", "-w"]);
        let dir = w.tree("feat-a");
        w.save(&dir, ".gitignore", ".env\n", "chore: ignore");
        w.squash("feat/a");
        let late = r#"#!/bin/sh
PATH="${PATH#*:}" git "$@"; code=$?; w="$(dirname "$0")/.."
case "$*" in "ls-files -v"*)
  echo x >>"$w/looks"
  if [ "$(wc -l <"$w/looks")" -eq LOOK ]; then
    (echo s3cret >"$w/app-worktrees/feat-a/.env") 2>/dev/null && touch "$w/wrote"
  fi ;;
esac
exit $code
"#;
        let shim = w.0.path().join("bin/git");
        w.hook(shim.clone(), &late.replace("LOOK", &look.to_string()));
        let o = w.cz(&["finish", "feat/a"]);
        fs::remove_file(shim).unwrap();
        assert!(w.0.path().join("looks").exists());
        // The write worked and the file is there, or the agent saw it fail.
        let wrote = w.0.path().join("wrote").exists();
        assert_eq!(wrote, dir.join(".env").exists(), "{}", out(&o));
        assert_eq!(o.status.success(), !wrote);
        if look == 1 {
            let place = format!("{} has ignored files", dir.display());
            assert!(out(&o).contains(&place) && out(&o).contains("restore: .env. Save"));
            assert_eq!(w.git(&["worktree", "list"]).lines().count(), 2);
            assert_eq!(w.git_in(&dir, &["status", "--porcelain"]), "");
            fs::remove_file(dir.join(".env")).unwrap();
            w.ok(&["finish", "feat/a"]);
        }
        assert!(!dir.parent().unwrap().exists());
    }
}

#[test]
fn f13b_a_killed_undo_is_finished_by_the_next() {
    for detached in [false, true] {
        let w = World::new();
        let dir = match detached {
            true => w.0.path().join("cmp"),
            false => w.tree("feat-a"),
        };
        if detached {
            w.git(&["worktree", "add", "-q", "--detach", "../cmp"]);
            w.ok(&["finish", "../cmp"]);
        } else {
            w.ok(&["start", "feat/a", "-w"]);
            w.save(&dir, "a", "x\n", "feat: add a");
            w.squash("feat/a");
            w.ok(&["finish", "feat/a"]);
        }
        // As git leaves it when it is killed at the first file: locked, and without an index.
        let half = "#!/bin/sh\nPATH=\"${PATH#*:}\"\n\
            [ \"$1 $2\" = \"worktree add\" ] || exec git \"$@\"\nshift 2\n\
            git worktree add --no-checkout --lock --reason initializing \"$@\"\nkill -9 $PPID\n";
        let shim = w.0.path().join("bin/git");
        w.hook(shim.clone(), half);
        assert!(w.cz(&["undo"]).status.code().is_none());
        w.cz(&["undo"]);
        fs::remove_file(shim).unwrap();
        assert!(w.ok(&["undo"]).starts_with("ok restored "));
        assert!(dir.join("base").exists(), "detached: {detached}");
        assert_eq!(w.git_in(&dir, &["status", "--porcelain"]), "");
        let list = w.git(&["worktree", "list", "--porcelain"]);
        assert!(!list.contains("locked"), "{list}");
        assert_eq!(list.matches("worktree ").count(), 2, "{list}");
        assert!(!w.git(&["worktree", "list"]).contains("undo-cz-rs"));
        assert!(w.cz(&["undo"]).status.code() == Some(1));
    }
}

#[test]
fn f16a_a_switch_never_replaces_an_ignored_file() {
    let w = World::new();
    let app = w.app();
    let mine = || {
        write(app.join(".git/info/exclude"), "local.conf\n");
        write(app.join("local.conf"), "mine");
    };
    let refuses = |args: &[&str]| {
        let o = w.cz(args);
        let said = out(&o) + &err(&o);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {said}");
        let why = "would overwrite these files here: local.conf. Move or commit them";
        assert!(said.contains(why), "{args:?}: {said}");
        assert_eq!(w.read("local.conf"), "mine");
    };
    w.ok(&["start", "feat/a"]);
    w.save(&app, "a", "x\n", "feat: add a");
    w.squash("feat/a");
    w.upstream("local.conf", "theirs");
    w.git(&["fetch", "-q"]);
    w.git(&["branch", "-f", "main", "origin/main"]);
    mine();
    refuses(&["start", "feat/b"]);
    refuses(&["finish"]);
    assert_eq!(w.git(&["branch", "--show-current"]), "feat/a");
    assert_eq!(w.branches(), "feat/a main");

    // Undo goes back to a branch that has the file.
    fs::remove_file(app.join("local.conf")).unwrap();
    w.ok(&["finish"]);
    w.git(&["branch", "keeps", "main"]);
    w.git(&["rm", "-q", "local.conf"]);
    w.git(&["commit", "-qm", "chore: drop it"]);
    w.git(&["push", "-q", "origin", "main"]);
    w.git(&["switch", "-q", "keeps"]);
    w.ok(&["start", "feat/c"]);
    mine();
    refuses(&["undo"]);
    fs::remove_file(app.join("local.conf")).unwrap();
    assert!(w.ok(&["undo"]).contains("back on keeps"));
    assert_eq!(w.read("local.conf"), "theirs");
}

#[test]
fn f12d_a_commit_made_while_finish_runs_is_not_lost() {
    // An agent that stands in the folder commits right after it was moved, or right before it
    // is deleted.
    for (at, lands) in [("move", true), ("remove", false)] {
        let w = World::new();
        w.git(&["worktree", "add", "-q", "--detach", "../cmp"]);
        let cmp = w.0.path().join("cmp");
        let late = r#"#!/bin/sh
PATH="${PATH#*:}"; w="$(cd "$(dirname "$0")/.." && pwd)"
commit() { cd "$w"/.cmp.cz-rs-* && git commit -q --allow-empty -m "feat: late" && touch "$w/landed"; touch "$w/tried"; }
[ "$1 $2" = "worktree remove" ] && [ WHEN = remove ] && (commit)
git "$@"; code=$?
[ "$1 $2" = "worktree move" ] && [ WHEN = move ] && [ ! -e "$w/tried" ] && (commit)
exit $code
"#;
        let shim = w.0.path().join("bin/git");
        w.hook(shim.clone(), &late.replace("WHEN", at));
        let o = w.cz(&["finish", "../cmp"]);
        fs::remove_file(shim).unwrap();
        assert!(
            w.0.path().join("tried").exists(),
            "{at}: {} {}",
            out(&o),
            err(&o)
        );
        // The commit landed and stays, or the agent saw it fail.
        assert_eq!(w.0.path().join("landed").exists(), lands, "{}", err(&o));
        assert_eq!((o.status.success(), cmp.exists()), (!lands, lands));
        if lands {
            assert!(
                out(&o).contains("a commit arrived meanwhile"),
                "{}",
                out(&o)
            );
            assert_eq!(w.git_in(&cmp, &["log", "-1", "--format=%s"]), "feat: late");
            w.git_in(&cmp, &["commit", "-q", "--allow-empty", "-m", "feat: more"]);
        }
    }
}

#[test]
fn f12d_a_worktree_that_a_killed_finish_moved_comes_back() {
    let w = World::new();
    w.ok(&["start", "feat/a", "-w"]);
    let dir = w.tree("feat-a");
    w.save(&dir, "a", "a\n", "feat: add a");
    w.squash("feat/a");
    let cmp = w.0.path().join("cmp");
    w.git(&["worktree", "add", "-q", "--detach", "../cmp"]);
    let kill = "#!/bin/sh\nPATH=\"${PATH#*:}\" git \"$@\"; code=$?\n\
        case \"$*\" in \"worktree move\"*) kill -9 $PPID ;; esac\nexit $code\n";
    for (name, place) in [("feat/a", &dir), ("../cmp", &cmp)] {
        w.hook(w.0.path().join("bin/git"), kill);
        let o = w.cz(&["finish", name]);
        fs::remove_file(w.0.path().join("bin/git")).unwrap();
        assert!(o.status.code().is_none() && !place.exists());
        w.ok(&["undo"]);
        assert_eq!(w.git_in(place, &["status", "--porcelain"]), "");
        assert_eq!(w.git(&["worktree", "list"]).lines().count(), 3);
    }
}

fn commit_as(subject: &str) -> Vec<String> {
    let args = ["commit", "--type", "fix", "--subject", subject];
    args.map(String::from).to_vec()
}

#[test]
fn f15a_commits_at_once_report_their_own() {
    let w = World::local();
    let app = w.app();
    // Without the wait, all of them would find the staged file.
    w.hook(app.join(".git/hooks/pre-commit"), "#!/bin/sh\nsleep 0.5\n");
    write(app.join("a"), "x\n");
    w.git(&["add", "a"]);
    let before = w.git(&["rev-parse", "HEAD"]);
    let all: Vec<_> = std::thread::scope(|s| {
        let run = |n: usize| {
            let args = commit_as(&format!("change number {n}"));
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            w.cz(&args)
        };
        let all: Vec<_> = (0..4).map(|n| s.spawn(move || run(n))).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let (done, not): (Vec<_>, Vec<_>) = all.iter().partition(|o| o.status.success());
    assert_eq!(done.len(), 1);
    let made = w.git(&["log", "-1", "--format=%h %s"]);
    assert_eq!(out(done[0]), format!("ok {made}"));
    for o in not {
        let why = err(o);
        assert!(
            why.contains("nothing is staged any more") && why.contains(&made),
            "{why}"
        );
    }
    assert_eq!(w.git(&["rev-parse", "HEAD~1"]), before);
    w.ok(&["undo"]);
    assert_eq!(w.git(&["rev-parse", "HEAD"]), before);
}

#[test]
fn f15a_a_commit_that_outlives_a_killed_command_is_named() {
    let w = World::local();
    let app = w.app();
    let hook = "#!/bin/sh\ntouch started; sleep 1\n";
    w.hook(app.join(".git/hooks/pre-commit"), hook);
    write(app.join("a"), "x\n");
    w.git(&["add", "a"]);
    let first = commit_as("add the first");
    let first: Vec<_> = first.iter().map(String::as_str).collect();
    let mut first = w
        .command(&app, env!("CARGO_BIN_EXE_cz-rs"), &first)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    while !app.join("started").exists() {
        std::thread::yield_now();
    }
    first.kill().unwrap();
    first.wait().unwrap();
    let why = w.no(&["commit", "--type", "fix", "--subject", "add it again"]);
    let made = w.git(&["log", "-1", "--format=%h %s"]);
    assert!(made.ends_with("fix: add the first"), "{made}");
    assert!(why.contains(&made), "{why}");
}
