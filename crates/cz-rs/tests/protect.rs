//! `protect` and the push checks against real repos, a bare remote and a fake `gh` that
//! remembers what is written to it. Test names start with the requirement in SPEC-protect. The
//! JSON has the shape the GitHub API gives.
#![cfg(unix)]
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

/// `gh api <path>` answers from the file with that name, `/` written as `_`. A write is stored as
/// the server would store it, unless the file `deaf` exists.
const FAKE: &str = r#"#!/bin/sh
d="$GH_FAKE"; echo "$*" >> "$d/calls"
name() { echo "${1%%\?*}" | tr / _; }
case "$1 $2" in
"repo view") echo '{"nameWithOwner":"acme/app","defaultBranchRef":{"name":"main"}}'; exit 0;;
"api -X")
  body=$(cat); echo "$body" > "$d/body"
  if [ -f "$d/refuse" ]; then cat "$d/refuse" >&2; exit 1; fi
  if [ -f "$d/deaf" ]; then echo '{}'; exit 0; fi
  if [ "$3" = PUT ]; then id="${4##*/}"; else id=$((99 + $(ls "$d" | grep -c rulesets_))); fi
  printf '{"id":%s,"source_type":"Repository","source":"acme/app",%s\n' "$id" "${body#?}" > "$d/repos_acme_app_rulesets_$id"
  if [ "$3" = POST ]; then
    old=$(cat "$d/repos_acme_app_rulesets"); old="${old%]}"; [ "$old" = "[" ] || old="$old,"
    echo "$old{\"id\":$id,\"target\":\"branch\"}]" > "$d/repos_acme_app_rulesets"
  fi
  echo '{}'; exit 0;;
esac
f="$d/$(name "$2")"
if [ -f "$f" ]; then cat "$f"; exit 0; fi
echo "gh: Not Found (HTTP 404)" >&2; exit 1
"#;

const AGENTS: [&str; 6] = [
    "CLAUDECODE",
    "CODEX_CI",
    "CODEX_THREAD_ID",
    "OPENCODE",
    "PI_CODING_AGENT",
    "AI_AGENT",
];

struct World(TempDir);

impl World {
    /// `work` on main, pushed to a bare remote. The server knows one admin, `ann`, and no rules.
    fn new(config: &str, owners: &str) -> Self {
        let w = World(TempDir::new().unwrap());
        for dir in ["bin", "gh", "home"] {
            fs::create_dir_all(w.at(dir)).unwrap();
        }
        let gh = w.at("bin/gh");
        fs::write(&gh, FAKE).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        for args in [
            &["init", "-q", "--bare", "-b", "main", "acme/app.git"][..],
            &["init", "-q", "-b", "main", "work"],
        ] {
            assert!(w.command("git", args, ".").status().unwrap().success());
        }
        w.git(&["config", "user.name", "Ann"]);
        w.git(&["config", "user.email", "ann@example.com"]);
        w.git(&["remote", "add", "origin", "../acme/app.git"]);
        if !config.is_empty() {
            w.commit("cz-rs.toml", config);
        }
        if !owners.is_empty() {
            w.commit(".github/CODEOWNERS", owners);
        }
        w.commit("base", "base");
        w.git(&["push", "-q", "-u", "origin", "main"]);
        w.git(&["remote", "set-head", "origin", "main"]);
        // As `cz-rs setup` writes it, here also when no setting asks for it.
        let hook = w.at("work/.git/hooks/pre-push");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\nexec cz-rs pre-push \"$1\" \"$2\"\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

        w.answer("user", "ann");
        w.answer("repos/acme/app", r#"{"default_branch":"main","allow_merge_commit":true,"allow_squash_merge":true,"allow_rebase_merge":true,"permissions":{"admin":true,"maintain":true,"push":true,"triage":true,"pull":true}}"#);
        w.answer("repos/acme/app/rulesets", "[]");
        w.answer("repos/acme/app/branches/main", r#"{"name":"main","protected":false,"protection":{"enabled":false,"required_status_checks":{"enforcement_level":"off","contexts":[],"checks":[]}}}"#);
        w.people(&["ann", "bob", "cid"]);
        w.answer("repos/acme/app/commits/main/check-runs", r#"{"total_count":1,"check_runs":[{"id":1,"name":"ci","status":"completed","conclusion":"success"}]}"#);
        w.answer(
            "repos/acme/app/commits/main/status",
            r#"{"state":"pending","statuses":[],"total_count":0}"#,
        );
        w
    }
    fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }
    fn command(&self, program: &str, args: &[&str], dir: &str) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let path = format!("{}:{}:{path}", self.at("bin").display(), bin.display());
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(self.at(dir))
            .env("PATH", path)
            .env("GH_FAKE", self.at("gh"))
            .env("HOME", self.at("home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        for agent in AGENTS {
            c.env_remove(agent);
        }
        c
    }
    fn cz(&self, args: &[&str]) -> (i32, String) {
        both(&self.command("cz-rs", args, "work").output().unwrap())
    }
    fn try_git(&self, args: &[&str]) -> (i32, String) {
        both(&self.command("git", args, "work").output().unwrap())
    }
    fn git(&self, args: &[&str]) -> String {
        let (code, text) = self.try_git(args);
        assert_eq!(code, 0, "{args:?} {text}");
        text
    }
    fn commit(&self, name: &str, text: &str) {
        let path = self.at("work").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        self.git(&["add", "-f", name]);
        self.git(&["commit", "-qm", "feat: add the login page", "--", name]);
    }
    fn answer(&self, path: &str, text: &str) {
        fs::write(self.at("gh").join(path.replace('/', "_")), text).unwrap();
    }
    fn people(&self, logins: &[&str]) {
        let all: Vec<_> = logins
            .iter()
            .map(|l| format!(r#"{{"login":"{l}","permissions":{{"push":true}}}}"#))
            .collect();
        let all = format!("[{}]", all.join(","));
        self.answer("repos/acme/app/collaborators", &all);
    }
    /// A ruleset on the server.
    fn ruleset(&self, name: &str, source: &str, more: &str) {
        self.answer(
            "repos/acme/app/rulesets",
            r#"[{"id":7,"target":"branch"},{"id":8,"target":"tag"}]"#,
        );
        let text = format!(
            r#"{{"id":7,"name":"{name}","target":"branch","source_type":"{source}","source":"acme","enforcement":"active","conditions":{{"ref_name":{{"exclude":[],"include":["refs/heads/main"]}}}},{more}}}"#
        );
        self.answer("repos/acme/app/rulesets/7", &text);
    }
    fn body(&self) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(self.at("gh/body")).unwrap()).unwrap()
    }
    fn wrote(&self) -> bool {
        self.at("gh/body").exists()
    }
    /// Approves what is waiting, in a real pseudo-terminal, and returns what the person saw.
    fn approve(&self) -> String {
        let script =
            "(sleep 0.5; printf 'y\\r'; sleep 0.5) | script -qec 'cz-rs approve' /dev/null";
        let o = self.command("bash", &["-c", script], "work").output();
        both(&o.unwrap()).1
    }
    fn agent(&self, command: &str) -> (String, String) {
        let mut child = self
            .command("cz-rs", &["agent-hook"], "work")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let event = serde_json::json!({"hook_event_name": "PreToolUse", "tool_input": {"command": command}});
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(event.to_string().as_bytes()).unwrap();
        drop(stdin);
        let out = child.wait_with_output().unwrap().stdout;
        let answer: serde_json::Value = serde_json::from_slice(&out).unwrap_or_default();
        let get = |key: &str| {
            let text = answer["hookSpecificOutput"][key].as_str();
            text.unwrap_or_default().to_string()
        };
        (get("permissionDecision"), get("permissionDecisionReason"))
    }
}

fn both(o: &Output) -> (i32, String) {
    let text = [&o.stdout[..], &o.stderr].concat();
    let text = String::from_utf8_lossy(&text).trim().to_string();
    (o.status.code().unwrap_or(-1), text)
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "lacks {part:?}:\n{text}");
    }
}

#[test]
fn l1_without_config_nothing_new_happens() {
    let w = World::new("", "* @bob\n");
    w.commit("a", "a");
    assert_eq!(
        w.agent("git push origin main").1,
        "cz-rs: this pushes to a remote."
    );
    w.git(&["push", "-q", "origin", "main"]);
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 0);
    has(&text, &["protects no branch"]);
    assert!(!w.at("gh/calls").exists(), "asked GitHub");
}

/// The hook is installed, everything belongs to someone else, and only strict mode is on.
#[test]
fn l1_c1_both_checks_are_off_until_someone_turns_them_on() {
    for strict in ["", "user", "upstream"] {
        let w = World::new("", "* @bob\n");
        let before = w.agent("git push origin main");
        match strict {
            "user" => {
                fs::create_dir_all(w.at("home/.config/cz-rs")).unwrap();
                let own = "mode = 'strict'\n";
                fs::write(w.at("home/.config/cz-rs/config.toml"), own).unwrap();
            }
            "upstream" => drop(w.git(&["remote", "add", "upstream", "../acme/app.git"])),
            _ => {}
        }
        w.commit("a", "a");
        assert_eq!(w.git(&["push", "-q", "origin", "main"]), "", "{strict}");
        let there = w.git(&["ls-remote", "origin", "refs/heads/main"]);
        assert!(
            there.starts_with(&w.git(&["rev-parse", "HEAD"])),
            "{strict}"
        );
        // An agent's push is asked about as before, with nothing added.
        assert_eq!(w.agent("git push origin main"), before, "{strict}");
        assert!(!w.at("gh/calls").exists(), "{strict}: asked GitHub");
    }
}

#[test]
fn l2_the_hook_refuses_what_the_file_forbids() {
    let w = World::new(
        "[protect.main]\npull_request = true\n[protect.\"release/*\"]\nlinear = true\n",
        "",
    );
    w.git(&["push", "-q", "origin", "main:release/1"]);
    w.commit("a", "a");
    let (code, text) = w.try_git(&["push", "origin", "main"]);
    assert_ne!(code, 0);
    has(
        &text,
        &["main changes only through a pull request. Run: git switch -c <name>, then: cz-rs pr"],
    );

    // Fast-forward is fine on release/1, a dropped commit, a merge and a deletion are not.
    w.git(&["push", "-q", "origin", "main:release/1"]);
    let (code, text) = w.try_git(&["push", "-f", "origin", "main~1:release/1"]);
    assert_ne!(code, 0);
    has(
        &text,
        &[
            "release/1 is protected, and this push would drop commits",
            "git pull --rebase origin release/1",
        ],
    );
    let (code, text) = w.try_git(&["push", "origin", ":release/1"]);
    assert_ne!(code, 0);
    has(&text, &["cannot be deleted"]);
    w.git(&["switch", "-qc", "side", "main~1"]);
    w.commit("b", "b");
    w.git(&["switch", "-q", "main"]);
    w.git(&["merge", "-q", "--no-edit", "side"]);
    let (code, text) = w.try_git(&["push", "origin", "main:release/1"]);
    assert_ne!(code, 0);
    has(&text, &["linear history", "is a merge"]);

    // Other branches and new ones are free.
    w.git(&["push", "-q", "origin", "side", "main:release/2"]);
    w.git(&["push", "-q", "-f", "origin", "main~1:side"]);
    w.git(&["push", "-q", "origin", ":side"]);
}

#[test]
fn l6_setup_adds_the_hook_only_when_a_setting_asks_for_it() {
    let setup = ["setup", "--agent", "claude"];
    let hook = "work/.git/hooks/pre-push";
    let w = World::new("", "* @bob\n");
    fs::remove_file(w.at(hook)).unwrap();
    assert_eq!(w.cz(&setup).0, 0);
    assert!(!w.at(hook).exists());
    assert_eq!(w.cz(&["doctor"]).0, 0);

    for config in [
        "[protect.main]\npull_request = true\n",
        "[rules]\ncode-owner = 'block'\n",
    ] {
        let w = World::new(config, "* @bob\n");
        fs::remove_file(w.at(hook)).unwrap();
        w.commit("a", "a");
        has(&w.cz(&["doctor"]).1, &["git pre-push hook is missing"]);
        assert_eq!(w.cz(&setup).0, 0);
        assert_ne!(w.try_git(&["push", "origin", "main"]).0, 0, "{config}");
        assert!(!w.cz(&["doctor"]).1.contains("pre-push"));
        assert_eq!(w.cz(&["setup", "--undo"]).0, 0);
        assert!(!w.at(hook).exists());
    }
}

#[test]
fn l6_the_line_for_someone_elses_hook_leaves_it_its_input() {
    let w = World::new("[protect.main]\npull_request = true\n", "");
    let hook = w.at("work/.git/hooks/pre-push");
    fs::write(&hook, "#!/bin/sh\ncat > seen\n").unwrap();
    let (code, text) = w.cz(&["setup", "--agent", "claude"]);
    assert_eq!(code, 1);
    let line = text.lines().find_map(|l| l.split_once("setup again: "));
    let line = line.unwrap_or_else(|| panic!("no line in {text}")).1;
    fs::write(&hook, format!("#!/bin/sh\n{line}\ncat > seen\n")).unwrap();
    assert_eq!(w.cz(&["setup", "--agent", "claude"]).0, 0);
    w.commit("a", "a");
    w.git(&["push", "-q", "origin", "main:feat/x"]);
    let seen = fs::read_to_string(w.at("work/seen")).unwrap();
    assert!(seen.contains("refs/heads/feat/x"), "{seen}");
    fs::remove_file(w.at("work/seen")).unwrap();
    assert_ne!(w.try_git(&["push", "origin", "main"]).0, 0);
    assert!(!w.at("work/seen").exists());
}

#[test]
fn l3_the_users_own_file_cannot_be_loosened_by_a_repo() {
    let w = World::new("[protect.main]\npull_request = false\n", "");
    w.commit("a", "a");
    fs::create_dir_all(w.at("home/.config/cz-rs")).unwrap();
    let own = "[rules]\ncode-owner = 'block'\n[protect.main]\npull_request = true\n";
    fs::write(w.at("home/.config/cz-rs/config.toml"), own).unwrap();
    let (code, text) = w.try_git(&["push", "origin", "main"]);
    assert_ne!(code, 0);
    has(&text, &["only through a pull request"]);
    // The user's own wishes are not sent to the server.
    let (_, text) = w.cz(&["protect"]);
    has(&text, &["+ no force push"]);
    assert!(!text.contains("pull request required"), "{text}");
}

#[test]
fn l4_the_guard_refuses_the_same_pushes_from_an_agent() {
    let w = World::new("[protect.main]\npull_request = true\n", "");
    w.commit("a", "a");
    for command in [
        "git push",
        "git push origin main",
        "git push origin HEAD",
        "git push -u origin HEAD:main",
        "git push --all",
        "cz-rs push origin feat/x main",
        "git push origin --delete main",
        "git push origin :main",
        "git -C . push origin HEAD:refs/heads/main",
    ] {
        w.git(&["branch", "-f", "feat/x"]);
        let (decision, reason) = w.agent(command);
        assert_eq!(decision, "deny", "{command}: {reason}");
        assert!(reason.contains("main") && reason.len() <= 200, "{reason}");
    }
    for command in [
        "git push origin feat/x",
        "git push origin HEAD:feat/y",
        "git push origin --tags v1",
        "git switch -c z && git push",
        "cd ../other && git push origin main",
    ] {
        assert_eq!(w.agent(command).0, "ask", "{command}");
    }
    assert_eq!(w.agent("git push --dry-run origin main").0, "");
    w.git(&["switch", "-q", "feat/x"]);
    assert_eq!(w.agent("git push -u origin feat/x").0, "ask");
}

#[test]
fn c1_a_direct_push_of_files_of_others_is_refused() {
    let w = World::new(
        "[rules]\ncode-owner = 'block'\n",
        "* @bob\n/mine @ann\n/mail Ann@Example.com\n/team @acme/core\n/free\n",
    );
    for name in ["mine", "mail", "free"] {
        w.commit(name, name);
    }
    w.git(&["push", "-q", "origin", "main"]);

    w.commit("other", "other");
    let (code, text) = w.try_git(&["push", "origin", "main"]);
    assert_ne!(code, 0);
    has(
        &text,
        &["error: other belongs to @bob. Run: git switch -c <name>, then: cz-rs pr"],
    );
    assert_eq!(w.agent("git push origin main").0, "deny");
    // On its way to a pull request it is fine.
    w.git(&["push", "-q", "origin", "main:feat/x"]);

    // A push cannot hand itself the files.
    w.commit(".github/CODEOWNERS", "* @ann\n");
    assert_ne!(w.try_git(&["push", "origin", "main"]).0, 0);
}

#[test]
fn c2_membership_that_cannot_be_read_is_said_and_never_assumed() {
    let w = World::new("[rules]\ncode-owner = 'block'\n", "* @acme/core\n");
    w.commit("a", "a");
    let (code, text) = w.try_git(&["push", "origin", "main"]);
    assert_ne!(code, 0);
    has(
        &text,
        &["a belongs to @acme/core (nobody confirms that you are in that team)"],
    );
    let member = "orgs/acme/teams/core/memberships/ann";
    w.answer(member, r#"{"state":"pending","role":"member"}"#);
    assert_ne!(w.try_git(&["push", "origin", "main"]).0, 0);

    // The reason belongs to the file that is named, not to one that was fine.
    fs::remove_file(w.at("gh").join(member.replace('/', "_"))).unwrap();
    w.commit(".github/CODEOWNERS", "/a @acme/core @ann\n/b @bob\n");
    w.git(&["push", "-q", "--no-verify", "origin", "main"]);
    w.commit("a", "again");
    w.commit("b", "b");
    let (code, text) = w.try_git(&["push", "origin", "main"]);
    assert_ne!(code, 0);
    has(&text, &["error: b belongs to @bob. Run"]);
    w.git(&["reset", "-q", "--hard", "HEAD~2"]);
    w.commit(".github/CODEOWNERS", "* @acme/core\n");
    w.git(&["push", "-q", "--no-verify", "origin", "main"]);
    w.commit("a", "more");

    fs::remove_file(w.at("gh/user")).unwrap();
    let (_, text) = w.try_git(&["push", "origin", "main"]);
    has(&text, &["you are unknown, run: cz-rs doctor"]);

    w.answer("user", "ann");
    w.answer(member, r#"{"state":"active","role":"member"}"#);
    w.git(&["push", "-q", "origin", "main"]);
}

#[test]
fn c3_warn_tells_the_person_who_decides() {
    let w = World::new("[rules]\ncode-owner = 'warn'\n", "* @bob\n");
    w.commit("a", "a");
    let (decision, reason) = w.agent("git push origin main");
    assert_eq!(decision, "ask");
    has(&reason, &["pushes to a remote", "a belongs to @bob"]);
    // Without a known default branch there is nothing to compare with, and it says so.
    w.git(&["remote", "set-head", "origin", "--delete"]);
    let text = w.git(&["push", "origin", "main"]);
    has(
        &text,
        &[
            "warning: a belongs to @bob",
            "git remote set-head origin --auto",
        ],
    );
}

#[test]
fn r1_compare_shows_differences_and_changes_nothing() {
    let w = World::new(
        "[protect.main]\nreviews = 1\nchecks = ['ci']\nmerge = ['squash']\n",
        "",
    );
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 3, "{text}");
    has(&text, &[
        "main:\n  + no force push\n  + no deletion\n  + pull request required\n  + reviews 0 -> 1\n  + check \"ci\"\n  + no merge by merge or rebase",
        "cz-rs protect --apply",
    ]);
    assert!(!w.wrote() && !text.contains("warning"), "{text}");
}

#[test]
fn r2_rules_from_others_count_and_stay() {
    let w = World::new("[protect.main]\nreviews = 1\n", "");
    w.ruleset("org rules", "Organization", r#""rules":[{"type":"deletion"},{"type":"non_fast_forward"},{"type":"required_linear_history"},{"type":"pull_request","parameters":{"required_approving_review_count":2,"dismiss_stale_reviews_on_push":false,"required_reviewers":[],"require_code_owner_review":false,"require_last_push_approval":false,"required_review_thread_resolution":false,"allowed_merge_methods":["merge","squash","rebase"]}}]"#);
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        &[
            "ok acme/app has the rules",
            "stricter on the server, which stays: linear history, reviews 1 -> 2",
            "\"org rules\" of acme",
        ],
    );
    assert_eq!(w.cz(&["protect", "--apply"]).0, 0);
    assert!(!w.wrote());

    w.answer(
        "repos/acme/app/branches/main",
        r#"{"protection":{"enabled":true}}"#,
    );
    has(&w.cz(&["protect"]).1, &["classic branch protection"]);
}

#[test]
fn r3_apply_needs_a_person_and_reads_back() {
    let w = World::new(
        "[protect.main]\npull_request = true\nchecks = ['ci']\n[protect.\"release/*\"]\n",
        "",
    );
    // Turning approval off does not cover the server's safety settings.
    fs::create_dir_all(w.at("home/.config/cz-rs")).unwrap();
    fs::write(
        w.at("home/.config/cz-rs/config.toml"),
        "[rules]\napproval = 'off'\n",
    )
    .unwrap();
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 5, "{text}");
    assert!(!w.wrote());
    let seen = w.approve();
    has(
        &seen,
        &[
            "change the branch rules of acme/app on GitHub",
            "+ check \"ci\"",
            "release/*:",
        ],
    );
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        &["ok acme/app now has these rules", "+ pull request required"],
    );
    let body = w.body();
    assert_eq!(body["enforcement"], "active");
    let include = &body["conditions"]["ref_name"]["include"];
    assert_eq!(include[0], "refs/heads/release/*");
    assert!(body.get("bypass_actors").is_none());
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        &["ok acme/app has the rules from cz-rs.toml for main, release/*"],
    );
}

const OURS: &str = r#""bypass_actors":[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"pull_request"}],"rules":[{"type":"deletion"},{"type":"non_fast_forward"},{"type":"required_signatures"},{"type":"required_linear_history"},{"type":"pull_request","parameters":{"required_approving_review_count":2,"dismiss_stale_reviews_on_push":true,"required_reviewers":[],"require_code_owner_review":false,"require_last_push_approval":true,"required_review_thread_resolution":false,"allowed_merge_methods":["merge","squash","rebase"]}},{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true,"do_not_enforce_on_create":false,"required_status_checks":[{"context":"ci","integration_id":15368}]}}]"#;

#[test]
fn r4_weaker_is_said_plainly_and_the_rest_is_kept() {
    let w = World::new("[protect.main]\nreviews = 1\nchecks = ['ci', 'lint']\n", "");
    w.ruleset("cz-rs: main", "Repository", OURS);
    let (code, _) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 5);
    let seen = w.approve();
    has(
        &seen,
        &["+ check \"lint\"", "weaker, removes: reviews 2 -> 1"],
    );
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 0, "{text}");
    has(&text, &["linear history", "bypass list"]);

    let body = w.body();
    assert_eq!(body["bypass_actors"][0]["actor_id"], 5);
    let rule = |kind: &str| {
        let all = body["rules"].as_array().unwrap();
        let found = all.iter().find(|r| r["type"] == kind);
        found.unwrap_or_else(|| panic!("lost {kind}"))["parameters"].clone()
    };
    rule("required_signatures");
    rule("required_linear_history");
    let pr = rule("pull_request");
    assert_eq!(pr["required_approving_review_count"], 1);
    assert_eq!(pr["dismiss_stale_reviews_on_push"], true);
    assert_eq!(pr["require_last_push_approval"], true);
    let checks = rule("required_status_checks");
    assert_eq!(checks["strict_required_status_checks_policy"], true);
    let list = serde_json::json!([{"context": "ci", "integration_id": 15368}, {"context": "lint"}]);
    assert_eq!(checks["required_status_checks"], list);
}

#[test]
fn r4_a_group_the_file_no_longer_names_is_left_alone() {
    let w = World::new("[protect.dev]\n", "");
    w.ruleset("cz-rs: main", "Repository", OURS);
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 3);
    has(&text, &["still protects main", "dev:\n  + no force push"]);
}

#[test]
fn r4_our_group_is_not_changed_while_it_covers_another_branch() {
    let w = World::new("[protect.main]\nreviews = 1\n", "");
    w.ruleset("cz-rs: main", "Repository", OURS);
    let path = "repos/acme/app/rulesets/7";
    let text = fs::read_to_string(w.at("gh").join(path.replace('/', "_"))).unwrap();
    let main = "\"refs/heads/main\"";
    w.answer(
        path,
        &text.replace(main, &format!("{main},\"refs/heads/release\"")),
    );
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 3, "{text}");
    has(&text, &["\"cz-rs: main\" also covers release"]);
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        &["\"cz-rs: main\" also covers release", "Nothing was changed"],
    );
    assert!(!w.wrote());
}

#[test]
fn r4_a_rule_without_settings_is_sent_without_any() {
    let w = World::new("[protect.main]\nlinear = true\n", "");
    w.cz(&["protect", "--apply"]);
    w.approve();
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 0, "{text}");
    let body = w.body();
    let sent = |kind: &str| {
        let rules = body["rules"].as_array().unwrap();
        rules.iter().find(|r| r["type"] == kind).unwrap().clone()
    };
    for kind in ["deletion", "non_fast_forward", "required_linear_history"] {
        assert_eq!(sent(kind), serde_json::json!({ "type": kind }));
    }
}

#[test]
fn r5_a_change_that_does_not_show_is_an_error() {
    let w = World::new("[protect.main]\n", "");
    w.answer("deaf", "");
    w.cz(&["protect", "--apply"]);
    w.approve();
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 1);
    has(
        &text,
        &[
            "accepted the change but does not show it",
            "+ no force push",
        ],
    );
}

#[test]
fn r6_rules_that_would_lock_everybody_out_are_named_first() {
    let w = World::new(
        "[protect.main]\nreviews = 1\ncode_owners = true\nchecks = ['build']\nmerge = ['rebase']\n",
        "* @ann\n",
    );
    w.people(&["ann"]);
    w.answer("repos/acme/app", r#"{"default_branch":"main","allow_merge_commit":true,"allow_squash_merge":true,"allow_rebase_merge":false,"permissions":{"admin":true}}"#);
    let parts = [
        "LOCKOUT: only one person can write",
        "LOCKOUT: some files have you as their only owner",
        "LOCKOUT: \"build\" did not run on the latest commit of main",
        "Seen there: \"ci\"",
        "no merge method is left",
    ];
    has(&w.cz(&["protect"]).1, &parts);
    assert_eq!(w.cz(&["protect", "--apply"]).0, 5);
    // The person reads them before saying yes.
    has(&w.approve(), &parts[..1]);
    assert!(!w.wrote());

    let w = World::new("[protect.main]\nreviews = 3\ncode_owners = true\n", "");
    has(
        &w.cz(&["protect"]).1,
        &["LOCKOUT: 3 people", "no CODEOWNERS file is committed"],
    );
}

#[test]
fn r7_what_the_server_does_not_offer_is_explained() {
    let w = World::new("[protect.main]\n", "");
    w.answer(
        "refuse",
        "gh: Resource not accessible by personal access token (HTTP 403)",
    );
    w.cz(&["protect", "--apply"]);
    w.approve();
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 1);
    has(
        &text,
        &[
            "write access to Administration",
            "Nothing was changed before that",
        ],
    );

    w.answer(
        "repos/acme/app",
        r#"{"default_branch":"main","permissions":{"admin":false,"push":true}}"#,
    );
    let (code, text) = w.cz(&["protect", "--apply"]);
    assert_eq!(code, 1);
    has(&text, &["only an admin of acme/app"]);

    let gh = "#!/bin/sh\ncase \"$2\" in\n*/rulesets*) echo 'gh: Upgrade to GitHub Pro or make this repository public to enable this feature. (HTTP 403)' >&2; exit 1;;\nview) echo '{\"nameWithOwner\":\"acme/app\",\"defaultBranchRef\":{\"name\":\"main\"}}';;\n*) echo '{}';;\nesac\n";
    fs::write(w.at("bin/gh"), gh).unwrap();
    let (code, text) = w.cz(&["protect"]);
    assert_eq!(code, 1);
    has(
        &text,
        &[
            "no branch rules for acme/app on this plan",
            "local checks still apply",
        ],
    );
}

#[test]
fn l5_pr_and_ship_follow_the_file_too() {
    let w = World::new(
        "[protect.main]\nmerge = ['squash']\n[protect.dev]\npull_request = true\n",
        "",
    );
    w.answer("list", "[]");
    w.git(&["switch", "-qc", "dev"]);
    w.git(&["push", "-q", "origin", "dev"]);
    w.commit("a", "a");
    fs::remove_file(w.at("work/.git/hooks/pre-push")).unwrap();
    let (code, text) = w.cz(&["pr", "--why", "x", "--tested", "y"]);
    assert_eq!(code, 1);
    has(&text, &["dev changes only through a pull request"]);
    w.git(&["switch", "-qc", "feat/x"]);
    let ship = ["ship", "--why", "x", "--tested", "y", "--merge", "rebase"];
    let (code, text) = w.cz(&ship);
    assert_eq!(code, 1);
    has(&text, &["main is not merged by rebase. Allowed: squash"]);
}
