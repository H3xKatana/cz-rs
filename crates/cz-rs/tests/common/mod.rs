//! Shared by the command tests.
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};

/// Runs `cz-rs` with these arguments in a real pseudo-terminal, types `key` and Enter once
/// `question` is on the screen, and returns everything shown. `command` builds the process.
pub fn answer(
    command: impl FnOnce(&str, &[&str]) -> Command,
    args: &[&str],
    question: &str,
    key: &str,
) -> String {
    answer_after(command, args, question, key, || ())
}

/// Like `answer`, and calls `first` between the question and the key.
pub fn answer_after(
    command: impl FnOnce(&str, &[&str]) -> Command,
    args: &[&str],
    question: &str,
    key: &str,
    first: impl Fn(),
) -> String {
    let line = format!("cz-rs {}", args.join(" "));
    // `script` differs between BSD and Linux.
    let script = if cfg!(target_os = "macos") {
        [&["-q", "/dev/null", "cz-rs"], args].concat()
    } else {
        vec!["-qec", &line, "/dev/null"]
    };
    let mut command = command("script", &script);
    // The tests can run inside an agent. A test that is about one sets the variable itself.
    for name in [
        "CLAUDECODE",
        "CODEX_CI",
        "CODEX_THREAD_ID",
        "OPENCODE",
        "PI_CODING_AGENT",
        "AI_AGENT",
    ] {
        if command.get_envs().all(|(set, _)| set != name) {
            command.env_remove(name);
        }
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Kept open until the end, because a closed input can end `script` early.
    let mut keys = child.stdin.take().unwrap();
    let mut screen = child.stdout.take().unwrap();
    let (mut shown, mut part, mut asked) = (Vec::new(), [0; 4096], false);
    while let Ok(n @ 1..) = screen.read(&mut part) {
        shown.extend(&part[..n]);
        if !asked && String::from_utf8_lossy(&shown).contains(question) {
            asked = true;
            first();
            keys.write_all(format!("{key}\r").as_bytes()).unwrap();
        }
    }
    child.wait().unwrap();
    String::from_utf8_lossy(&shown).into_owned()
}
