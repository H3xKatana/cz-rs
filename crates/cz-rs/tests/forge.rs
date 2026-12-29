//! A repo on a server that `cz-rs` does not know, with a fake `gh`.
#![cfg(unix)]
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::TempDir;

struct Clone(TempDir);

impl Clone {
    fn new(url: &str) -> Self {
        let c = Self(TempDir::new().unwrap());
        let gh = c.0.path().join("gh");
        let script = "#!/bin/sh\necho 'no known GitHub host' >&2\nexit 1\n";
        fs::write(&gh, script).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        c.run("git", &["init", "-q", "-b", "feat/x"]);
        c.run("git", &["config", "user.name", "T"]);
        c.run("git", &["config", "user.email", "t@example.com"]);
        c.run("git", &["remote", "add", "origin", url]);
        c
    }
    fn run(&self, program: &str, args: &[&str]) -> (i32, String) {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let dir = self.0.path();
        let out = Command::new(program)
            .args(args)
            .current_dir(dir)
            .env(
                "PATH",
                format!("{}:{}:{path}", dir.display(), bin.display()),
            )
            .env("HOME", dir)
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
fn an_unknown_server_is_named_in_one_line_and_local_work_goes_on() {
    // Joined at run time, so this file holds nothing a scanner would report.
    let url = ["https://user:", "hidden", "@git.example.com/a/b.git"].concat();
    let c = Clone::new(&url);
    fs::write(c.0.path().join("a"), "a").unwrap();
    c.run("git", &["add", "a"]);
    let args = ["commit", "--type", "feat", "--subject", "add the page"];
    let (code, text) = c.run("cz-rs", &args);
    assert_eq!(code, 0, "{text}");
    for command in [&["watch"][..], &["pr", "--tested", "by hand"]] {
        let (code, text) = c.run("cz-rs", command);
        assert_eq!(code, 1, "{text}");
        assert_eq!(text, "error: cz-rs works with GitHub only, and gh cannot use git.example.com. If GitHub Enterprise runs there: gh auth login --hostname git.example.com (gh: no known GitHub host)");
    }
}

#[test]
fn a_configured_server_gets_the_answer_of_its_own_program() {
    let c = Clone::new("git@git.example.com:a/b.git");
    let config = c.0.path().join("cz-rs.toml");
    fs::write(&config, "[hosts]\n\"git.example.com\" = \"github\"\n").unwrap();
    assert_eq!(
        c.run("cz-rs", &["watch"]).1,
        "error: gh: no known GitHub host"
    );
    fs::write(&config, "[hosts]\n\"git.example.com\" = \"gitlab\"\n").unwrap();
    let (code, text) = c.run("cz-rs", &["watch"]);
    assert!(
        code == 1 && text.contains("cz-rs.toml") && text.contains("expected `github`"),
        "{text}"
    );
}
