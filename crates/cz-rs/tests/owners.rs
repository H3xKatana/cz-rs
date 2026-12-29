//! `cz-rs owners` on real repos. Test names start with the requirement in SPEC-protect.
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::TempDir;

struct Repo(TempDir);

impl Repo {
    fn new(owners: &str) -> Self {
        let r = Self(TempDir::new().unwrap());
        r.run("git", &["init", "-q", "-b", "main"]);
        r.run("git", &["config", "user.name", "T"]);
        r.run("git", &["config", "user.email", "t@example.com"]);
        r.commit("base", "base");
        if !owners.is_empty() {
            r.commit(".github/CODEOWNERS", owners);
        }
        // What the last fetch saw as the default branch.
        r.run("git", &["update-ref", "refs/remotes/origin/HEAD", "HEAD"]);
        r
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn commit(&self, name: &str, text: &str) {
        self.write(name, text);
        self.run("git", &["add", name]);
        self.run("git", &["commit", "-qm", "feat: add it"]);
    }
    fn run(&self, program: &str, args: &[&str]) -> (i32, String) {
        let program = match program {
            "cz-rs" => env!("CARGO_BIN_EXE_cz-rs"),
            other => other,
        };
        let out = Command::new(Path::new(program))
            .args(args)
            .current_dir(self.0.path())
            .env("HOME", self.0.path().join("no-home"))
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text).trim().to_string();
        (out.status.code().unwrap_or(-1), text)
    }
}

#[test]
fn o4_groups_changed_files_by_owner() {
    let r = Repo::new("*.rs @ann\n/docs/ @bob @acme/docs\n");
    r.commit("a.rs", "a");
    r.commit("docs/b.md", "b");
    r.write("new.txt", "new");
    let (code, text) = r.run("cz-rs", &["owners"]);
    assert_eq!(code, 0, "{text}");
    let all = "@ann: a.rs\n@bob @acme/docs: docs/b.md\nno owner: new.txt\nok 3 changed files by .github/CODEOWNERS";
    assert_eq!(text, all);
    let (_, text) = r.run("cz-rs", &["owners", "HEAD~1..HEAD"]);
    let one = "@bob @acme/docs: docs/b.md\nok 1 changed file by .github/CODEOWNERS";
    assert_eq!(text, one);
}

#[test]
fn o4_names_lines_that_are_skipped() {
    let r = Repo::new("!x @bob\n* @ann\n");
    let (code, text) = r.run("cz-rs", &["owners"]);
    assert_eq!(code, 1);
    let why = "line 1 is skipped by GitHub: a pattern cannot start with !";
    assert!(text.contains(why), "{text}");
}

#[test]
fn o4_no_file_is_fine() {
    let (code, text) = Repo::new("").run("cz-rs", &["owners"]);
    assert_eq!(code, 0);
    assert!(text.starts_with("ok no CODEOWNERS file"), "{text}");
}
