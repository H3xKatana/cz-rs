//! The user reference must name every setting, rule, command and option the program has.
use std::{fs, path::Path, process::Command};

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn every_setting_and_rule_is_documented() {
    let source = read("crates/cz-core/src/config.rs");
    let defaults = source.split_once("DEFAULTS: &str = r#\"").unwrap().1;
    let defaults = defaults.split_once("\"#;").unwrap().0;
    let page = read("docs/configuration.md");
    assert!(page.contains(defaults), "the Defaults block is out of date");
    let rules = read("docs/rules.md");
    for line in defaults.split_once("[rules]\n").unwrap().1.lines() {
        let (name, level) = line.split_once(" = ").unwrap();
        let level = level.trim_matches('"');
        let entry = format!("### `{name}`\n\nDefault: `{level}`.");
        assert!(rules.contains(&entry), "rules.md lacks: {entry}");
    }
}

fn help(args: &[&str]) -> String {
    let mut cz = Command::new(env!("CARGO_BIN_EXE_cz-rs"));
    let out = cz.args(args).arg("--help").output().unwrap();
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn the_help_starts_with_the_same_line_as_the_readme() {
    let help = help(&[]);
    let about = help.lines().next().unwrap().to_lowercase();
    let readme = read("README.md").to_lowercase();
    assert!(readme.contains(&format!("`cz-rs` {about}.")), "{about}");
}

#[test]
fn every_command_and_option_is_documented() {
    let page = read("docs/commands.md");
    let list = help(&[]);
    let list = list.split_once("Commands:\n").unwrap().1;
    for line in list.lines().take_while(|l| !l.is_empty()) {
        let name = line.split_whitespace().next().unwrap();
        let section = page.split_once(&format!("\n## `cz-rs {name}`\n"));
        let section = section.unwrap_or_else(|| panic!("commands.md lacks {name}"));
        let section = section.1.split("\n## ").next().unwrap();
        let text = help(&[name]);
        let options = text.lines().filter(|l| l.trim_start().starts_with('-'));
        for option in options.flat_map(|l| l.split_whitespace().find(|w| w.starts_with("--"))) {
            let known = option == "--help" || section.contains(&format!("`{option}`"));
            assert!(known, "commands.md lacks {name} {option}");
        }
    }
}

/// Each `cz-rs.toml` below `docs/examples`, used as a reader would: copied to a repo and committed.
#[test]
fn every_example_configuration_is_accepted() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples");
    let mut folders = vec![root];
    let mut count = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.ends_with("cz-rs.toml") {
                accept(&path);
                count += 1;
            }
        }
    }
    assert!(count >= 7, "found only {count} examples");
}

fn accept(example: &Path) {
    let repo = tempfile::TempDir::new().unwrap();
    fs::copy(example, repo.path().join("cz-rs.toml")).unwrap();
    let run = |program: &str, args: &[&str]| {
        let mut command = Command::new(program);
        command.args(args).current_dir(repo.path());
        // Settings of the person who runs the tests must not count.
        command.env("HOME", repo.path().join("home"));
        command.env_remove("XDG_CONFIG_HOME");
        let out = command.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{}: {err}", example.display());
        err
    };
    run("git", &["init", "-q", "-b", "main"]);
    run("git", &["config", "user.name", "T"]);
    run("git", &["config", "user.email", "t@example.com"]);
    run("git", &["add", "."]);
    run("git", &["commit", "-qm", "chore: start"]);
    let err = run(env!("CARGO_BIN_EXE_cz-rs"), &["check"]);
    assert_eq!(err, "", "{}", example.display());
}
