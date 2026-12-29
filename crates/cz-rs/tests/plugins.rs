//! How cz-rs plugs into the agents: upgrades, failures and the hooks for all repos.
//! Every test has its own home folder.
#![cfg(unix)]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant, SystemTime},
};
use tempfile::TempDir;

struct Machine {
    _dir: TempDir,
    home: PathBuf,
    repo: PathBuf,
}

const OLD_OPENCODE: &str = include_str!("../../cz-core/plugins/opencode-0.1.0.js");
const OLD_PI: &str = include_str!("../../cz-core/plugins/pi-0.1.0.ts");
const EVERY: [&str; 9] = [
    "setup", "--agent", "claude", "--agent", "codex", "--agent", "opencode", "--agent", "pi",
];
const USER_FILES: [&str; 4] = [
    ".claude/settings.json",
    ".codex/hooks.json",
    ".config/opencode/plugins/cz-rs.ts",
    ".pi/agent/extensions/cz-rs.ts",
];

impl Machine {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let machine = Self {
            home: root.join("home"),
            repo: root.join("repo"),
            _dir: dir,
        };
        fs::create_dir_all(&machine.home).unwrap();
        fs::create_dir_all(&machine.repo).unwrap();
        machine.run("git", &["init", "-q", "-b", "main"]);
        machine
    }
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let bin = Path::new(env!("CARGO_BIN_EXE_cz-rs")).parent().unwrap();
        let path = std::env::var("PATH").unwrap();
        let mut command = Command::new(program);
        command.args(args).current_dir(&self.repo);
        command.env("PATH", format!("{}:{path}", bin.display()));
        command.env("HOME", &self.home).stdin(Stdio::null());
        for key in [
            "XDG_CONFIG_HOME",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "PI_CODING_AGENT_DIR",
        ] {
            command.env_remove(key);
        }
        command
    }
    fn run(&self, program: &str, args: &[&str]) -> Output {
        self.command(program, args).output().unwrap()
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_cz-rs"), args)
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.cz(args);
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        assert!(output.status.success(), "{text}{}", err(&output));
        text
    }
    fn in_home(&self, file: &str, text: &str) -> PathBuf {
        write(&self.home.join(file), text)
    }
    fn in_repo(&self, file: &str, text: &str) -> PathBuf {
        write(&self.repo.join(file), text)
    }
    /// The decision and reason for a command, or two empty strings when it may run.
    fn hook(&self, args: &[&str], command: &str, more: Value) -> (String, String) {
        let mut event = json!({"tool_input": {"command": command}});
        for (key, value) in more.as_object().unwrap() {
            event[key] = value.clone();
        }
        decide(
            self.command(env!("CARGO_BIN_EXE_cz-rs"), args),
            &event.to_string(),
        )
    }
    fn ask(&self, command: &str) -> (String, String) {
        self.hook(&["agent-hook"], command, json!({"cz_dialog": true}))
    }
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.into()
}

fn decide(mut command: Command, input: &str) -> (String, String) {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    if output.stdout.is_empty() {
        return Default::default();
    }
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    let part = |key: &str| {
        let text = answer["hookSpecificOutput"][key].as_str().unwrap();
        text.to_string()
    };
    (part("permissionDecision"), part("permissionDecisionReason"))
}

fn err(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn installed_plugins_are_one_typescript_file_each() {
    let m = Machine::new();
    m.ok(&EVERY);
    for file in [".opencode/plugins/cz-rs.ts", ".pi/extensions/cz-rs.ts"] {
        let text = read(m.repo.join(file));
        assert!(text.starts_with("// installed by cz-rs"), "{text}");
        assert!(text.contains("export function check(") && text.contains("export default"));
        assert!(!text.contains("./core.ts"), "{file} needs a second file");
    }
}

#[test]
fn setup_upgrades_the_files_of_version_0_1_0() {
    let m = Machine::new();
    let old = m.in_repo(".opencode/plugins/cz-rs.js", OLD_OPENCODE);
    let pi = m.in_repo(".pi/extensions/cz-rs.ts", OLD_PI);
    let entry = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
        {"type": "command", "command": "cz-rs agent-hook"}]}]}});
    let claude = m.in_repo(".claude/settings.json", &entry.to_string());
    let codex = m.in_repo(".codex/hooks.json", &entry.to_string());
    m.ok(&EVERY);
    assert!(!old.exists() && m.repo.join(".opencode/plugins/cz-rs.ts").exists());
    assert!(read(&pi).contains("export function check("));
    let claude: Value = serde_json::from_str(&read(claude)).unwrap();
    let groups = claude["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["matcher"], "Bash|PowerShell");
    // A changed entry would need the user's trust again.
    assert_eq!(read(codex), entry.to_string());
    m.ok(&["setup", "--undo"]);
    for file in USER_FILES[..2]
        .iter()
        .copied()
        .chain([".opencode/plugins/cz-rs.ts"])
    {
        assert!(!m.repo.join(file).exists(), "{file}");
    }
}

#[test]
fn undo_removes_the_files_of_version_0_1_0_and_keeps_edited_ones() {
    let m = Machine::new();
    let old = m.in_repo(".opencode/plugins/cz-rs.js", OLD_OPENCODE);
    m.in_repo(".pi/extensions/cz-rs.ts", OLD_PI);
    m.ok(&["setup", "--undo"]);
    assert!(!old.exists() && !m.repo.join(".pi/extensions/cz-rs.ts").exists());
    m.in_repo(".opencode/plugins/cz-rs.js", "// mine");
    let refused = m.cz(&EVERY);
    assert!(err(&refused).contains("cz-rs.js: differs"), "{refused:?}");
    assert!(!m.repo.join(".opencode/plugins/cz-rs.ts").exists());
    assert!(m.ok(&["setup", "--undo"]).contains("kept .opencode"));
    assert_eq!(read(old), "// mine");
}

#[test]
fn a_hook_that_hangs_refuses_the_command() {
    use std::os::unix::fs::PermissionsExt;
    let m = Machine::new();
    let git = m.in_home("bin/git", "#!/bin/sh\nexec sleep 30\n");
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let mut hook = m.command(env!("CARGO_BIN_EXE_cz-rs"), &["agent-hook"]);
    hook.env(
        "PATH",
        format!("{}:/usr/bin:/bin", git.parent().unwrap().display()),
    );
    let start = Instant::now();
    let event = json!({"tool_input": {"command": "git push"}, "hook_event_name": "PreToolUse"});
    let (decision, reason) = decide(hook, &event.to_string());
    assert_eq!(decision, "deny");
    assert!(reason.contains("took too long"), "{reason}");
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_repo_setup_never_writes_to_the_home_folder() {
    let m = Machine::new();
    let shown = m.ok(&EVERY);
    assert_eq!(fs::read_dir(&m.home).unwrap().count(), 0);
    assert_eq!(shown.matches("--global").count(), 1, "{shown}");
    m.ok(&["setup", "--global", "--agent", "claude"]);
    assert!(!m.ok(&EVERY).contains("--global"));
}

#[test]
fn global_setup_says_what_it_writes_and_undo_restores_it() {
    let m = Machine::new();
    let settings =
        "{\n  \"env\": {\n    \"KEY\": \"v\"\n  },\n  \"hooks\": {\n    \"Stop\": []\n  }\n}";
    let claude = m.in_home(USER_FILES[0], settings);
    let old = m.in_home(".config/opencode/plugins/cz-rs.js", OLD_OPENCODE);
    let install = [&EVERY[..], &["--global"]].concat();
    let shown = m.ok(&install);
    for file in USER_FILES {
        let path = m.home.join(file);
        assert!(shown.contains(&format!("will write {}\n", path.display())));
        assert!(read(path).contains("cz-rs"));
    }
    assert!(!old.exists() && shown.contains(&format!("will remove {}\n", old.display())));
    let now: Value = serde_json::from_str(&read(&claude)).unwrap();
    assert_eq!(now["env"]["KEY"], "v");
    assert_eq!(fs::read_dir(&m.repo).unwrap().count(), 1, "only .git");
    assert!(
        !m.ok(&install).contains("will "),
        "a second run changes nothing"
    );
    m.ok(&["setup", "--global", "--undo"]);
    assert_eq!(read(&claude), settings);
    assert!(USER_FILES[1..].iter().all(|f| !m.home.join(f).exists()));
}

#[test]
fn global_undo_keeps_an_edited_plugin() {
    let m = Machine::new();
    let pi = m.in_home(USER_FILES[3], "// mine");
    assert!(m.ok(&["setup", "--global", "--undo"]).contains("kept "));
    let refused = m.cz(&["setup", "--global", "--agent", "claude", "--agent", "pi"]);
    assert!(err(&refused).contains("differs"));
    assert!(!m.home.join(USER_FILES[0]).exists());
    assert_eq!(read(pi), "// mine");
}

#[test]
fn a_failed_global_setup_puts_everything_back() {
    use std::os::unix::fs::PermissionsExt;
    let m = Machine::new();
    let claude = m.in_home(USER_FILES[0], "{\"model\": \"x\"}");
    let locked = m.home.join(".pi/agent");
    fs::create_dir_all(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let failed = m.cz(&[&EVERY[..], &["--global"]].concat());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!failed.status.success() && err(&failed).contains("cz-rs.ts"));
    assert_eq!(read(claude), "{\"model\": \"x\"}");
    assert_eq!(copies(&m).len(), 0);
    assert!(USER_FILES[1..].iter().all(|f| !m.home.join(f).exists()));
}

#[test]
fn a_failed_write_leaves_the_users_settings_whole() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let m = Machine::new();
    let settings = format!("{{\n  \"model\": \"{}\"\n}}\n", "x".repeat(3000));
    let real = m.in_home("dotfiles/claude.json", &settings);
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    let link = m.home.join(USER_FILES[0]);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink("../dotfiles/claude.json", &link).unwrap();
    let mode = || fs::metadata(&real).unwrap().permissions().mode() & 0o777;
    let alone = || fs::read_dir(real.parent().unwrap()).unwrap().count() == 1;

    // A limit on the file size stands in for a full disk.
    let full = "trap '' XFSZ; ulimit -f 2; exec cz-rs setup --global --agent claude";
    let failed = m.run("sh", &["-c", full]);
    assert!(!failed.status.success());
    assert!(!err(&failed).contains("put back"), "{}", err(&failed));
    assert_eq!(read(&real), settings);
    assert!(alone(), "a half-written file stayed");

    m.ok(&["setup", "--global", "--agent", "claude"]);
    assert!(read(&real).contains("cz-rs agent-hook"));
    assert!(link.is_symlink() && mode() == 0o600 && alone());
    // The copy exists now, so here the write to the real file is what fails.
    let installed = read(&real);
    let failed = m.run("sh", &["-c", &format!("{full} --undo")]);
    assert!(!failed.status.success());
    assert!(!err(&failed).contains("put back"), "{}", err(&failed));
    assert_eq!(read(&real), installed);
    assert!(alone() && copies(&m).len() == 1);
    m.ok(&["setup", "--global", "--undo"]);
    assert_eq!(read(&real), settings);
    assert!(link.is_symlink() && mode() == 0o600 && alone());

    fs::set_permissions(&real, fs::Permissions::from_mode(0o400)).unwrap();
    let refused = m.cz(&["setup", "--global", "--agent", "claude"]);
    assert!(!refused.status.success(), "a read-only file was replaced");
    assert_eq!(read(&real), settings);

    fs::remove_file(&real).unwrap();
    m.ok(&["setup", "--global", "--agent", "claude"]);
    assert!(link.is_symlink() && read(&real).contains("cz-rs agent-hook"));
}

const HOOK: &str =
    r#"{"matcher":"Bash","hooks":[{"type":"command","command":"cz-rs agent-hook"}]}"#;

#[test]
fn undo_leaves_a_file_that_would_lose_something_and_does_the_rest() {
    let repeated = "{\n  \"a\": 1,\n  \"a\": 2,\n  \"hooks\": ".to_string()
        + &format!("{{\"PreToolUse\": [{HOOK}]}}\n}}\n");
    let twice = format!("{{\"hooks\": {{\"Stop\": []}}, \"hooks\": {{\"PreToolUse\": [{HOOK}]}}}}");
    let broken = format!("{{{HOOK}");
    for settings in [repeated, twice, broken] {
        for global in [true, false] {
            let m = Machine::new();
            let (claude, more) = match global {
                true => (m.in_home(USER_FILES[0], &settings), &["--global"][..]),
                false => (m.in_repo(USER_FILES[0], &settings), &[][..]),
            };
            let pi = [&["setup", "--agent", "pi"], more].concat();
            m.ok(&pi);
            let undo = m.cz(&[&["setup", "--undo"], more].concat());
            assert!(!undo.status.success(), "{settings} still has the hook");
            let text = err(&undo);
            assert!(text.contains("settings.json is not ours to edit"), "{text}");
            assert_eq!(read(claude), settings);
            assert!(!m.home.join(USER_FILES[3]).exists());
            assert!(!m.repo.join(".pi/extensions/cz-rs.ts").exists());
        }
    }
}

#[test]
fn undo_ignores_a_broken_file_without_our_hook() {
    let m = Machine::new();
    m.ok(&["setup", "--global", "--agent", "claude"]);
    m.ok(&["setup", "--agent", "claude"]);
    let global = m.in_home(USER_FILES[1], "{bad");
    let own = m.in_repo(".codex/hooks.json", "{bad");
    m.ok(&["setup", "--global", "--undo"]);
    m.ok(&["setup", "--undo"]);
    assert!(!m.home.join(USER_FILES[0]).exists() && !m.repo.join(USER_FILES[0]).exists());
    assert_eq!((read(global), read(own)), ("{bad".into(), "{bad".into()));
}

/// The files in the user's own configuration folder, where global setup keeps its copies.
fn copies(m: &Machine) -> Vec<PathBuf> {
    let files = fs::read_dir(m.home.join(".config/cz-rs"));
    let files = files.into_iter().flatten();
    files.map(|f| f.unwrap().path()).collect()
}

const REPEATED: &str = "{\n  \"a\": 1,\n  \"a\": 2\n}\n";

#[test]
fn global_undo_brings_back_the_exact_file() {
    use std::os::unix::fs::PermissionsExt;
    for settings in [
        "{\"model\":\"x\",\"b\":[1,2]}",
        "{}",
        "{\r\n  \"a\": 1\r\n}\r\n",
        REPEATED,
        "{\n  \"hooks\": {\n    \"PreToolUse\": []\n  }\n}\n",
    ] {
        let m = Machine::new();
        for (file, agent) in [(USER_FILES[0], "claude"), (USER_FILES[1], "codex")] {
            let path = m.in_home(file, settings);
            for _ in 0..2 {
                let setup = ["setup", "--global", "--agent", agent];
                m.ok(&setup);
                assert!(read(&path).contains("cz-rs agent-hook"));
                m.ok(&setup);
                let copy = copies(&m);
                assert_eq!(copy.len(), 1, "{copy:?}");
                assert_eq!(read(&copy[0]), settings);
                let mode = fs::metadata(&copy[0]).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600);
                m.ok(&["setup", "--global", "--undo"]);
                assert_eq!(read(&path), settings);
                assert_eq!(copies(&m).len(), 0);
            }
        }
    }
}

#[test]
fn global_undo_of_an_edited_file_removes_only_our_entry() {
    let m = Machine::new();
    let claude = m.in_home(USER_FILES[0], "{\"a\":1}");
    m.ok(&["setup", "--global", "--agent", "claude"]);
    let edited = read(&claude).replacen('{', "{\n  \"model\": \"x\",", 1);
    write(&claude, &edited);
    m.ok(&["setup", "--global", "--agent", "claude"]);
    assert_eq!(read(&copies(&m)[0]), "{\"a\":1}");
    m.ok(&["setup", "--global", "--undo"]);
    assert_eq!(read(&claude), "{\n  \"model\": \"x\",\n  \"a\": 1\n}");
    assert_eq!(copies(&m).len(), 0);
}

#[test]
fn undo_names_the_copy_when_an_edited_file_had_a_repeated_key() {
    for global in [true, false] {
        let m = Machine::new();
        let (claude, more) = match global {
            true => (m.in_home(USER_FILES[0], REPEATED), &["--global"][..]),
            false => (m.in_repo(USER_FILES[0], REPEATED), &[][..]),
        };
        m.ok(&[&["setup", "--agent", "claude"], more].concat());
        let edited = read(&claude).replacen('{', "{\n  \"model\": \"x\",", 1);
        write(&claude, &edited);
        let copy = match global {
            true => copies(&m)[0].clone(),
            false => m.repo.join(".git/CZ_SETTINGS_claude"),
        };
        let undo = m.cz(&[&["setup", "--undo"], more].concat());
        let text = err(&undo);
        assert_eq!(undo.status.code(), Some(1), "{text}");
        assert!(text.contains("settings.json is not ours to edit"), "{text}");
        assert!(text.contains(copy.to_str().unwrap()), "{text}");
        assert_eq!((read(&claude), read(copy)), (edited, REPEATED.into()));
    }
}

#[test]
fn a_bad_settings_file_does_not_stop_the_other_agents() {
    let m = Machine::new();
    let claude = m.in_home(USER_FILES[0], "{bad");
    let output = m.cz(&[&EVERY[..], &["--global"]].concat());
    assert_eq!(output.status.code(), Some(1));
    assert!(err(&output).contains("settings.json: "), "{output:?}");
    let shown = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(shown.contains("ok hooks active in all your repos: codex opencode pi\n"));
    assert!(USER_FILES[1..].iter().all(|f| m.home.join(f).exists()));
    assert_eq!((read(claude), copies(&m).len()), ("{bad".into(), 0));
}

#[test]
fn an_agent_needs_a_person_to_change_or_remove_the_hooks() {
    let m = Machine::new();
    for command in [
        "cz-rs setup --undo",
        "cz-rs setup --global",
        "cz-rs setup --global --undo --agent claude",
        "cd x && cz-rs -C . setup --agent pi --undo",
    ] {
        assert_eq!(m.ask(command).0, "ask", "{command}");
    }
    assert_eq!(m.ask("cz-rs setup --agent claude").0, "");
}

#[test]
fn repos_that_never_chose_cz_rs_keep_their_commit_format() {
    let m = Machine::new();
    assert_eq!(m.ask("git commit -m x").0, "deny", "no global setup");
    m.ok(&["setup", "--global", "--agent", "claude"]);
    assert_eq!(m.ask("git commit -m x").0, "");
    assert_eq!(m.ask("bash -c 'git commit -m x'").0, "");
    assert_eq!(m.ask("git commit -m x --no-verify").0, "deny");
    assert_eq!(m.ask("git commit -m x && git reset --hard").0, "deny");
    let (decision, reason) = m.ask("git commit -m x && git push && gh release create v1");
    assert_eq!(decision, "ask");
    for what in ["commits", "pushes to a remote", "release"] {
        assert!(reason.contains(what), "{what} is missing in: {reason}");
    }
    let subagent = |command| {
        m.hook(
            &["agent-hook"],
            command,
            json!({"agent_id": "a", "cz_dialog": true}),
        )
    };
    assert_eq!(subagent("git commit -m x").0, "");
    let (decision, reason) = subagent("git commit -m x && git push");
    assert!(
        decision == "deny" && reason.contains("subagent"),
        "{reason}"
    );
    // Also when the agent starts in another folder, with or without a repo of its own.
    let ruled = Machine::new();
    fs::write(ruled.repo.join("cz-rs.toml"), "").unwrap();
    let outside = m.repo.parent().unwrap();
    for start in [outside, &ruled.repo] {
        for command in [
            format!("cd {} && git commit -m x", m.repo.display()),
            format!("git -C {} commit -m x", m.repo.display()),
        ] {
            let event = json!({"cwd": start, "cz_dialog": true});
            let (decision, reason) = m.hook(&["agent-hook"], &command, event);
            assert_eq!(decision, "", "{command}: {reason}");
        }
        let back = format!("cd {} && git commit -m x", ruled.repo.display());
        assert_eq!(m.ask(&back).0, "deny");
    }
    // Any one sign that the repo uses cz-rs brings the message rules back.
    for file in ["cz-rs.toml", ".codex/hooks.json"] {
        let path = m.in_repo(file, "# cz-rs agent-hook\n");
        fs::write(
            &path,
            if file == "cz-rs.toml" {
                ""
            } else {
                "cz-rs agent-hook"
            },
        )
        .unwrap();
        assert_eq!(m.ask("git commit -m x").0, "deny", "{file}");
        fs::remove_file(path).unwrap();
        assert_eq!(m.ask("git commit -m x").0, "");
    }
    m.ok(&["setup", "--agent", "claude"]);
    fs::remove_dir_all(m.repo.join(".claude")).unwrap();
    assert_eq!(m.ask("git commit -m x").0, "deny", "git hooks");
}

#[test]
fn codex_gets_one_answer_from_the_global_hook_once_it_is_trusted() {
    let m = Machine::new();
    m.ok(&["setup", "--agent", "codex"]);
    m.ok(&["setup", "--global", "--agent", "codex"]);
    let event = json!({"hook_event_name": "PreToolUse", "turn_id": "t"});
    let repo = || m.hook(&["agent-hook"], "git push -f", event.clone()).0;
    let global = || {
        let args = ["agent-hook", "--global"];
        m.hook(&args, "git push -f", event.clone()).0
    };
    assert_eq!((repo().as_str(), global().as_str()), ("deny", "deny"));
    let hooks = m.home.join(".codex/hooks.json");
    let state = format!("[hooks.state.\"{}:pre_tool_use:0:0\"]\n", hooks.display());
    m.in_home(
        ".codex/config.toml",
        &format!("{state}trusted_hash = \"sha256:x\"\n"),
    );
    assert_eq!((repo().as_str(), global().as_str()), ("", "deny"));
    let off = format!("{state}trusted_hash = \"sha256:x\"\nenabled = false\n");
    m.in_home(".codex/config.toml", &off);
    assert_eq!(repo(), "deny");
    // Another agent's events carry no turn id and are not affected.
    assert_eq!(m.ask("git push -f").0, "deny");
}

#[test]
fn a_setup_removes_what_killed_ones_left() {
    let m = Machine::new();
    let real = m.in_home(USER_FILES[0], "{}\n");
    let old = SystemTime::now() - Duration::from_secs(2 * 3600);
    let name = real.file_name().unwrap().to_str().unwrap();
    let left = |end: &str, time: SystemTime| {
        let path = real.with_file_name(format!("{name}{end}"));
        fs::write(&path, "half").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();
        path
    };
    let stale = left(".cz-rs-4321", old);
    let kept = [
        // Another setup may be writing this one now.
        left(".cz-rs-4322", SystemTime::now()),
        left(".cz-rs-mine", old),
        left(".cz-rs-", old),
        left(".bak.cz-rs-1", old),
    ];
    m.ok(&["setup", "--global", "--agent", "claude"]);
    assert!(!stale.exists());
    assert!(kept.iter().all(|path| path.exists()));
    assert!(read(&real).contains("cz-rs agent-hook"));
}
