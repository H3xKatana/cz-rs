//! Stacks and queue against real repositories, a bare remote and a fake `gh`.
//! Test names start with the requirement in `docs/specs/SPEC-stacks.md`.
#![cfg(unix)]

use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
};
use tempfile::TempDir;

/// `acme/app.git`, the first clone `one`, and whatever else a test adds next to them.
struct World(TempDir);

const SUBMIT: &[&str] = &["stack", "submit", "--tested", "just test: passed"];

/// One worktree or clone.
struct Place {
    root: PathBuf,
    dir: PathBuf,
}

impl World {
    fn new() -> (Self, Place) {
        let world = Self(TempDir::new().unwrap());
        let root = world.0.path();
        fs::create_dir(root.join("bin")).unwrap();
        fs::create_dir(root.join("acme")).unwrap();
        let gh = root.join("bin/gh");
        fs::write(&gh, include_str!("fake-gh.py")).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        let here = world.place(".");
        here.git(&["init", "-q", "--bare", "-b", "main", "acme/app.git"]);
        let one = world.clone_as("one");
        one.commit("base", "one\ntwo\nthree\n");
        one.git(&["push", "-q", "origin", "main"]);
        one.git(&["remote", "set-head", "origin", "main"]);
        (world, one)
    }
    fn place(&self, name: &str) -> Place {
        let root = self.0.path().canonicalize().unwrap();
        Place {
            dir: root.join(name),
            root,
        }
    }
    fn clone_as(&self, name: &str) -> Place {
        self.place(".").git(&["clone", "-q", "acme/app.git", name]);
        let place = self.place(name);
        place.git(&["config", "user.name", "T"]);
        place.git(&["config", "user.email", "t@example.com"]);
        place
    }
    fn github(&self) -> Value {
        let text = fs::read_to_string(self.0.path().join("gh.json"));
        text.map_or(json!({"prs": [], "queue": false, "checks": []}), |t| {
            serde_json::from_str(&t).unwrap()
        })
    }
    fn change_github(&self, change: impl Fn(&mut Value)) {
        let mut state = self.github();
        change(&mut state);
        fs::write(self.0.path().join("gh.json"), state.to_string()).unwrap();
    }
    fn bases(&self) -> Vec<(String, String)> {
        let state = self.github();
        let prs = state["prs"].as_array().unwrap().iter();
        prs.map(|p| (text(&p["headRefName"]), text(&p["baseRefName"])))
            .collect()
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().into()
}

impl Place {
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let path = format!("{}/bin:{}:{path}", self.root.display(), bin.display());
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(&self.dir)
            .env("PATH", path)
            .env("FAKE_GH", &self.root)
            .env("HOME", self.root.join("no-home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    #[track_caller]
    fn git(&self, args: &[&str]) -> String {
        let o = self.command("git", args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", err(&o));
        out(&o)
    }
    fn try_cz(&self, args: &[&str]) -> Output {
        self.command("cz-rs", args).output().unwrap()
    }
    #[track_caller]
    fn cz(&self, args: &[&str]) -> String {
        let o = self.try_cz(args);
        assert!(o.status.success(), "{args:?}: {}{}", out(&o), err(&o));
        out(&o)
    }
    /// The error of a command that must fail.
    #[track_caller]
    fn refused(&self, args: &[&str]) -> String {
        let o = self.try_cz(args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}{}", out(&o), err(&o));
        err(&o) + &out(&o)
    }
    /// What a person is asked to approve, after a command that needs it.
    #[track_caller]
    fn asked(&self, args: &[&str]) -> String {
        let o = self.try_cz(args);
        assert_eq!(o.status.code(), Some(5), "{args:?}: {}{}", out(&o), err(&o));
        text(&self.request()["command"])
    }
    fn request_file(&self) -> String {
        let name = [
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "CZ_APPROVAL",
        ];
        self.git(&name)
    }
    fn request(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.request_file()).unwrap()).unwrap()
    }
    /// Stores the answer the way `cz-rs approve` does.
    fn agree(&self) {
        let mut request = self.request();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        request["approved_at"] = now.into();
        fs::write(self.request_file(), request.to_string()).unwrap();
    }
    /// Asks, approves and repeats. Returns the plan and the result.
    #[track_caller]
    fn approved(&self, args: &[&str]) -> (String, String) {
        let plan = self.asked(args);
        self.agree();
        (plan, self.cz(args))
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.dir.join(name), text).unwrap();
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap()
    }
    /// Commits a file named and titled after `name`.
    fn commit(&self, name: &str, text: &str) {
        self.write(name, text);
        self.git(&["add", name]);
        let title = format!("feat: add {name}");
        self.git(&["commit", "-q", "-m", &title, "-m", "It is needed."]);
    }
    fn tip(&self, name: &str) -> String {
        self.git(&["rev-parse", name])
    }
    /// Titles of the commits in a range, oldest first.
    fn titles(&self, range: &str) -> Vec<String> {
        let list = self.git(&["log", "--reverse", "--format=%s", range]);
        list.lines()
            .map(|l| l.trim_start_matches("feat: add ").into())
            .collect()
    }
    fn branch(&self) -> String {
        self.git(&["branch", "--show-current"])
    }
    /// `a` changes `shared`, `b` and `c` add a file each; all three on top of main.
    fn stack(&self) {
        self.cz(&["stack", "create", "a"]);
        self.commit("shared", "from a\n");
        self.cz(&["stack", "create", "b"]);
        self.commit("b", "b\n");
        self.cz(&["stack", "create", "c"]);
        self.commit("c", "c\n");
    }
    fn amend(&self, branch: &str, file: &str, text: &str) {
        self.git(&["switch", "-q", branch]);
        self.write(file, text);
        self.git(&["commit", "-q", "--amend", "--no-edit", "-a"]);
    }
    fn worktree(&self, world: &World, name: &str, branch: &str) -> Place {
        let place = world.place(name);
        self.git(&["worktree", "add", "-q", place.dir.to_str().unwrap(), branch]);
        place
    }
    fn start(&self, args: &[&str]) -> Child {
        let mut command = self.command("cz-rs", args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.spawn().unwrap()
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

#[test]
fn t1_t2_create_and_show_a_stack() {
    let (_w, one) = World::new();
    assert!(one.cz(&["stack"]).contains("stack create"));
    one.stack();
    one.git(&["switch", "-q", "b"]);
    let shown = one.cz(&["stack"]);
    let expected =
        "main\n  a: 1 commit, not pushed\n> b: 1 commit, not pushed\n  c: 1 commit, not pushed";
    assert_eq!(shown, expected);
    // Git's own commands keep the records right.
    one.git(&["branch", "-m", "c", "d"]);
    assert!(one.cz(&["stack"]).contains("  d: 1 commit"));
    one.git(&["branch", "-D", "d"]);
    assert!(!one.cz(&["stack"]).contains("d:"));
}

#[test]
fn t1_create_needs_a_stack_or_the_trunk_below() {
    let (_w, one) = World::new();
    one.git(&["switch", "-qc", "loose"]);
    let why = one.refused(&["stack", "create", "x"]);
    assert!(why.contains("stack track --parent main"), "{why}");
    one.commit("loose", "x");
    one.cz(&["stack", "track", "--parent", "main"]);
    one.cz(&["stack", "create", "x"]);
    assert!(one.cz(&["stack"]).contains("loose: 1 commit"));
    one.git(&["switch", "-q", "loose"]);
    let why = one.refused(&["stack", "track", "--parent", "x"]);
    assert!(why.contains("cannot be below"), "{why}");
}

#[test]
fn t3_restack_after_a_lower_branch_was_amended() {
    let (_w, one) = World::new();
    one.stack();
    one.amend("a", "shared", "from a, better\n");
    assert!(one
        .cz(&["stack"])
        .contains("b: 1 commit, not pushed, needs restack"));
    let done = one.cz(&["stack", "restack"]);
    assert!(done.contains("b rebased onto a"), "{done}");
    assert!(done.contains("c rebased onto b"), "{done}");
    // Only the own commits moved, and the caller is where it was.
    assert_eq!(one.titles("main..c"), ["shared", "b", "c"]);
    assert_eq!(one.git(&["show", "c:shared"]), "from a, better");
    assert_eq!(one.branch(), "a");
    let again = one.cz(&["stack", "restack"]);
    assert_eq!(again, "ok every branch is on top of its parent");
}

#[test]
fn t3_a_newer_trunk_moves_the_stack_only_on_request() {
    let (w, one) = World::new();
    one.stack();
    let two = w.clone_as("two");
    two.commit("news", "n");
    two.git(&["push", "-q", "origin", "main"]);
    let before = one.tip("c");
    one.cz(&["stack", "restack"]);
    assert_eq!(one.tip("c"), before);
    one.cz(&["stack", "restack", "--latest"]);
    assert_eq!(one.titles("origin/main..c"), ["shared", "b", "c"]);
}

#[test]
fn t3_moving_a_branch_takes_only_its_own_commits() {
    let (_w, one) = World::new();
    one.stack();
    let done = one.cz(&["stack", "track", "--parent", "a"]);
    assert!(done.contains("restack"), "{done}");
    one.cz(&["stack", "restack"]);
    assert_eq!(one.titles("a..c"), ["c"]);
    assert_eq!(one.titles("main..b"), ["shared", "b"]);
}

/// Another clone or a person merges `a` on GitHub as one commit with a different text.
fn squash_a(w: &World, one: &Place, change: bool) {
    one.commit("more", "second commit of a\n");
    one.git(&["push", "-q", "origin", "HEAD:refs/heads/a"]);
    let gh = one.command(
        "gh",
        &[
            "pr", "create", "--head", "a", "--base", "main", "--title", "feat: a",
        ],
    );
    let mut gh = gh;
    assert!(gh.output().unwrap().status.success());
    let merged = one
        .command("gh", &["test-merge", "1", "squash"])
        .output()
        .unwrap();
    assert!(merged.status.success(), "{}", err(&merged));
    let two = w.clone_as("two");
    if change {
        // The squash on main no longer equals the branch.
        two.write("shared", "from a, edited while merging\n");
        two.git(&["commit", "-qa", "--amend", "-m", "feat: a"]);
        two.git(&["push", "-qf", "origin", "main"]);
        let id = two.tip("HEAD");
        w.change_github(|g| g["prs"][0]["mergeCommit"]["oid"] = id.clone().into());
    }
}

fn stack_on_long_a(one: &Place) {
    one.cz(&["stack", "create", "a"]);
    one.commit("shared", "from a\n");
}

#[test]
fn t4_restack_after_the_bottom_was_squash_merged() {
    for change in [false, true] {
        let (w, one) = World::new();
        stack_on_long_a(&one);
        squash_a(&w, &one, change);
        one.cz(&["stack", "create", "b"]);
        // Edits the line `a` added: a plain rebase onto main would conflict.
        one.write("shared", "from b\n");
        one.git(&["commit", "-qam", "feat: add b"]);
        let done = one.try_cz(&["stack", "restack"]);
        if change {
            // A real conflict with what was edited during the merge, in `b` only.
            let why = err(&done);
            assert!(why.contains("b conflicts with main in: shared"), "{why}");
            one.write("shared", "from b\n");
            one.git(&["add", "shared"]);
            one.cz(&["stack", "restack"]);
        } else {
            assert!(
                out(&done).contains("a has landed in main"),
                "{}",
                err(&done)
            );
        }
        assert_eq!(one.titles("origin/main..b"), ["b"]);
        assert_eq!(one.git(&["show", "b:shared"]), "from b");
        assert_eq!(one.git(&["show", "b:more"]), "second commit of a");
        assert!(!one.cz(&["stack"]).contains("a:"));
        // The branch itself is kept.
        assert_eq!(one.titles("main..a"), ["shared", "more"]);
    }
}

#[test]
fn t4_other_merge_methods_are_seen_as_landed_too() {
    for method in ["merge", "rebase"] {
        let (w, one) = World::new();
        one.stack();
        let two = w.clone_as("two");
        two.commit("news", "n");
        one.git(&["push", "-q", "origin", "a"]);
        two.git(&["fetch", "-q"]);
        match method {
            "merge" => two.git(&["merge", "-q", "--no-edit", "origin/a"]),
            _ => two.git(&["cherry-pick", "origin/a"]),
        };
        two.git(&["push", "-q", "origin", "main"]);
        let done = one.cz(&["stack", "restack"]);
        assert!(done.contains("a has landed in main"), "{method}: {done}");
        assert_eq!(one.titles("origin/main..c"), ["b", "c"], "{method}");
    }
}

#[test]
fn t4_commits_made_after_the_merge_are_kept() {
    let (w, one) = World::new();
    stack_on_long_a(&one);
    squash_a(&w, &one, false);
    one.commit("late", "after the merge");
    one.cz(&["stack", "restack"]);
    assert_eq!(one.titles("origin/main..a"), ["late"]);
}

/// `b` and `a` both change `shared`, so moving `b` conflicts.
fn conflicting(one: &Place) {
    one.stack();
    one.git(&["switch", "-q", "b"]);
    one.write("shared", "from b\n");
    one.git(&["commit", "-qam", "feat: add edit"]);
    one.git(&["switch", "-q", "c"]);
    one.cz(&["stack", "restack"]);
    one.amend("a", "shared", "new a\n");
    one.git(&["switch", "-q", "c"]);
}

#[test]
fn t5_a_conflict_in_the_middle_stops_and_continues() {
    for merge in [false, true] {
        let (_w, one) = World::new();
        conflicting(&one);
        let old = one.tip("c");
        let args = ["stack", "restack", "--merge"];
        let why = one.refused(&args[..if merge { 3 } else { 2 }]);
        assert!(why.contains("b conflicts with a in: shared"), "{why}");
        assert!(why.contains("then: cz-rs stack restack"), "{why}");
        assert_eq!(one.tip("c"), old);
        // Unresolved files stop it again.
        assert!(one.refused(&["stack", "restack"]).contains("conflicts"));
        assert!(one.read("shared").contains("<<<<<<<"));
        one.write("shared", "both\n");
        one.git(&["add", "shared"]);
        let done = one.cz(&["stack", "restack"]);
        assert!(done.contains("c "), "{done}");
        assert_eq!(one.branch(), "c");
        assert_eq!(one.read("shared"), "both\n");
        one.git(&["merge-base", "--is-ancestor", "a", "c"]);
        if merge {
            // Nothing was replaced.
            one.git(&["merge-base", "--is-ancestor", &old, "c"]);
        } else {
            assert_eq!(one.titles("main..c"), ["shared", "b", "edit", "c"]);
        }
        one.cz(&["stack", "undo"]);
        assert_eq!(one.tip("c"), old);
    }
}

#[test]
fn t6_undo_restores_every_branch_during_and_after_a_restack() {
    for merge in [false, true] {
        let (_w, one) = World::new();
        conflicting(&one);
        let before = one.git(&["for-each-ref", "refs/heads"]);
        let records = one.git(&["config", "--get-regexp", "cz-stack"]);
        let args = ["stack", "restack", "--merge"];
        one.refused(&args[..if merge { 3 } else { 2 }]);
        one.write("shared", "half done\n");
        one.cz(&["stack", "undo"]);
        assert_eq!(one.git(&["for-each-ref", "refs/heads"]), before);
        assert_eq!(one.git(&["config", "--get-regexp", "cz-stack"]), records);
        assert_eq!(one.branch(), "c");
        assert_eq!(one.git(&["status", "--porcelain"]), "");
        assert!(one
            .refused(&["stack", "undo"])
            .contains("no restack to undo"));
    }
}

#[test]
fn t6_undo_never_drops_newer_commits() {
    let (_w, one) = World::new();
    one.stack();
    one.amend("a", "shared", "x\n");
    one.cz(&["stack", "restack"]);
    one.git(&["switch", "-q", "c"]);
    one.commit("later", "l");
    let kept = one.tip("c");
    let why = one.refused(&["stack", "undo"]);
    assert!(why.contains("c changed after the restack"), "{why}");
    assert_eq!(one.tip("c"), kept);
}

#[test]
fn t6_undo_brings_a_landed_branch_back() {
    let (w, one) = World::new();
    stack_on_long_a(&one);
    squash_a(&w, &one, false);
    one.cz(&["stack", "create", "b"]);
    one.commit("b", "b");
    let old = one.tip("b");
    one.cz(&["stack", "restack"]);
    one.cz(&["stack", "undo"]);
    assert_eq!(one.tip("b"), old);
    assert!(one.cz(&["stack"]).contains("a: 2 commits"));
}

#[test]
fn t7_a_dirty_tree_or_an_unfinished_merge_is_refused() {
    let (_w, one) = World::new();
    one.stack();
    one.amend("a", "shared", "x\n");
    let old = one.tip("b");
    one.write("shared", "unsaved\n");
    for args in [&["stack", "restack"][..], &["stack", "land"]] {
        assert!(one.refused(args).contains("uncommitted changes"));
    }
    assert_eq!(
        (one.tip("b"), one.read("shared")),
        (old, "unsaved\n".into())
    );
    one.git(&["checkout", "-q", "shared"]);
    // A rebase that is not ours is not continued.
    one.git(&["switch", "-qc", "x", "main"]);
    one.commit("shared", "other\n");
    let mine = one.command("git", &["rebase", "a"]).output().unwrap();
    assert!(!mine.status.success());
    assert!(one
        .refused(&["stack", "restack"])
        .contains("not finished here"));
}

#[test]
fn t8_a_killed_restack_can_go_on_or_back() {
    for undo in [false, true] {
        let (_w, one) = World::new();
        one.stack();
        one.amend("a", "shared", "x\n");
        let old = one.tip("c");
        // Kills cz-rs when git starts on `b`, and git with it.
        let hook = one.dir.join(".git/hooks/pre-rebase");
        fs::write(
            &hook,
            "#!/usr/bin/env python3\nimport os\ngit = os.getppid()\ntry:\n    cz = int(open(f'/proc/{git}/stat').read().rsplit(')', 1)[1].split()[1])\nexcept OSError:\n    import subprocess\n    cz = int(subprocess.check_output(['ps', '-o', 'ppid=', '-p', str(git)]))\nos.kill(cz, 9)\nos.kill(git, 9)\n",
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        let o = one.try_cz(&["stack", "restack"]);
        assert_eq!(o.status.code(), None, "{}{}", out(&o), err(&o));
        fs::remove_file(&hook).unwrap();
        if undo {
            one.cz(&["stack", "undo"]);
            assert_eq!(one.tip("c"), old);
        } else {
            one.cz(&["stack", "restack"]);
            assert_eq!(one.titles("main..c"), ["shared", "b", "c"]);
            one.cz(&["stack", "undo"]);
            assert_eq!(one.tip("c"), old);
        }
    }
}

#[test]
fn t9_branches_in_other_worktrees_are_left_alone() {
    let (w, one) = World::new();
    one.stack();
    one.git(&["switch", "-q", "a"]);
    let two = one.worktree(&w, "two", "b");
    two.write("draft", "not saved in git");
    one.amend("a", "shared", "x\n");
    let old = (one.tip("b"), one.tip("c"));
    let why = one.refused(&["stack", "restack"]);
    assert!(why.contains("two stack restack"), "{why}");
    assert_eq!((one.tip("b"), one.tip("c")), old);
    // Its owner moves it, and what is above.
    two.cz(&["stack", "restack"]);
    assert_eq!(one.titles("main..c"), ["shared", "b", "c"]);
    assert_eq!(two.read("draft"), "not saved in git");
}

#[test]
fn t10_two_agents_restack_at_once() {
    let (w, one) = World::new();
    one.stack();
    // Two more branches on `a`, each with its own agent.
    one.git(&["switch", "-q", "a"]);
    one.git(&["branch", "-D", "c"]);
    one.git(&["branch", "-D", "b"]);
    let mut agents = Vec::new();
    for name in ["x", "y"] {
        one.git(&["branch", name]);
        let agent = one.worktree(&w, name, name);
        agent.cz(&["stack", "track", "--parent", "a"]);
        for n in 0..5 {
            agent.commit(&format!("{name}{n}"), "text");
        }
        agents.push(agent);
    }
    for round in 0..5 {
        one.amend("a", "shared", &format!("round {round}\n"));
        let running: Vec<_> = agents
            .iter()
            .map(|a| a.start(&["stack", "restack"]))
            .collect();
        for child in running {
            let o = child.wait_with_output().unwrap();
            assert!(o.status.success(), "{}{}", out(&o), err(&o));
        }
    }
    for agent in &agents {
        let name = agent.branch();
        let expected: Vec<_> = (0..5).map(|n| format!("{name}{n}")).collect();
        assert_eq!(agent.titles(&format!("a..{name}")), expected);
        assert_eq!(agent.read("shared"), "round 4\n");
    }
}

#[test]
fn t10_two_agents_on_the_same_stack_lose_nothing() {
    let (w, one) = World::new();
    one.stack();
    one.git(&["switch", "-q", "a"]);
    let two = one.worktree(&w, "two", "c");
    for round in 0..5 {
        one.amend("a", "shared", &format!("round {round}\n"));
        let running = [&one, &two].map(|a| a.start(&["stack", "restack"]));
        // One of them may find the other in its way. It then says so and changes nothing.
        for child in running {
            child.wait_with_output().unwrap();
        }
        two.cz(&["stack", "restack"]);
        assert_eq!(one.titles("main..c"), ["shared", "b", "c"], "round {round}");
        assert_eq!(two.read("shared"), format!("round {round}\n"));
    }
}

#[test]
fn t11_submit_asks_once_then_pushes_and_opens_prs() {
    let (w, one) = World::new();
    one.stack();
    let why = one.refused(&["stack", "submit"]);
    assert!(why.contains("--tested"), "{why}");
    let plan = one.asked(SUBMIT);
    assert!(plan.contains("push 1 commit of a at"), "{plan}");
    assert!(plan.contains("b into a\ntitle: feat: add b"), "{plan}");
    assert!(plan.contains("just test: passed"), "{plan}");
    assert!(!plan.contains("REWRITES"), "{plan}");
    assert!(w.bases().is_empty() && one.git(&["ls-remote", "origin", "a"]).is_empty());
    let (_, done) = one.approved(SUBMIT);
    assert!(done.starts_with("ok opened #1 "), "{done}");
    assert_eq!(done.lines().count(), 3, "{done}");
    let pairs = [("a", "main"), ("b", "a"), ("c", "b")];
    assert_eq!(w.bases(), pairs.map(|(a, b)| (a.into(), b.into())));
    // Later the tests are not asked for again.
    assert_eq!(one.cz(&["stack", "submit"]), "ok nothing to submit");
    assert!(one.cz(&["stack"]).contains("c: 1 commit, pushed"));
}

#[test]
fn t11_a_push_whose_answer_is_lost_is_looked_up() {
    const UNKNOWN: &str = "It is not known whether it arrived";
    // Each script stands in front of git. `$real` is the git behind it.
    for (script, first, again) in [
        (
            "push) $real \"$@\"; echo 'the remote end hung up' >&2; exit 1;;",
            "",
            "",
        ),
        (
            "push) echo refused >&2; exit 1;;",
            "git push failed: refused",
            "nothing was pushed: refused",
        ),
        (
            "push) touch \"$0.down\"; exit 1;; ls-remote) [ ! -e \"$0.down\" ] || exit 1;;",
            UNKNOWN,
            UNKNOWN,
        ),
    ] {
        // New branches are pushed one by one, replaced ones all at once.
        for (replaced, result) in [(false, first), (true, again)] {
            let (_w, one) = World::new();
            one.stack();
            if replaced {
                one.approved(SUBMIT);
                one.amend("c", "c", "better\n");
            }
            let real = out(&one
                .command("sh", &["-c", "command -v git"])
                .output()
                .unwrap());
            one.asked(SUBMIT);
            one.agree();
            let git = one.root.join("bin/git");
            let text = format!(
                "#!/bin/sh\nreal={}\ncase \"$1\" in {script} esac\nexec $real \"$@\"\n",
                real.trim()
            );
            fs::write(&git, text).unwrap();
            fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
            let o = one.try_cz(SUBMIT);
            assert_eq!(o.status.success(), result.is_empty(), "{}", err(&o));
            assert!(err(&o).contains(result), "{result}: {}", err(&o));
        }
    }
}

#[test]
fn t11_an_approval_is_for_that_plan_only() {
    let (_w, one) = World::new();
    one.stack();
    one.asked(SUBMIT);
    one.agree();
    // A lower branch changes after the person agreed; HEAD does not.
    let other = one.git(&[
        "commit-tree",
        "b^{tree}",
        "-p",
        "a",
        "-m",
        "feat: other",
        "-m",
        "Why.",
    ]);
    one.git(&["branch", "-f", "b", &other]);
    one.cz(&["stack", "restack"]);
    one.asked(SUBMIT);
    assert!(one.git(&["ls-remote", "origin", "a"]).is_empty());
}

#[test]
fn t11_a_new_branch_on_a_rewritten_stack_is_a_second_question() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    one.cz(&["stack", "create", "d"]);
    one.commit("d", "d");
    one.amend("a", "shared", "x\n");
    one.cz(&["stack", "restack"]);
    let plan = one.asked(SUBMIT);
    assert!(
        plan.contains("REWRITES") && !plan.contains("into c"),
        "{plan}"
    );
    one.agree();
    let o = one.try_cz(SUBMIT);
    assert_eq!(o.status.code(), Some(5));
    assert!(
        err(&o).contains("ok updated a, b, c on origin"),
        "{}",
        err(&o)
    );
    assert_eq!(w.bases().len(), 3);
    one.agree();
    assert!(one.cz(SUBMIT).starts_with("ok opened #4"));
}

#[test]
fn t12_rewriting_is_named_and_merging_avoids_it() {
    for merge in [false, true] {
        let (_w, one) = World::new();
        one.stack();
        one.approved(SUBMIT);
        let published = one.tip("c");
        one.git(&["switch", "-q", "a"]);
        one.write("shared", "review fix\n");
        one.git(&["commit", "-qam", "fix: follow the review"]);
        let args = ["stack", "restack", "--merge"];
        one.cz(&args[..if merge { 3 } else { 2 }]);
        let (plan, _) = one.approved(SUBMIT);
        assert_eq!(
            plan.contains("REWRITES PUBLISHED HISTORY"),
            !merge,
            "{plan}"
        );
        assert_eq!(plan.contains("stack restack --merge"), !merge, "{plan}");
        assert_eq!(one.git(&["show", "origin/c:shared"]), "review fix");
        let kept = one.command(
            "git",
            &["merge-base", "--is-ancestor", &published, "origin/c"],
        );
        let mut kept = kept;
        assert_eq!(kept.status().unwrap().success(), merge);
    }
}

#[test]
fn t12_merge_mode_survives_a_squash_merge_below() {
    let (w, one) = World::new();
    stack_on_long_a(&one);
    squash_a(&w, &one, false);
    one.cz(&["stack", "create", "b"]);
    one.write("shared", "from b\n");
    one.git(&["commit", "-qam", "feat: add b"]);
    let old = one.tip("b");
    let done = one.cz(&["stack", "restack", "--merge"]);
    assert!(done.contains("b now includes main"), "{done}");
    one.git(&["merge-base", "--is-ancestor", &old, "b"]);
    assert_eq!(
        one.git(&["diff", "--name-only", "origin/main", "b"]),
        "shared"
    );
}

#[test]
fn t13_a_branch_others_changed_is_never_replaced() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    let two = w.clone_as("two");
    two.git(&["switch", "-q", "b"]);
    two.commit("theirs", "work of someone else");
    two.git(&["push", "-q", "origin", "b"]);
    one.amend("b", "b", "mine\n");
    one.cz(&["stack", "restack"]);
    let why = one.refused(SUBMIT);
    assert!(why.contains("b on origin has changes"), "{why}");
    assert!(why.contains("Nothing was pushed"), "{why}");
    // Following the advice keeps both.
    let id = why.split("cherry-pick ").nth(1).unwrap();
    one.git(&["cherry-pick", id]);
    one.cz(&["stack", "restack"]);
    let (plan, _) = one.approved(SUBMIT);
    assert!(plan.contains("push b to origin, REWRITES"), "{plan}");
    assert_eq!(
        one.git(&["show", "origin/b:theirs"]),
        "work of someone else"
    );
}

#[test]
fn t13_the_same_changes_rebased_by_github_are_not_someone_elses() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    let two = w.clone_as("two");
    two.commit("news", "n");
    two.git(&["push", "-q", "origin", "main"]);
    two.git(&["switch", "-q", "a"]);
    two.git(&["rebase", "-q", "main"]);
    two.git(&["push", "-qf", "origin", "a"]);
    one.git(&["switch", "-q", "a"]);
    one.commit("next", "n");
    one.cz(&["stack", "restack"]);
    let (plan, _) = one.approved(SUBMIT);
    assert!(plan.contains("push a to origin, REWRITES"), "{plan}");
}

#[test]
fn t13_a_push_that_arrives_in_between_is_not_overwritten() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    one.amend("c", "c", "mine\n");
    let two = w.clone_as("two");
    two.git(&["switch", "-q", "c"]);
    two.commit("theirs", "x");
    let plan = one.asked(SUBMIT);
    assert!(plan.contains("REWRITES"), "{plan}");
    one.agree();
    // Runs after cz-rs has looked at the remote and before it pushes.
    let push = format!("git -C {} push -q origin c", two.dir.display());
    fs::write(w.0.path().join("meanwhile"), push).unwrap();
    let why = one.refused(SUBMIT);
    assert!(why.contains("nothing was pushed"), "{why}");
    assert_eq!(one.git(&["ls-remote", "origin", "c"])[..40], two.tip("c"));
}

#[test]
fn t11_a_secret_in_any_branch_stops_submit() {
    let (_w, one) = World::new();
    one.stack();
    one.git(&["switch", "-q", "b"]);
    one.commit(
        "key",
        &format!("ghp_{}\n", "aB3dE6gH9jK2mN5pQ8rS1tU4vW7xY0zA3bC6"),
    );
    one.git(&["switch", "-q", "a"]);
    one.cz(&["stack", "restack"]);
    let why = one.refused(SUBMIT);
    assert!(why.contains("key:1") && !why.contains("ghp_"), "{why}");
}

#[test]
fn t14_land_merges_the_bottom_and_moves_the_rest() {
    let (w, one) = World::new();
    one.stack();
    assert!(one.refused(&["stack", "land"]).contains("no open PR"));
    one.approved(SUBMIT);
    w.change_github(|g| {
        g["checks"] = json!([{"name": "test", "status": "COMPLETED", "conclusion": "SUCCESS"}]);
    });
    let (plan, done) = one.approved(&["stack", "land"]);
    assert!(plan.contains("merge #1 (a, "), "{plan}");
    assert!(plan.contains("all checks passed (1)"), "{plan}");
    assert!(done.starts_with("ok #1 (a) landed in main"), "{done}");
    assert!(done.ends_with("Next: cz-rs stack submit"), "{done}");
    assert_eq!(one.titles("origin/main..c"), ["b", "c"]);
    let (plan, _) = one.approved(SUBMIT);
    assert!(
        plan.contains("change the base of #2 (b) from a to main"),
        "{plan}"
    );
    assert_eq!(w.bases()[1], ("b".into(), "main".into()));
    // The next one lands the same way, down to the last.
    one.approved(&["stack", "land"]);
    one.approved(SUBMIT);
    one.approved(&["stack", "land"]);
    assert!(one.cz(&["stack"]).contains("no stack here"));
    one.git(&["diff", "--quiet", "origin/main", "c", "--"]);
}

#[test]
fn t15_land_takes_only_what_was_tested() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    let refused = |checks: Value, expected: &str| {
        w.change_github(|g| g["checks"] = checks.clone());
        let why = one.refused(&["stack", "land"]);
        assert!(why.contains(expected), "{why}");
    };
    let failed = json!([{"name": "test", "status": "COMPLETED", "conclusion": "FAILURE"}]);
    refused(failed, "checks failed on #1: test");
    refused(
        json!([{"context": "ci", "state": "PENDING"}]),
        "still waits for: ci",
    );
    refused(
        json!([{"name": "t", "status": "QUEUED", "conclusion": ""}]),
        "still waits for: t",
    );
    w.change_github(|g| g["checks"] = json!([]));
    assert!(one.asked(&["stack", "land"]).contains("NO CHECKS RAN"));
    // Someone else lands first: the old result no longer counts.
    let two = w.clone_as("two");
    two.commit("news", "n");
    two.git(&["push", "-q", "origin", "main"]);
    refused(json!([]), "main has moved since a was tested");
    one.cz(&["stack", "restack", "--latest"]);
    refused(json!([]), "not up to date with a");
    one.approved(SUBMIT);
    one.approved(&["stack", "land"]);
}

#[test]
fn t16_a_new_clone_rebuilds_the_stack_from_prs() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    let two = w.clone_as("two");
    two.git(&["switch", "-q", "b"]);
    assert!(two
        .refused(&["stack", "restack"])
        .contains("not in a stack"));
    two.cz(&["stack", "track", "--from-prs"]);
    let shown = two.cz(&["stack"]);
    assert_eq!(
        shown,
        "main\n  a: 1 commit, pushed\n> b: 1 commit, pushed\n  c: 1 commit, pushed"
    );
}

#[test]
fn q1_without_a_queue_it_says_what_to_do() {
    let (_w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    let why = one.refused(&["queue", "add"]);
    assert!(why.contains("main has no merge queue"), "{why}");
    assert!(why.contains("cz-rs stack land"), "{why}");
}

#[test]
fn q1_q2_q3_q4_a_stack_goes_through_the_queue() {
    let (w, one) = World::new();
    one.stack();
    one.approved(SUBMIT);
    w.change_github(|g| g["queue"] = true.into());
    assert!(one.cz(&["queue"]).contains("a #1: not in the queue"));
    one.git(&["switch", "-q", "b"]);
    let (plan, done) = one.approved(&["queue", "add"]);
    assert!(plan.contains("these PRs are a stack"), "{plan}");
    assert!(
        plan.contains("queue #2 (b, ") && !plan.contains("#3"),
        "{plan}"
    );
    assert_eq!(done, "ok queued #1, #2. Follow with: cz-rs queue");
    let shown = one.cz(&["queue"]);
    let line = "a #1: position 1, awaiting checks, about 2 min left";
    assert!(shown.starts_with(line), "{shown}");
    assert!(shown.ends_with("c #3: not in the queue"), "{shown}");
    let (_, done) = one.approved(&["queue", "remove"]);
    assert_eq!(done, "ok #2 left the queue");
    assert!(one
        .refused(&["queue", "remove"])
        .contains("not in the queue"));
    w.change_github(|g| {
        g["prs"][1]["left"] = json!([{"createdAt": "2026-12-01T10:00:00Z", "reason": "failed_checks",
            "beforeCommit": {"statusCheckRollup": {"contexts": {"nodes": [
                {"name": "lint", "conclusion": "SUCCESS"}, {"name": "test", "conclusion": "FAILURE"}]}}}}]);
    });
    let shown = one.cz(&["queue"]);
    assert!(
        shown
            .contains("b #2: left the queue at 2026-12-01T10:00:00Z: failed checks, failed: test."),
        "{shown}"
    );
}

#[test]
fn f31_finish_keeps_the_parent_of_a_live_stack() {
    let (w, one) = World::new();
    stack_on_long_a(&one);
    squash_a(&w, &one, false);
    one.cz(&["stack", "create", "b"]);
    one.git(&["switch", "-q", "main"]);
    for args in [&["finish", "a"][..], &["trees", "clean", "--apply"]] {
        one.try_cz(args);
        assert!(one.git(&["branch"]).contains("a\n"), "{args:?}");
    }
    let why = one.refused(&["finish", "a"]);
    assert!(why.contains("b is stacked on it"), "{why}");
    // `b` stands on the merged commit, but nobody has worked on it yet.
    let kept = one.cz(&["finish", "--all"]);
    assert!(kept.contains("kept b: no commits of its own yet"), "{kept}");
    // The advice works, and then nothing holds `a` any more.
    one.git(&["switch", "-q", "b"]);
    one.commit("b", "b\n");
    one.cz(&["stack", "restack"]);
    one.git(&["switch", "-q", "main"]);
    let done = one.cz(&["finish", "a"]);
    assert!(done.contains("removed a"), "{done}");
    assert_eq!(one.titles("origin/main..b"), ["b"]);
}

#[test]
fn f31_undo_of_finish_restores_the_place_in_the_stack() {
    let (_w, one) = World::new();
    one.cz(&["stack", "create", "a"]);
    one.commit("a", "a\n");
    let place = ["config", "branch.a.cz-stack"];
    let before = one.git(&place);
    one.git(&["push", "-q", "origin", "a:main"]);
    one.cz(&["finish"]);
    assert!(!one
        .command("git", &place)
        .output()
        .unwrap()
        .status
        .success());
    one.cz(&["undo"]);
    assert_eq!(one.git(&place), before);
    assert_eq!(one.branch(), "a");
}

#[test]
fn f32_sync_does_not_merge_into_the_middle_of_a_stack() {
    let (w, one) = World::new();
    one.stack();
    let two = w.clone_as("two");
    two.commit("news", "n");
    two.git(&["push", "-q", "origin", "main"]);
    for branch in ["a", "b", "c"] {
        one.git(&["switch", "-q", branch]);
        let before = one.tip(branch);
        let why = one.refused(&["sync"]);
        assert!(why.contains("cz-rs stack restack --latest"), "{why}");
        assert_eq!(one.tip(branch), before);
    }
    one.cz(&["stack", "restack", "--latest"]);
    assert_eq!(one.titles("origin/main..c"), ["shared", "b", "c"]);
    // One branch alone has nothing above or below that could be left behind.
    one.git(&["switch", "-q", "main"]);
    one.cz(&["sync"]);
    one.cz(&["stack", "create", "alone"]);
    one.commit("alone", "x");
    two.commit("later", "n");
    two.git(&["push", "-q", "origin", "main"]);
    one.cz(&["sync"]);
    assert!(one.cz(&["stack"]).contains("alone: "));
    assert_eq!(one.read("later"), "n");
}

#[test]
fn f33_undo_in_a_stack_says_what_is_left_to_do() {
    let (_w, one) = World::new();
    one.cz(&["start", "feat/a"]);
    one.cz(&["stack", "track", "--parent", "main"]);
    one.cz(&["stack", "create", "b"]);
    one.git(&["switch", "-q", "feat/a"]);
    let why = one.refused(&["undo"]);
    assert!(why.contains("b is stacked on feat/a"), "{why}");
    assert_eq!(one.branch(), "feat/a");

    // `b` keeps its own commit and loses the one that was undone below it.
    one.write("extra", "x");
    one.git(&["add", "extra"]);
    one.cz(&["commit", "--type", "feat", "--subject", "add extra"]);
    one.git(&["switch", "-q", "b"]);
    one.cz(&["stack", "restack"]);
    one.commit("b", "b\n");
    one.git(&["switch", "-q", "feat/a"]);
    let done = one.cz(&["undo"]);
    assert!(done.contains("Next: cz-rs stack restack"), "{done}");
    one.git(&["stash", "push", "-q"]);
    one.cz(&["stack", "restack"]);
    assert_eq!(one.titles("main..b"), ["b"]);

    // A restack moved the commit, so it has its own way back.
    one.git(&["switch", "-q", "b"]);
    one.write("c", "c");
    one.git(&["add", "c"]);
    one.cz(&["commit", "--type", "feat", "--subject", "add c"]);
    one.git(&["switch", "-q", "feat/a"]);
    one.commit("more", "m");
    one.git(&["switch", "-q", "b"]);
    one.cz(&["stack", "restack"]);
    let why = one.refused(&["undo"]);
    assert!(why.contains("cz-rs stack undo"), "{why}");
}
