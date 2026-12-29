//! The user reference must name every setting, rule, command and option the program has.
use std::{fs, path::Path, process::Command};

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(path)).unwrap()
}

/// The built-in configuration, as text.
fn defaults() -> String {
    let source = read("crates/cz-core/src/config.rs");
    let defaults = source.split_once("DEFAULTS: &str = r#\"").unwrap().1;
    defaults.split_once("\"#;").unwrap().0.to_owned()
}

#[test]
fn every_setting_and_rule_is_documented() {
    let defaults = defaults();
    let page = read("docs/configuration.md");
    assert!(
        page.contains(&defaults),
        "the Defaults block is out of date"
    );
    let rules = read("docs/rules.md");
    for line in defaults.split_once("[rules]\n").unwrap().1.lines() {
        let (name, level) = line.split_once(" = ").unwrap();
        let level = level.trim_matches('"');
        let entry = format!("### `{name}`\n\nDefault: `{level}`.");
        assert!(rules.contains(&entry), "rules.md lacks: {entry}");
    }
}

/// Each setting with its table, such as `[pr]` and `max_lines = 1000`, without comments.
/// The name in `[jobs.lint]` is free, so that table counts as `[jobs.*]`.
fn settings(toml: &str) -> Vec<(String, String)> {
    let mut table = String::new();
    let mut found = Vec::new();
    for line in toml.lines() {
        let line = line.split("  #").next().unwrap().trim();
        if let Some((kind, _)) = line.strip_prefix('[').and_then(|l| l.split_once('.')) {
            table = format!("[{kind}.*]");
        } else if line.starts_with('[') {
            table = line.to_owned();
        } else if line.contains(" = ") && !line.starts_with('#') {
            found.push((table.clone(), line.to_owned()));
        }
    }
    found
}

#[test]
fn the_full_example_has_every_setting() {
    let example = settings(&read("docs/examples/full/cz-rs.toml"));
    for (table, line) in settings(&defaults()) {
        // An empty table has nothing to show, so the example fills it.
        let shown = match line.strip_suffix(" = {}") {
            Some("hosts") => example.iter().any(|(t, _)| t == "[hosts]"),
            Some("tokens") => example.iter().any(|(t, _)| t == "[scan.*]"),
            Some(name) => example.iter().any(|(t, _)| *t == format!("[{name}.*]")),
            None => example.contains(&(table.clone(), line.clone())),
        };
        assert!(shown, "the full example lacks {table} {line}");
    }
    for (table, file, name) in [
        ("[jobs.*]", "jobs", "Job"),
        ("[protect.*]", "protect", "Branch"),
        ("[identity.*]", "config", "Person"),
    ] {
        let source = read(&format!("crates/cz-core/src/{file}.rs"));
        let fields = source
            .split_once(&format!("pub struct {name} {{\n"))
            .unwrap()
            .1;
        let fields = fields.split("\n}").next().unwrap().lines();
        for field in fields.filter_map(|l| l.trim().strip_prefix("pub ")) {
            let start = format!("{} = ", field.split(':').next().unwrap());
            let shown = |(t, line): &(String, String)| t == table && line.starts_with(&start);
            assert!(
                example.iter().any(shown),
                "the full example lacks {table} {start}"
            );
        }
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
    assert!(count >= 8, "found only {count} examples");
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

/// An uncommitted configuration is ignored in the project, so the page tries it in a copy.
#[test]
fn the_trial_for_agents_uses_the_new_settings() {
    let page = read("docs/integrations/agent-setup.md");
    let trial = page.split_once("```sh\ntry=").unwrap().1;
    let trial = format!("try={}", trial.split("```").next().unwrap());
    let program = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
    let path = format!("{}:{}", program.display(), std::env::var("PATH").unwrap());
    let repo = tempfile::TempDir::new().unwrap();
    let sh = |script: &str| {
        let mut command = Command::new("sh");
        command.args(["-c", script]).current_dir(repo.path());
        command.env("PATH", &path).env("TMPDIR", repo.path());
        command.env("HOME", repo.path().join("home"));
        command.env_remove("XDG_CONFIG_HOME");
        let out = command.output().unwrap();
        let text = [out.stdout, out.stderr].concat();
        String::from_utf8_lossy(&text).into_owned()
    };
    sh(
        "git init -q -b main; git config user.name T; git config user.email t@example.com
        echo x > a.txt; git add .; git commit -qm 'chore: start'",
    );
    let out = sh(&trial);
    assert!(out.contains("ok nothing blocks a commit"), "{out}");
    assert!(out.contains("feat: add login page"), "{out}");
    assert!(out.contains("does not say what changed"), "{out}");
    fs::write(repo.path().join("cz-rs.toml"), "[types]\nops = 'x'\n").unwrap();
    let out = sh(&trial);
    assert!(out.contains("unknown type \"feat\""), "{out}");
}
