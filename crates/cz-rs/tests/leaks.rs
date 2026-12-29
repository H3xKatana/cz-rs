//! Secret scanning, with the built binary. Requirements are in `docs/specs/SPEC-leaks.md`.
mod common;

use cz_core::{commit, scan};
use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

struct Repo(TempDir);

const FIX: [&str; 5] = ["commit", "--type", "fix", "--subject", "correct the parser"];
const BODY: &str = "a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN1q";

/// Joined at run time, so this file holds nothing a scanner would report.
fn token() -> String {
    ["gh", "p_", BODY].concat()
}

fn marked() -> String {
    format!("k = \"{}\" # {}\n", token(), ["cz:", "allow"].concat())
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

impl Repo {
    fn new() -> Self {
        let r = Repo(TempDir::new().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.name", "T"]);
        r.git(&["config", "user.email", "t@example.com"]);
        r.commit("base", "base\n");
        r
    }
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let fake = self.0.path().join(".git/bin");
        let path = std::env::var("PATH").unwrap();
        let path = format!("{}:{}:{path}", fake.display(), bin.display());
        let mut c = Command::new(program);
        c.args(args)
            .current_dir(self.0.path())
            .env("PATH", path)
            .env("HOME", self.0.path().join(".git/no-home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null());
        c
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.command("cz-rs", args).output().unwrap()
    }
    fn git(&self, args: &[&str]) -> Output {
        self.command("git", args).output().unwrap()
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn add(&self, name: &str, text: &str) {
        self.write(name, text);
        self.git(&["add", "-f", "--", name]);
    }
    /// Past every check, and returns the commit.
    fn commit(&self, name: &str, text: &str) -> String {
        self.add(name, text);
        self.git(&["commit", "-qnm", "chore: add"]);
        out(&self.git(&["rev-parse", "HEAD"]))
    }
    fn user_config(&self, text: &str) {
        self.write(".git/no-home/.config/cz-rs/config.toml", text);
    }
    /// Puts a `gitleaks` on the path that prints this report.
    #[cfg(unix)]
    fn fake_gitleaks(&self, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.write(".git/bin/gitleaks", &format!("#!/bin/sh\n{script}\n"));
        let path = self.0.path().join(".git/bin/gitleaks");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[track_caller]
    fn passes(&self, args: &[&str]) -> String {
        let o = self.cz(args);
        assert!(o.status.success(), "{args:?}: {}", err(&o));
        format!("{}\n{}", out(&o), err(&o))
    }
    #[track_caller]
    fn fails(&self, args: &[&str], code: i32, why: &str) -> String {
        let o = self.cz(args);
        let text = err(&o);
        assert_eq!(o.status.code(), Some(code), "{args:?}: {text}");
        assert!(text.contains(why), "{args:?} lacks {why}: {text}");
        text
    }
    #[cfg(unix)]
    fn approve(&self, key: &str) -> String {
        let command = |program: &str, args: &[&str]| {
            let mut c = self.command(program, args);
            c.stderr(Stdio::inherit());
            c
        };
        common::answer(command, &["approve"], "Allow this once?", key)
    }
}

#[test]
fn l1_reads_files_ranges_and_the_whole_history() {
    let r = Repo::new();
    let start = r.commit("notes", "one\n");
    let bad = r.commit("a.txt", &format!("one\n{}\n", token()));
    r.commit("a.txt", "clean\n");
    r.passes(&["scan"]);
    let place = format!("{}:a.txt:2: GitHub token", &bad[..12]);
    r.fails(&["scan", "--history"], 1, &place);
    r.fails(&["scan", &format!("{start}..HEAD")], 1, &place);
    r.passes(&["scan", &format!("{bad}..HEAD")]);
    // New files count, ignored ones do not.
    r.write(".gitignore", "skip\n");
    r.write("skip", &token());
    r.passes(&["scan"]);
    r.write("image", &format!("\0{}", token()));
    r.fails(&["scan"], 1, "image:1: GitHub token");
    r.write("new.txt", &token());
    r.fails(&["scan"], 1, "new.txt:1: GitHub token");
}

#[test]
fn l1_a_scan_that_could_not_run_is_not_clean() {
    let r = Repo::new();
    r.fails(&["scan", "no-such-branch"], 1, "error: ");
    r.fails(&["scan", "--", "--output=x"], 1, "is not a range");
    r.user_config("[rules]\nsecret = \"off\"");
    r.fails(&["scan"], 1, "the rule `secret` is off");
}

#[test]
fn l1_reads_what_a_merge_adds_by_itself() {
    let r = Repo::new();
    r.git(&["switch", "-qc", "side"]);
    r.commit("b", "b\nmore\n");
    r.git(&["switch", "-q", "main"]);
    r.commit("c", "c\n");
    r.git(&["merge", "-q", "--no-commit", "--no-ff", "side"]);
    r.add("b", &format!("b\nmore\n{}\n", token()));
    r.add("new", &format!("x\n{}\n", token()));
    r.add("data", "\0\0\n");
    r.add("prod.pem", "x\n");
    r.git(&["commit", "-qnm", "chore: merge"]);
    let merge = out(&r.git(&["rev-parse", "--short=12", "HEAD"]));
    let shown = r.fails(&["scan", "--history"], 1, "b:3: GitHub token");
    assert!(
        shown.contains(&format!("{merge}:new:2: GitHub token")),
        "{shown}"
    );
    assert_eq!(shown.matches("GitHub token").count(), 2, "{shown}");
    // Git shows no lines of binary data here, so its name is all there is.
    let json = out(&r.cz(&["scan", "--history", "--json"]));
    assert!(json.contains(&format!("\"{merge}:data\"")), "{json}");
    // A push reads the same commits, and the names of the files in them.
    let config = cz_core::config::from_layers(&[]).unwrap();
    let found = scan::unpushed(&cz_core::Repo::at(r.0.path()), &config).unwrap();
    for text in ["b:3: GitHub token", "prod.pem: ", "binary, not scanned: "] {
        assert!(
            found.iter().any(|f| f.text.starts_with(text)),
            "{text} {found:?}"
        );
    }
}

#[test]
fn l1_reads_every_path_that_the_commit_takes() {
    for args in [
        &["a*"][..],
        &[":/a"],
        &["--", "a*"],
        &["--author", "T <t@example.com>", "a*"],
        &["--auth", "a.txt", "a*"],
        &["--pathspec-from-file=list"],
        &["--pathspec-from-file", "list"],
    ] {
        let r = Repo::new();
        r.commit("a", "1\n");
        r.write("a", &token());
        r.write("list", "a\n");
        let args = [&FIX[..], &["--"], args].concat();
        r.fails(&args, 1, "a:1: GitHub token");
    }
    // The value of an option is not a path.
    let r = Repo::new();
    r.commit("a", "1\n");
    r.write("a", &token());
    r.add("b", "1\n");
    let date = ["--", "--date", "2026-01-01T00:00:00", "--trailer", "a: a"];
    r.passes(&[&FIX[..], &date].concat());
}

#[test]
fn l2_says_when_a_secret_was_pushed() {
    let r = Repo::new();
    let remote = TempDir::new().unwrap();
    let url = remote.path().display().to_string();
    r.git(&["init", "-q", "--bare", &url]);
    r.git(&["remote", "add", "origin", &url]);
    r.commit("a", &token());
    let text = r.fails(
        &["scan", "--history"],
        1,
        "No remote here has these commits",
    );
    assert!(!text.contains("already pushed"), "{text}");
    r.git(&["push", "-q", "origin", "main"]);
    let text = r.fails(&["scan", "--history"], 1, "1 already pushed: replace");
    assert!(text.contains("GitHub token, already pushed"), "{text}");
}

#[test]
fn l2_a_blocked_commit_says_what_to_do() {
    let r = Repo::new();
    r.add("a", &token());
    r.fails(&FIX, 1, "take the secret out of the file");
}

#[test]
fn l3_json_names_the_place_and_never_the_value() {
    let r = Repo::new();
    let bad = r.commit("a", &token());
    let o = r.cz(&["scan", "--history", "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let text = out(&o);
    assert!(!text.contains(BODY), "{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let leak = &json["findings"][0];
    assert_eq!(leak["path"], "a");
    assert_eq!(leak["line"], 1);
    assert_eq!(leak["kind"], "GitHub token");
    assert_eq!(leak["commit"], bad.as_str());
    assert_eq!(leak["pushed"], false);
    assert_eq!(leak.get("accepted"), None);
}

#[test]
fn l4_reads_what_git_calls_binary() {
    let (line, name) = (format!("k = \"{}\"\n", token()), "é = 1\n");
    let utf16 = |to: fn(u16) -> [u8; 2]| -> Vec<u8> {
        let text = format!("\u{feff}{name}{line}");
        text.encode_utf16().flat_map(to).collect()
    };
    let nul = [b"\0\x01\0\0\n", line.as_bytes()].concat();
    let inside = [b"\0\x01\0", line.trim().as_bytes(), b"\0\n"].concat();
    for (attributes, bytes, at) in [
        ("*.json -diff\n", line.clone().into_bytes(), 1),
        ("*.json binary\n", line.clone().into_bytes(), 1),
        ("", utf16(u16::to_le_bytes), 2),
        ("", utf16(u16::to_be_bytes), 2),
        ("", nul, 2),
        ("", inside, 1),
    ] {
        let r = Repo::new();
        r.commit(".gitattributes", attributes);
        fs::write(r.0.path().join("c.json"), &bytes).unwrap();
        r.git(&["add", "c.json"]);
        let why = format!("c.json:{at}: GitHub token");
        r.fails(&["check"], 1, &why);
        r.fails(&["scan"], 1, &why);
        r.git(&["commit", "-qnm", "chore: add"]);
        r.fails(&["scan", "--history"], 1, &why);
    }
}

#[test]
fn l4_binary_data_is_no_password() {
    let r = Repo::new();
    let text = format!("\0password = \"{BODY}\" jane@acme.io\0\n");
    r.add("lib.so", &text);
    let shown = r.passes(&["check"]);
    assert!(!shown.contains("lib.so:"), "{shown}");
}

#[test]
fn l4_finds_a_secret_deep_in_a_long_line() {
    let r = Repo::new();
    // Around the cut between two parts, where a token can be split.
    for before in [100_000, 65_530, 65_500, 131_000] {
        let line = format!("{};f(\"{}\")", "x ".repeat(before / 2), token());
        r.add("a.js", &format!("one\n{line}\nlast\n"));
        r.fails(&["check"], 1, "a.js:2: GitHub token");
        r.fails(&["scan"], 1, "a.js:2: GitHub token");
    }
    r.add("a.js", &format!("{}\n{}\n", "x ".repeat(100_000), token()));
    r.fails(&["check"], 1, "a.js:2: GitHub token");
}

#[cfg(unix)]
#[test]
fn l5_only_a_person_accepts_a_marked_line() {
    let r = Repo::new();
    r.passes(&["setup", "--agent", "claude"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qnm", "chore: hooks"]);
    let head = r.git(&["rev-parse", "HEAD"]).stdout;
    r.add("a.py", &marked());
    r.fails(&FIX, 5, "cz-rs approve");
    let plain = ["commit", "-qm", "fix: correct the parser"];
    assert!(!r.git(&plain).status.success());
    assert_eq!(r.git(&["rev-parse", "HEAD"]).stdout, head);
    let shown = r.approve("n");
    assert!(shown.contains("a.py:1: GitHub token"), "{shown}");
    r.fails(&FIX, 5, "cz-rs approve");
    r.approve("y");
    // Another line than the person saw needs another answer.
    r.add("b.py", &marked());
    r.fails(&FIX, 5, "cz-rs approve");
    r.approve("y");
    let shown = r.passes(&FIX);
    assert!(shown.contains("a.py:1: GitHub token (accepted in the line)"));
    // Used up by the commit, and still visible afterwards.
    r.add("c.py", &marked());
    let o = r.git(&plain);
    assert!(err(&o).contains("cz-rs approve"), "{}", err(&o));
    r.approve("y");
    assert!(r.git(&plain).status.success());
    assert!(r.passes(&["scan"]).contains("accepted in the line: a.py:1"));
}

/// Another value than `marked`, in the same place and of the same kind.
fn swapped() -> String {
    marked().replace(BODY, &BODY.chars().rev().collect::<String>())
}

#[cfg(unix)]
#[test]
fn l5_a_yes_is_for_the_value_that_was_there() {
    let r = Repo::new();
    r.passes(&["setup", "--agent", "claude"]);
    r.add("a.py", "k = 1\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qnm", "chore: hooks"]);
    r.add("a.py", &marked());
    r.fails(&FIX, 5, "cz-rs approve");
    r.approve("y");
    r.add("a.py", &swapped());
    let plain = ["commit", "-qm", "fix: correct the parser"];
    let o = r.git(&plain);
    assert!(err(&o).contains("cz-rs approve"), "{}", err(&o));
    r.fails(&FIX, 5, "cz-rs approve");
    r.approve("y");
    r.passes(&FIX);

    // The same for a file that `-a` takes from the working tree. The hook sees it staged.
    let all = [&FIX[..], &["-a"]].concat();
    r.write("a.py", &marked());
    r.fails(&all, 5, "cz-rs approve");
    r.approve("y");
    r.write("a.py", &swapped().replace("k =", "key ="));
    let shown = r.fails(&all, 5, "cz-rs approve");
    assert!(!shown.contains(BODY), "{shown}");
    r.approve("y");
    r.passes(&all);
}

#[cfg(unix)]
#[test]
fn l5_a_yes_is_for_the_ignore_file_that_was_there() {
    for config in ["", "[scan]\ngitleaks = true\n"] {
        let r = Repo::new();
        r.user_config(config);
        r.fake_gitleaks("echo '[]'");
        r.add(".gitleaksignore", "a:github-pat:1\n");
        r.fails(&FIX, 5, "cz-rs approve");
        r.approve("y");
        r.add(".gitleaksignore", "b:github-pat:1\n");
        r.fails(&FIX, 5, "cz-rs approve");
        r.approve("y");
        r.passes(&FIX);
    }
}

#[test]
fn l5_nothing_changes_while_the_person_reads() {
    let r = Repo::new();
    r.add("a.py", &marked());
    let repo = cz_core::Repo::at(r.0.path());
    let config = cz_core::config::from_layers(&[]).unwrap();
    let message = commit::read(&repo, &config, "fix: correct the parser").unwrap();
    let answer = |swaps: bool| {
        let agrees = |_: &str| {
            if swaps {
                r.add("a.py", &swapped());
            }
            true
        };
        commit::commit(&repo, &config, &message, Vec::new(), Some(&agrees))
    };
    let why = answer(true)
        .err()
        .expect("the file has changed")
        .to_string();
    assert!(why.contains("changed while"), "{why}");
    assert!(answer(false).is_ok());
}

#[test]
fn l5_many_warnings_do_not_hide_a_mark() {
    let r = Repo::new();
    for n in 0..25 {
        r.add(&format!("a{n}"), "mail jane@acme.io\n");
    }
    r.add("b.py", &marked());
    r.fails(&FIX, 5, "cz-rs approve");
}

#[test]
fn l5_a_mark_needs_nobody_when_approval_is_off() {
    let r = Repo::new();
    r.user_config("[rules]\napproval = \"off\"");
    r.add("a.py", &marked());
    assert!(r.passes(&FIX).contains("accepted in the line"));
}

#[test]
fn l6_the_config_accepts_one_finding_in_one_commit() {
    let r = Repo::new();
    let bad = r.commit("a", &token());
    let place = format!("{}:a:1", &bad[..12]);
    r.commit("cz-rs.toml", &format!("[scan]\naccept = [\"{place}\"]\n"));
    let shown = r.passes(&["scan", "--history"]);
    assert!(shown.contains(&format!("accepted in the config: {place}")));
    r.commit("a", &format!("{0}\n{0}\n", token()));
    r.fails(&["scan", "--history"], 1, ":a:2: GitHub token");
    r.fails(&["scan"], 1, "a:1: GitHub token");
}

#[test]
fn l6_words_kinds_and_paths_of_the_config() {
    let r = Repo::new();
    r.commit("fixtures/a", &token());
    r.commit("b", &token());
    let mut stop = token().to_uppercase();
    stop.truncate(20);
    for config in [
        "allow_kinds = [\"GitHub token\"]".to_string(),
        "allow_kinds = [\"github-pat\"]".to_string(),
        format!("allow_words = [\"{stop}\"]"),
    ] {
        r.commit(
            "cz-rs.toml",
            &format!("[scan]\n{config}\nallow_paths = [\"fixtures/\"]\n"),
        );
        let shown = r.passes(&["scan"]);
        assert!(shown.contains("accepted in the config: b:1"), "{shown}");
        assert!(shown.contains("not scanned: fixtures/"), "{shown}");
    }
    r.commit("cz-rs.toml", "[scan]\nallow_kinds = [\"gitlab-pat\"]\n");
    r.fails(&["scan"], 1, "b:1");
    r.user_config("[scan]\nallow_words = [\"\"]");
    r.fails(&["scan"], 1, "allow_words needs 3 characters");
}

#[test]
fn l6_a_repo_does_not_loosen_what_the_user_set() {
    let list = |key: &str, entry: &str| format!("[scan]\n{key} = [\"{entry}\"]\n");
    let paths = list("allow_paths", "x.py");
    let (kinds, words) = (
        list("allow_kinds", "GitHub token"),
        list("allow_words", &BODY[..6]),
    );
    let off = "[rules]\nsecret = \"off\"\n".to_string();
    let strict = "mode = \"strict\"\n".to_string();
    let found = "x.py:1: GitHub token";
    for (user, repo) in [
        ("[rules]\nsecret = \"block\"\n".into(), &off),
        (list("allow_paths", "mine/"), &paths),
        (list("allow_kinds", "npm token"), &kinds),
        (list("allow_words", "sample"), &words),
        (strict.clone(), &off),
        (strict.clone(), &paths),
        (strict.clone(), &kinds),
        (strict.clone(), &words),
    ] {
        let r = Repo::new();
        r.commit("cz-rs.toml", repo);
        r.add("x.py", &token());
        // What the user did not decide, the repo decides.
        r.passes(&["check"]);
        r.user_config(&user);
        r.fails(&["check"], 1, found);
    }
    // The same through the files of gitleaks, and in a fork, which is strict too.
    let r = Repo::new();
    r.commit(".gitleaksignore", "x.py:github-pat:1\n");
    r.add("x.py", &token());
    r.passes(&["check"]);
    r.git(&["remote", "add", "upstream", "https://github.com/a/b"]);
    r.fails(&["check"], 1, found);
    // More care than the user asks for is fine.
    let r = Repo::new();
    r.user_config("[rules]\nsecret = \"warn\"\n");
    r.commit("cz-rs.toml", "[rules]\nsecret = \"block\"\n");
    r.add("x.py", &token());
    r.fails(&["check"], 1, found);
}

#[test]
fn l6_says_which_changes_the_config_skips() {
    let r = Repo::new();
    r.commit("cz-rs.toml", "[scan]\nallow_paths = [\"keys/\"]\n");
    for n in 0..7 {
        r.add(&format!("keys/{n}"), &token());
    }
    let why = "not scanned, because the config allows it: keys/0, keys/1, keys/2, keys/3, keys/4 and 2 more";
    assert!(r.passes(&["check"]).contains(why));
    assert!(r.passes(&FIX).contains(why));
}

#[test]
fn l7_your_own_token_formats() {
    let r = Repo::new();
    let own = |length: usize| format!("k = {}{}\n", "acme_", &BODY[..length]);
    r.user_config("[scan.tokens]\n\"acme_\" = { name = \"Acme key\", length = 20 }");
    r.add("a", &own(19));
    r.passes(&["check"]);
    r.add("a", &own(20));
    r.fails(&["check"], 1, "a:1: Acme key");
    // A repo adds formats and cannot weaken the user's.
    let repo = "\"acme_\" = { name = \"x\", length = 99 }\n\"corp_\" = { name = \"Corp key\", length = 20 }";
    r.commit("cz-rs.toml", &format!("[scan.tokens]\n{repo}\n"));
    r.fails(&["scan"], 1, "a:1: Acme key");
    r.write("b", &format!("corp_{BODY}"));
    r.fails(&["scan"], 1, "b:1: Corp key");
    r.user_config("[scan.tokens]\n\"a\" = { name = \"x\", length = 20 }");
    r.fails(&["scan"], 1, "needs a prefix of 3 characters");
}

#[test]
fn l8_keeps_what_the_repo_decided_for_gitleaks() {
    let r = Repo::new();
    let bad = r.commit("old", &token());
    r.commit("moved", &format!("one\n{}\n", token()));
    r.commit("testdata/a", &token());
    r.commit("words", &format!("password = \"{}acmedemo\"", &BODY[..20]));
    r.commit("off", &["glp", "at-", &BODY[..20]].concat());
    r.fails(&["scan"], 1, "testdata/a:1");
    r.commit(
        ".gitleaks.toml",
        "[extend]\nuseDefault = true\ndisabledRules = [\"gitlab-pat\"]\n[allowlist]\npaths = ['''(^|/)testdata/''']\nstopwords = [\"ACMEdemo\"]\n",
    );
    let ignore = "# a comment\nmoved:github-pat:2\n";
    r.commit(
        ".gitleaksignore",
        &format!("{ignore}{bad}:old:github-pat:1\n"),
    );
    // The entry for one commit does not cover the file as it is now, as in gitleaks.
    let text = r.fails(&["scan"], 1, "old:1: GitHub token");
    assert!(
        !text.contains("moved") && !text.contains("testdata"),
        "{text}"
    );
    assert!(!text.contains("words") && !text.contains("off:"), "{text}");
    r.git(&["rm", "-q", "old"]);
    r.git(&["commit", "-qnm", "chore: remove"]);
    let shown = r.passes(&["scan", "--history"]);
    assert!(
        shown.contains(":old:1") && shown.contains("accepted for gitleaks"),
        "{shown}"
    );
    // Another known format on an accepted line is another secret.
    let other = ["sk-", "ant-", BODY, BODY].concat();
    r.write("moved", &format!("one\n{other}\n"));
    r.fails(&["scan"], 1, "moved:2: Anthropic key");
}

#[test]
fn l8_names_what_it_does_not_apply() {
    let r = Repo::new();
    let rules = "[[rules]]\nid = \"acme-key\"\nregex = '''acme-\\d+'''\n[[allowlists]]\npaths = ['''a|b''']\nregexes = ['''x+''']\n";
    r.commit(".gitleaks.toml", rules);
    r.add("a", "text\n");
    let shown = r.passes(&["check"]);
    let note = "not applied from .gitleaks.toml: path 'a|b', regex 'x+', the rules acme-key.";
    assert!(
        shown.contains(note) && shown.contains("gitleaks = true"),
        "{shown}"
    );
    // Nobody can fix it in this commit, so strict mode does not stop for it.
    r.user_config("mode = \"strict\"");
    r.passes(&["check"]);
    r.commit(".gitleaks.toml", "[[rules");
    r.fails(&["check"], 1, ".gitleaks.toml");
}

#[test]
fn l8_new_exceptions_for_gitleaks_need_a_person() {
    let r = Repo::new();
    for name in [".gitleaksignore", ".gitleaks.toml"] {
        r.add(name, "\n");
        r.fails(&FIX, 5, "cz-rs approve");
        // An edit that is not committed accepts nothing yet.
        r.add(name, "");
        r.commit(name, "");
    }
    let mark = ["gitleaks:", "allow"].concat();
    r.add("a", &format!("acme-1234 # {mark}\n"));
    r.fails(&FIX, 5, "cz-rs approve");
    r.git(&["rm", "-qf", "--cached", "a"]);
    r.add("b", &format!("{} # {mark}\n", token()));
    r.fails(&FIX, 5, "cz-rs approve");
}

#[test]
fn l8_an_ignore_line_counts_only_after_its_commit() {
    let r = Repo::new();
    r.commit(".gitleaksignore", "# none\n");
    r.add("a", &token());
    r.write(".gitleaksignore", "a:github-pat:1\n");
    r.fails(&["check"], 1, "a:1: GitHub token");
    r.git(&["add", "."]);
    r.fails(&["check"], 1, "a:1: GitHub token");
}

#[cfg(unix)]
#[test]
fn l9_runs_gitleaks_for_its_own_rules_without_reporting_twice() {
    let r = Repo::new();
    r.commit(
        ".gitleaks.toml",
        "[[rules]]\nid = \"acme-key\"\nregex = '''acme-\\d+'''\n",
    );
    r.add("a", &format!("{}\nacme-1234\n", token()));
    let config = "[scan]\ngitleaks = true";
    r.user_config(config);
    // It may be installed where the tests run, so the first case uses a path without it.
    let report = r#"[{"File":"a","StartLine":1,"RuleID":"github-pat","Commit":""},{"File":"a","StartLine":2,"RuleID":"acme-key","Commit":""}]"#;
    r.fake_gitleaks(&format!("echo \"$@\" >> .git/calls\necho '{report}'"));
    let text = r.fails(&["check"], 1, "a:2: acme-key (gitleaks)");
    assert_eq!(text.matches("a:1").count(), 1, "{text}");
    assert!(!text.contains("not applied"), "{text}");
    let calls = fs::read_to_string(r.0.path().join(".git/calls")).unwrap();
    assert!(
        calls.starts_with("git --staged") && calls.contains("--redact"),
        "{calls}"
    );
    // A repo cannot switch it off for the user.
    r.commit("cz-rs.toml", "[scan]\ngitleaks = false\n");
    r.fails(&["scan"], 1, "a:2: acme-key (gitleaks)");
    r.fake_gitleaks("echo 'FTL bad rule' >&2; exit 1");
    r.fails(&["check"], 1, "gitleaks failed: FTL bad rule");
    let left = fs::read_dir(r.0.path().join(".git")).unwrap();
    let left = left.filter_map(|f| f.ok()).map(|f| f.file_name());
    assert!(!left
        .into_iter()
        .any(|f| f.to_string_lossy().starts_with("CZ_GITLEAKS")));
}

#[test]
fn l10_repeated_input_stays_cheap() {
    let r = Repo::new();
    // Each start could read to the end of the line. That takes minutes if nothing stops it.
    let config = "[scan.tokens]\n\"acme_\" = { name = \"x\", length = 200 }";
    r.user_config(config);
    for part in [
        "SG.", "eyJ.", "acme_.", "ghp_ ", "token='a", "://a:b@", "'", "a -- ",
    ] {
        r.add("a.env", &part.repeat(4_000_000 / part.len()));
        let mut c = r.command("cz-rs", &["check"]);
        let start = std::time::Instant::now();
        c.output().unwrap();
        assert!(start.elapsed().as_secs() < 30, "{part}");
    }
}

#[test]
fn l11_a_secret_in_the_message_stops_the_commit() {
    let r = Repo::new();
    r.passes(&["setup", "--agent", "claude"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qnm", "chore: hooks"]);
    r.add("a", "1\n");
    let (subject, body) = (format!("use {}", token()), format!("Why:\n{}", token()));
    let whole = format!("fix: use {}", token());
    let trailer = format!("fix: use it\n\nwhy\n\nKey: {}", token());
    let first = "commit message:1: GitHub token";
    for (args, why) in [
        (&["--type", "fix", "--subject", &subject][..], first),
        (
            &["--type", "fix", "--subject", &subject, "--dry-run"],
            first,
        ),
        (&["-m", &whole], first),
        // Another mistake in the same line does not bring the text back.
        (&["-m", &whole.replace("fix", "Fixed")], first),
        (&["-m", &trailer], "commit message:5: GitHub token"),
        (
            &["--type", "fix", "--subject", "use it", "--body", &body],
            "commit message:4: GitHub token",
        ),
    ] {
        let o = r.cz(&[&["commit"], args].concat());
        let shown = out(&o) + &err(&o);
        assert_eq!(o.status.code(), Some(1), "{args:?} {shown}");
        assert!(shown.contains(why) && !shown.contains(BODY), "{shown}");
        assert!(shown.contains("out of the message"), "{shown}");
    }
    // Git alone, through the hook.
    let o = r.git(&["commit", "-qm", &whole]);
    let shown = out(&o) + &err(&o);
    assert!(!o.status.success() && shown.contains(first), "{shown}");
    assert!(!shown.contains(BODY), "{shown}");
    // The last attempt is kept, so only the subject has to be sent again.
    r.fails(&["commit", "-m", &whole], 1, first);
    r.passes(&["commit", "--retry", "--subject", "use the store"]);
    // A retry that cannot go on does not repeat the text either.
    r.add("a", "2\n");
    r.fails(&["commit", "-m", &whole.replace("fix", "Fixed")], 1, first);
    let shown = r.fails(&["commit", "--retry"], 1, first);
    r.git(&["commit", "-qnm", "chore: other"]);
    let shown = shown + &r.fails(&["commit", "--retry"], 1, first);
    assert!(!shown.contains(BODY), "{shown}");
}

#[test]
fn l11_the_message_follows_the_rules_for_files() {
    let r = Repo::new();
    r.user_config("[rules]\nsecret = \"warn\"\n");
    r.add("a", "1\n");
    let whole = format!("fix: use {}", token());
    let shown = r.passes(&["commit", "-m", &whole]);
    assert!(shown.contains("warning: commit message:1: GitHub token"));
    assert!(!shown.contains(BODY), "{shown}");
    // An address in a credit line belongs there.
    r.user_config("");
    r.add("a", "2\n");
    let people = "fix: ask first\n\nAsk jane@acme.io\n\nSigned-off-by: Jo <jo@acme.io>";
    let shown = r.passes(&["commit", "-m", people]);
    assert!(shown.contains("commit message:3: email address"), "{shown}");
    assert!(!shown.contains("commit message:5"), "{shown}");
}

#[cfg(unix)]
#[test]
fn l11_only_a_person_accepts_a_marked_line_of_a_message() {
    let r = Repo::new();
    r.passes(&["setup", "--agent", "claude"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qnm", "chore: hooks"]);
    r.add("a.py", "1\n");
    let text = |line: &str| format!("fix: explain the sample\n\n{line}");
    let (one, other) = (text(marked().trim()), text(swapped().trim()));
    r.fails(&["commit", "-m", &one], 5, "cz-rs approve");
    let shown = r.approve("y");
    assert!(shown.contains("commit message:3: GitHub token"), "{shown}");
    r.fails(&["commit", "-m", &other], 5, "cz-rs approve");
    r.approve("y");
    // A trailer that git adds is no other message.
    r.passes(&["commit", "-m", &other, "--", "--signoff"]);
    // A file and the message, each with a mark, through the hooks alone.
    r.add("a.py", &marked());
    let commit = ["commit", "-qm", &one];
    for _ in 0..2 {
        let o = r.git(&commit);
        assert!(err(&o).contains("cz-rs approve"), "{}", err(&o));
        r.approve("y");
    }
    let o = r.git(&commit);
    assert!(o.status.success(), "{}", err(&o));
}

#[test]
fn l11_scans_the_messages_of_past_commits() {
    let r = Repo::new();
    let start = out(&r.git(&["rev-parse", "HEAD"]));
    let text = format!(
        "chore: go\n\ncommit x\ndiff --git a b\n+++ c\n@@ -0,0 +1,9 @@\n{}",
        token()
    );
    // One commit only deletes, one changes nothing.
    r.git(&["rm", "-q", "base"]);
    r.git(&["commit", "-qnm", &text]);
    r.git(&[
        "commit",
        "-qn",
        "--allow-empty",
        "-m",
        &format!("chore: {}", token()),
    ]);
    let ids = out(&r.git(&["log", "--format=%H", "-2"]));
    let mut ids = ids.lines().map(|id| &id[..12]);
    let (empty, deletes) = (ids.next().unwrap(), ids.next().unwrap());
    let places = [
        format!("{empty}:commit message:1"),
        format!("{deletes}:commit message:7"),
    ];
    for args in [&["scan", "--history"][..], &["scan", &format!("{start}..")]] {
        let shown = r.fails(args, 1, &format!("{}: GitHub token", places[0]));
        assert!(shown.contains(&format!("{}: GitHub token", places[1])));
        assert_eq!(shown.matches("GitHub token").count(), 2, "{shown}");
    }
    let config = cz_core::config::from_layers(&[]).unwrap();
    let found = scan::unpushed(&cz_core::Repo::at(r.0.path()), &config).unwrap();
    let place = format!("{}: GitHub token", places[1]);
    assert!(found.iter().any(|f| f.text == place), "{found:?}");
    r.user_config(&format!(
        "[scan]\naccept = [\"{}\", \"{}\"]\n",
        places[0], places[1]
    ));
    assert!(r
        .passes(&["scan", "--history"])
        .contains("accepted in the config"));
}
