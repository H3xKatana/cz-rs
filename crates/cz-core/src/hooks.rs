use crate::{
    approve,
    commit::{check, prepare},
    config,
    git::at,
    guard::{self, Stop},
    message, Config, Error, Finding, Level, Message, Mode, Repo,
};
use std::{env, fs, path::Path};

/// Answers a PreToolUse event with JSON, or `None` to let the command run.
/// Unreadable input is denied, never waved through.
pub fn agent_event(repo: &Repo, input: &str) -> Option<String> {
    let Ok(event) = serde_json::from_str::<serde_json::Value>(input) else {
        return Some(answer("deny", "cz-rs could not read the hook input."));
    };
    let command = event["tool_input"]["command"].as_str()?;
    // The agent says where it runs; a leading `cd` inside the command is not followed.
    let repo = match event["cwd"].as_str() {
        Some(dir) => Repo::at(dir),
        None => repo.clone(),
    };
    let what = match guard::review(command) {
        Some(Stop::Deny(reason)) => return Some(answer("deny", &reason)),
        Some(Stop::Ask(what)) => Some(what),
        Some(Stop::Commit) => None,
        None => return None,
    };
    let config = match config::load(&repo) {
        Ok(config) => config,
        Err(e) => return Some(answer("deny", &short(&e))),
    };
    let what = what.or_else(|| {
        // An earlier step of the same command line can be what writes the file.
        let before = command.split("commit").next().unwrap_or_default();
        let edits = before.contains("cz.toml") && repo.has_ref("HEAD");
        if edits || config::is_changed(&repo) {
            Some("changes the rules in cz.toml")
        } else if config.mode == Mode::Strict {
            Some("commits, and this repo is in strict mode")
        } else {
            None
        }
    })?;
    if config.rules.approval == Level::Off || approve::take(&repo, command).unwrap_or(false) {
        return None;
    }
    // Claude Code has its own dialog. Codex marks its events with `turn_id` and has none.
    let has_dialog = event["cz_dialog"] == true
        || (event["hook_event_name"] == "PreToolUse" && event.get("turn_id").is_none());
    if has_dialog {
        return Some(answer("ask", &format!("cz-rs: this {what}.")));
    }
    if repo.git_path("HEAD").is_err() {
        let why = "There is no repo here to keep an approval in. Run it inside the repo it is about, or ask the user to run it.";
        return Some(answer("deny", why));
    }
    if let Err(e) = approve::ask(&repo, command) {
        return Some(answer("deny", &short(&e.to_string())));
    }
    let next =
        "Ask the user to run `cz-rs approve` in a terminal here, then repeat this exact command.";
    Some(answer(
        "deny",
        &format!("Needs the user: it {what}. {next}"),
    ))
}

/// Cuts an error to what fits the 200 bytes an agent gets.
fn short(text: &str) -> String {
    if text.len() <= 200 {
        return text.into();
    }
    let end = (0..=197).rev().find(|&at| text.is_char_boundary(at));
    format!("{}...", &text[..end.unwrap_or_default()])
}

/// The `pre-commit` hook: checks content and author, whichever tool made the commit.
pub fn pre_commit(repo: &Repo, config: &Config) -> Result<Vec<Finding>, Error> {
    check(repo, config, &[])
}

/// The `commit-msg` hook: cleans the file git passed, then checks it. Returns the warnings.
pub fn commit_msg(repo: &Repo, config: &Config, file: &Path) -> Result<Vec<Finding>, Error> {
    // Bytes, because `git commit -v` adds a diff that may not be UTF-8.
    let mut raw = fs::read(file).map_err(|e| at(file, e))?;
    if config.strips_ai() {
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

/// The answer Claude Code and Codex expect from the hook.
fn answer(decision: &str, reason: &str) -> String {
    serde_json::json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": decision,
        "permissionDecisionReason": reason,
    }})
    .to_string()
}
