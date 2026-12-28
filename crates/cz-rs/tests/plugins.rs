//! How cz-rs plugs into the agents: upgrades and failures.
//! Every test has its own home folder.
#![cfg(unix)]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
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
