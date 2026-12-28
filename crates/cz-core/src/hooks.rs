use crate::{commit::prepare, git::at, guard, message, Config, Error, Finding, Message, Repo};
use std::{env, fs, path::Path};

/// Reads a Claude Code PreToolUse event and returns the reason to deny it, if any.
/// Unreadable input is denied, never waved through.
pub fn agent_event(input: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(event) => event["tool_input"]["command"]
            .as_str()
            .and_then(guard::inspect),
        Err(_) => Some("cz-rs could not read the hook input.".into()),
    }
}

/// The `commit-msg` hook: cleans the file git passed, then checks it. Returns the warnings.
pub fn commit_msg(repo: &Repo, config: &Config, file: &Path) -> Result<Vec<Finding>, Error> {
    // Bytes, because `git commit -v` adds a diff that may not be UTF-8.
    let mut raw = fs::read(file).map_err(|e| at(file, e))?;
    if config.strip_ai_trailers {
        if let Some(clean) = message::strip_ai_bytes(&raw) {
            fs::write(file, &clean).map_err(|e| at(file, e))?;
            raw = clean;
        }
    }
    // A merge has its own wording; a continued pick or revert keeps the original message.
    let states = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"];
    if states.iter().any(|s| repo.has_ref(s)) {
        return Ok(Vec::new());
    }
    let text = final_text(repo, &String::from_utf8_lossy(&raw));
    let generated = [
        "Merge ",
        "Revert ",
        "Squashed commit of the following:",
        "fixup! ",
        "squash! ",
        "amend! ",
    ];
    if text.is_empty() || generated.iter().any(|p| text.starts_with(p)) {
        return Ok(Vec::new());
    }
    prepare(config, &Message::parse(&text)?).map(|(_, warnings)| warnings)
}

/// What git will keep after its own cleanup.
fn final_text(repo: &Repo, text: &str) -> String {
    let setting = |key| repo.output(&["config", key]).ok();
    let mark = setting("core.commentString")
        .or_else(|| setting("core.commentChar"))
        .filter(|m| m != "auto")
        .unwrap_or_else(|| "#".into());
    // Git sets GIT_EDITOR to `:` for hooks when no editor opened, and then keeps comment lines.
    let edited = env::var_os("GIT_EDITOR").is_none_or(|e| e != ":");
    let strips = match setting("commit.cleanup").as_deref() {
        Some("strip") => true,
        Some("whitespace" | "verbatim" | "scissors") => false,
        _ => edited,
    };
    let scissors = format!("{mark} ------------------------ >8");
    let lines: Vec<_> = text
        .lines()
        .take_while(|l| !l.starts_with(&scissors))
        .filter(|l| !(strips && l.starts_with(&mark)))
        .collect();
    lines.join("\n").trim().to_string()
}

/// The answer Claude Code expects when a hook denies a tool call.
pub fn denial(reason: &str) -> String {
    serde_json::json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
    .to_string()
}
