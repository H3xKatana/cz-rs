//! Runs `gh`, and makes text from GitHub safe to print.

use crate::Repo;
use serde_json::Value;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(crate) const LIMIT: Duration = Duration::from_secs(60);
const TRIES: u32 = 3;
/// Job logs can be huge and their end matters most, so only the last part is kept.
const MAX_OUTPUT: usize = 8 * 1024 * 1024;

/// Reads something. Tried again after a network error, so never use it to create anything.
pub(crate) fn run(repo: &Repo, args: &[&str]) -> Result<String, String> {
    retry(|| call(repo, args, "", LIMIT))
}

pub(crate) fn json(repo: &Repo, args: &[&str]) -> Result<Value, String> {
    parse(&run(repo, args)?)
}

pub(crate) fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("gh gave an answer cz-rs cannot read: {e}"))
}

pub(crate) fn retry<T>(mut read: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let mut tries = 1;
    loop {
        match read() {
            Err(e) if tries < TRIES && is_network(&e) => {
                thread::sleep(Duration::from_millis(500) * tries);
                tries += 1;
            }
            done => return done,
        }
    }
}

/// Whether the same request may work a moment later.
pub(crate) fn is_network(error: &str) -> bool {
    const SIGNS: &[&str] = &[
        "timeout",
        "timed out",
        "connection",
        "could not resolve",
        "dial tcp",
        "eof",
        "hung up",
        "http 502",
        "http 503",
        "http 504",
        "something went wrong while executing your query",
    ];
    let error = error.to_lowercase();
    SIGNS.iter().any(|s| error.contains(s))
}

/// Runs `gh` once with `input` on stdin, and stops it after `limit`.
pub(crate) fn call(
    repo: &Repo,
    args: &[&str],
    input: &str,
    limit: Duration,
) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    let mut child = Command::new("gh")
        .args(args)
        .current_dir(repo.dir())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .env_remove("GH_FORCE_TTY")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run gh: {e}. Install it from https://cli.github.com"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_string();
    // On its own thread, so a `gh` that never reads cannot keep us waiting.
    thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stdout = collect(child.stdout.take().expect("stdout is piped"));
    let stderr = collect(child.stderr.take().expect("stderr is piped"));
    let left = || deadline.saturating_duration_since(Instant::now());
    let read = |from: mpsc::Receiver<Vec<u8>>| from.recv_timeout(left()).ok();
    // Both close when gh ends, so waiting for them is waiting for gh.
    let (Some(out), Some(err)) = (read(stdout), read(stderr)) else {
        let _ = child.kill();
        let _ = child.wait();
        let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
        return Err(format!(
            "gh {what} timed out after {} seconds",
            limit.as_secs()
        ));
    };
    let status = child.wait().map_err(|e| format!("cannot run gh: {e}"))?;
    if status.success() {
        return Ok(String::from_utf8_lossy(&out).trim().to_string());
    }
    let why = line(&String::from_utf8_lossy(&err), 400);
    Err(if why.is_empty() {
        format!("gh failed with {status}")
    } else {
        format!("gh: {why}")
    })
}

fn collect(mut from: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = vec![0; 64 * 1024];
        while let Ok(count @ 1..) = from.read(&mut buffer) {
            kept.extend_from_slice(&buffer[..count]);
            if kept.len() > 2 * MAX_OUTPUT {
                kept.drain(..kept.len() - MAX_OUTPUT);
            }
        }
        let _ = send.send(kept);
    });
    receive
}

/// "1 check", "2 checks".
pub(crate) fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}

/// Text from outside without anything that acts on a terminal or hides from a reader.
/// Keeps line breaks and at most `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\u{1b}' => {
                match chars.next() {
                    Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                    Some(']') => while chars.next_if(|c| !c.is_control()).is_some() {},
                    _ => {}
                }
                continue;
            }
            '\r' if chars.peek() == Some(&'\n') => continue,
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => '\n',
            '\t' => ' ',
            c if c.is_control() || is_invisible(c) => continue,
            c => c,
        };
        if count == max {
            out.push_str(" [cut]");
            break;
        }
        out.push(c);
        count += 1;
    }
    out.trim().to_string()
}

/// `clean`, on one line.
pub fn line(text: &str, max: usize) -> String {
    let text = clean(text, max);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Joiners, direction marks, and the tag characters that can carry a hidden message.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{feff}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t3_text_from_github_cannot_act_or_hide() {
        let text = "a\u{1b}[31mred\u{1b}[0m\u{1b}]0;title\u{7}b\r\nc\u{202e}d\u{e0041}\u{2028}e\0";
        assert_eq!(clean(text, 100), "aredb\ncd\ne");
        assert_eq!(line(text, 100), "aredb cd e");
        assert_eq!(clean("abcdef", 3), "abc [cut]");
        assert_eq!(clean("a\rok 9 checks passed", 100), "a\nok 9 checks passed");
    }

    #[test]
    fn t1_only_network_errors_are_tried_again() {
        for e in [
            "dial tcp: i/o timeout",
            "gh: HTTP 502: Bad Gateway",
            "unexpected EOF",
        ] {
            assert!(is_network(e), "{e}");
        }
        for e in [
            "gh: HTTP 404: Not Found",
            "gh: To get started, run: gh auth login",
        ] {
            assert!(!is_network(e), "{e}");
        }
        let mut calls = 0;
        let done: Result<(), _> = retry(|| {
            calls += 1;
            Err("HTTP 503".into())
        });
        assert!(done.is_err() && calls == 3);
    }
}
