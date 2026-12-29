use crate::{
    approve,
    commit::{agree, check, check_message, corrected, prepare, read, sort_out},
    config, doctor,
    git::at,
    global,
    guard::{self, Stop},
    message,
    metrics::{Caller, Rule},
    protect, scan, Config, Error, Finding, Level, Message, Mode, Repo,
};
use std::{
    env, fs,
    path::Path,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Options of `git push` that send tags without naming them.
const TAGS: &[&str] = &["--tags", "--follow-tags", "--mirror"];
/// What counting may take after the answer is out.
const COUNTING: Duration = Duration::from_millis(500);

/// Runs `work` and gives `tell` what it says, or a refusal when it crashes or takes too long.
/// Claude Code and Codex let a command run when a hook fails, so the hook must always answer.
/// `work` may go on for a moment after it said something: that is where it counts.
/// Returns whether it said anything.
pub fn answer_within(
    limit: Duration,
    work: impl FnOnce(&dyn Fn(Option<String>)) + Send + 'static,
    tell: impl FnOnce(Option<String>),
) -> bool {
    let (sender, receiver) = mpsc::channel();
    // As much stack as the main thread has.
    let thread = thread::Builder::new().stack_size(8 << 20);
    let started = thread.spawn(move || {
        work(&|answer| {
            let _ = sender.send(answer);
        })
    });
    let why = match started.map(|_| receiver.recv_timeout(limit)) {
        Ok(Ok(answer)) => {
            tell(answer);
            // Returns as soon as `work` ends.
            let _ = receiver.recv_timeout(COUNTING);
            return true;
        }
        Ok(Err(RecvTimeoutError::Timeout)) => "took too long",
        Ok(Err(RecvTimeoutError::Disconnected)) | Err(_) => "stopped with an error",
    };
    let reason = format!("Nothing ran: cz-rs {why}. Ask the user to run `cz-rs doctor`.");
    tell(Some(answer("deny", &reason)));
    false
}

/// What the hook decided, for the agent and for the usage counts.
#[derive(Debug)]
pub struct Reviewed {
    /// JSON for the agent, or `None` to let the command run.
    pub answer: Option<String>,
    /// The rule behind a refusal. A question for the user has none.
    pub refused: Option<Rule>,
    /// The agent, when the event tells.
    pub caller: Option<Caller>,
}

/// Decides about a PreToolUse event. Unreadable input is denied, never waved through. `global` is
/// set by the user's hook for all repos. `None` when that hook answers instead of this one.
pub fn agent_event(repo: &Repo, input: &str, global: bool) -> Option<Reviewed> {
    let Ok(event) = serde_json::from_str::<serde_json::Value>(input) else {
        return Some(Reviewed {
            answer: Some(answer("deny", "cz-rs could not read the hook input.")),
            refused: Some(Rule::Other),
            caller: None,
        });
    };
    if !global && event.get("turn_id").is_some() && global::answers_for_codex() {
        return None;
    }
    let caller = match () {
        () if event.get("turn_id").is_some() => Some(Caller::Codex),
        () if event["hook_event_name"] == "PreToolUse" => Some(Caller::Claude),
        () => None,
    };
    let mut refused = None;
    let answer = review(repo, &event, &mut refused);
    Some(Reviewed {
        answer,
        refused,
        caller,
    })
}

/// The rule to count for an error that becomes a refusal.
fn first_rule(error: &Error) -> Rule {
    error.rules().first().copied().unwrap_or(Rule::Other)
}

fn review(repo: &Repo, event: &serde_json::Value, refused: &mut Option<Rule>) -> Option<String> {
    let mut deny = |rule: Rule, reason: &str| {
        *refused = Some(rule);
        Some(answer("deny", reason))
    };
    let command = event["tool_input"]["command"].as_str()?;
    // The agent says where it starts.
    let base = match event["cwd"].as_str() {
        Some(dir) => Repo::at(dir),
        None => repo.clone(),
    };
    let stop = guard::stops(command)?;
    let plan = guard::plan(command);
    // A folder that is not there yet is as unclear as one that the text does not say.
    let known = plan.places.iter().map(|to| base.enter(to));
    let known = known
        .collect::<Option<Vec<_>>>()
        .filter(|all| !plan.unclear && !all.is_empty());
    // The repo that the command enters. Where that is unclear, the one it starts in.
    let repo = match known.as_deref() {
        Some([one]) if one.dir() == base.dir() || one.root().is_ok() => one.clone(),
        _ => base.clone(),
    };
    let places = known.clone().unwrap_or_else(|| vec![base.clone()]);
    let through_us = |line: &str| short(&plan.refusal(&format!("{}{line}", guard::THROUGH_US)));
    let raw = stop.has_raw();
    // Another repo has our rules only when it chose them, whoever installed this hook.
    let ruled = |place: &&Repo| {
        // The first needs no git, so the common refusal stays fast.
        let is_base = place.dir() == base.dir() || place.root() == base.root();
        match is_base {
            true => in_repo(base.dir()) && !global::applies_alone(place),
            false => global::chose_us(place),
        }
    };
    let checked = raw && known.iter().flatten().any(|place| ruled(&place));
    if checked {
        // Both need no repo, so the common refusal stays fast.
        for message in &plan.messages {
            match message {
                None => return deny(Rule::RawCommit, &through_us(guard::RECIPE)),
                Some(text) => {
                    if let Some(line) = Message::without_type(text) {
                        return deny(Rule::RawCommit, &through_us(&line));
                    }
                }
            }
        }
    }
    let paused = |all: &Vec<Repo>| all.iter().all(|place| pause_left(place).is_some());
    if !stop.is_lasting() && known.as_ref().is_some_and(paused) {
        return None;
    }
    if checked {
        let mut ours = known.iter().flatten().filter(ruled);
        if plan.hooks_off || !ours.all(doctor::has_git_hooks) {
            let reason = "Commit through cz-rs, the git hooks may not run here. Run: cz-rs commit -m \"<same message>\"";
            return deny(Rule::RawCommit, &plan.refusal(reason));
        }
        for place in known.iter().flatten().filter(ruled) {
            let config = match config::load(place) {
                Ok(config) => config,
                Err(e) => return deny(Rule::Other, &short(&e)),
            };
            for text in plan.messages.iter().flatten() {
                match corrected(place, &config, text) {
                    Ok(None) => {}
                    Ok(Some(line)) => return deny(Rule::RawCommit, &through_us(&line)),
                    Err(e) => return deny(first_rule(&e), &short(&e.to_string())),
                }
            }
        }
    }
    let mut stops = match stop {
        Stop::Deny(reason) => return deny(guard::rule(&reason), &reason),
        Stop::Several(all) => all,
        one => vec![one],
    };
    // A query kept in a file is read, so that only a change asks.
    let reads = |file: &String| {
        let path = repo.dir().join(file);
        // Without the file nothing is sent, unless an earlier step makes it.
        if !plan.chained && !path.exists() {
            return true;
        }
        let small = fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1 << 20);
        small && fs::read_to_string(path).is_ok_and(|text| !guard::mutates(&text))
    };
    if plan
        .queries
        .iter()
        .all(|file| file.as_ref().is_some_and(reads))
    {
        stops.retain(|stop| *stop != guard::QUERY);
    }
    let commits = raw || stops.contains(&Stop::Commit);
    let pushes = stops.contains(&guard::PUSHES);
    let asks_twice = pushes && stops.contains(&guard::OPENS_PR);
    // Claude Code and Codex send `agent_id` only for a subagent.
    let subagent = event["agent_id"].as_str().is_some_and(|id| !id.is_empty());
    let (mut asks, mut own) = (Vec::new(), Vec::new());
    for stop in stops {
        match stop {
            Stop::Ask(what) => asks.push(what),
            Stop::Own(what) if subagent => own.push(what),
            _ => {}
        }
    }
    if asks.is_empty() && own.is_empty() && !commits {
        return None;
    }
    let config = match config::load(&repo) {
        Ok(config) => config,
        Err(e) => return deny(Rule::Other, &short(&e)),
    };
    if subagent
        && !(asks.is_empty() && own.is_empty())
        && config.rules.approval != Level::Off
        && config.effective(config.rules.subagent_publish) == Level::Block
    {
        let what = brief(&[asks, own].concat());
        let why =
            format!("A subagent may not publish: this {what}. Ask the main agent to do this.");
        return deny(Rule::SubagentPublish, &why);
    }
    if commits {
        let changes_rules = |repo: &Repo| match config::change(repo) {
            Some(staged) => staged || plan.takes_rules,
            // An earlier step of the same command line can be what writes the file.
            None => plan.takes_rules && plan.edits_rules && repo.has_ref("HEAD"),
        };
        // `config` answers for its own repo.
        let strict = |place: &Repo| {
            place.dir() != repo.dir() && config::load(place).is_ok_and(|c| c.mode == Mode::Strict)
        };
        if places.iter().any(changes_rules) {
            asks.insert(0, "changes the rules in cz-rs.toml");
        } else if config.mode == Mode::Strict || places.iter().any(strict) {
            asks.insert(0, "commits, and this repo is in strict mode");
        } else if !asks.is_empty() {
            asks.insert(0, "commits");
        }
    }
    if asks.is_empty() {
        return None;
    }
    let note = match protect::agent_push(&base, &repo, &config, &plan.pushes) {
        Err(found) => return deny(found.rule, &found.text),
        Ok(warning) => warning.map_or(String::new(), |text| format!(". Note: {text}")),
    };
    let sent = || {
        let pushes = plan.pushes.iter();
        let sent = pushes.filter_map(|p| Some(protect::sent(&base.enter(&p.dir)?, &p.args)));
        sent.flatten().collect::<Vec<_>>()
    };
    let tags = plan
        .pushes
        .iter()
        .flat_map(|p| &p.args)
        .any(|a| TAGS.contains(&a.as_str()));
    let about = || approve::subject(&base, &places, pushes, tags, &sent(), &plan.files);
    if config.rules.approval == Level::Off
        || (known.is_some() && approve::take_about(&repo, command, about).unwrap_or(false))
    {
        return None;
    }
    if asks_twice {
        let why = "Nothing ran. `cz-rs pr` and `ship` push the branch too: leave out `git push`, so the user is asked once. Push anything else on its own.";
        return deny(Rule::DoublePush, why);
    }
    // Claude Code has its own dialog. Codex marks its events with `turn_id` and has none.
    let has_dialog = event["cz_dialog"] == true
        || (event["hook_event_name"] == "PreToolUse" && event.get("turn_id").is_none());
    if has_dialog {
        let who = match subagent && config.rules.subagent_publish == Level::Warn {
            true => "a subagent asks, ",
            false => "",
        };
        let place = match known {
            Some(_) => "",
            None => ". Folder unclear: cz-rs cannot tell which repo this is about",
        };
        let what = asks.join(", then ");
        return Some(answer(
            "ask",
            &format!("cz-rs: {who}this {what}{note}{place}."),
        ));
    }
    // A yes is kept for one repo at one commit, so it cannot be given without knowing the repo.
    if known.is_none() {
        let why = "Nothing ran. This needs the user, but the folder is unclear. Name existing folders by fixed paths, as in `cd ../api && ...`, at most four, then repeat.";
        return deny(Rule::NeedsPerson, why);
    }
    if repo.git_path("HEAD").is_err() {
        let why = "There is no repo here to keep an approval in. Run it inside the repo it is about, or ask the user to run it.";
        return deny(Rule::NeedsPerson, why);
    }
    if let Err(e) = approve::ask_about(&repo, command, &[], &about()) {
        return deny(first_rule(&e), &short(&e.to_string()));
    }
    let what = brief(&asks);
    // The request is kept in the repo that the command enters.
    let there = match plan.places.as_slice() {
        [to] if repo.dir() != base.dir() => format!("-C {} ", to.display()),
        _ => String::new(),
    };
    let next = match there.len() <= 60 {
        true => format!("Ask the user to run `cz-rs {there}approve` in a terminal here, then repeat this exact command."),
        false => "Ask the user to run `cz-rs approve` in a terminal in that repo, then repeat this exact command.".into(),
    };
    let set = "Related actions? Try them all first.";
    let full = format!("Needs the user: it {what}{note}. {next}");
    Some(answer(
        "deny",
        &match full.len() + set.len() < 200 {
            true => format!("{full} {set}"),
            false => full,
        },
    ))
}

/// Whether a folder is inside a repo.
fn in_repo(dir: &Path) -> bool {
    let dir = dir.canonicalize().unwrap_or_default();
    dir.ancestors().any(|dir| dir.join(".git").exists())
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

/// Stops the agent guard in this worktree for some seconds. Only for a person to call. The git
/// hooks go on, and they have to be there: they are what still finds a secret.
pub fn pause(repo: &Repo, seconds: u64) -> Result<(), Error> {
    if !doctor::has_git_hooks(repo) {
        let why = "the git hooks are not active here, so nothing would check for secrets. Run: cz-rs setup";
        return Err(Error::Other(why.into()));
    }
    let path = repo.own_file("CZ_PAUSE")?;
    let text = format!("{} {}", now(), now() + seconds);
    Ok(fs::write(&path, text).map_err(|e| at(&path, e))?)
}

/// Ends a pause. False when there was none.
pub fn end_pause(repo: &Repo) -> Result<bool, Error> {
    let was_paused = pause_left(repo).is_some();
    let _ = fs::remove_file(repo.own_file("CZ_PAUSE")?);
    Ok(was_paused)
}

/// How many seconds of a pause are left.
pub fn pause_left(repo: &Repo) -> Option<u64> {
    let text = fs::read_to_string(repo.own_file("CZ_PAUSE").ok()?).ok()?;
    let (from, until) = text.split_once(' ')?;
    let (from, until, now) = (from.parse().ok()?, until.parse::<u64>().ok()?, now());
    // A start in the future means the clock was set back, so what is left is unknown.
    (now >= from)
        .then(|| until.checked_sub(now))?
        .filter(|left| *left > 0)
}

/// What a refusal says about a command line. The agent knows the rest, and the person sees it all.
fn brief(all: &[&str]) -> String {
    let more = if all.len() > 1 { " and more" } else { "" };
    format!("{}{more}", all.first().unwrap_or(&""))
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
    let found = check(repo, config, &[], None)?;
    agree(repo, config, &[], &found, None)?;
    Ok(found)
}

/// The last commit of each ref in the input of the `pre-push` hook, when no remote has it yet.
/// Without input it takes the current branch.
pub fn unpushed_tips(repo: &Repo, input: &str) -> Vec<String> {
    let mut pushed: Vec<_> = input.lines().filter_map(|l| l.split(' ').nth(1)).collect();
    if pushed.is_empty() {
        pushed.push("HEAD");
    }
    let mut tips: Vec<String> = Vec::new();
    for local in pushed {
        // Fails for a deleted ref, and for a tag on something that is not a commit.
        let commit = format!("{local}^{{commit}}");
        let list = ["rev-list", "-n1", &commit, "--not", "--remotes", "--"];
        let tip = repo.output(&list).unwrap_or_default();
        if !tip.is_empty() && !tips.contains(&tip) {
            tips.push(tip);
        }
    }
    tips
}

/// The `pre-push` hook: every built-in check goes here, and runs before the first job.
/// `input` is what git writes to it.
pub fn pre_push(
    repo: &Repo,
    config: &Config,
    remote: &str,
    input: &str,
) -> Result<Vec<Finding>, Error> {
    let mut found = protect::pre_push(repo, config, remote, input)?;
    for tip in unpushed_tips(repo, input) {
        found.extend(scan::unpushed_from(repo, config, &tip)?);
    }
    sort_out(found)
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
    let text = final_text(repo, &String::from_utf8_lossy(&raw));
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let message = read(repo, config, &text).map_err(|e| match e {
        // Git made this attempt, so `--retry` cannot repeat it.
        Error::Retry { .. } => Error::Rejected(vec![Finding {
            level: Level::Block,
            rule: first_rule(&e),
            text: e.to_string(),
        }]),
        e => e,
    })?;
    let (_, mut warnings) = prepare(config, &message)?;
    warnings.extend(check_message(repo, config, &text, None)?);
    Ok(warnings)
}

/// What git will keep after its own cleanup.
fn final_text(repo: &Repo, text: &str) -> String {
    let mark = repo
        .setting("core.commentstring")
        .or_else(|| repo.setting("core.commentchar"))
        .filter(|m| *m != "auto")
        .unwrap_or("#");
    // Git sets GIT_EDITOR to `:` for hooks when no editor opened, and then keeps comment lines.
    let edited = env::var_os("GIT_EDITOR").is_none_or(|e| e != ":");
    let strips = match repo.setting("commit.cleanup") {
        Some("strip") => true,
        Some("whitespace" | "verbatim" | "scissors") => false,
        _ => edited,
    };
    let scissors = format!("{mark} ------------------------ >8");
    let lines: Vec<_> = text
        .lines()
        .take_while(|l| !l.starts_with(&scissors))
        .filter(|l| !(strips && l.starts_with(mark)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_that_crashes_or_hangs_still_answers() {
        fn answer_within(
            limit: Duration,
            work: impl FnOnce() -> Option<String> + Send + 'static,
        ) -> Option<String> {
            let mut told = Vec::new();
            let said = super::answer_within(limit, |say| say(work()), |answer| told.push(answer));
            assert_eq!(told.len(), 1);
            let answer = told.remove(0);
            let failed = answer.as_ref().is_some_and(|a| a.contains("doctor"));
            assert_eq!(said, !failed);
            answer
        }
        let limit = Duration::from_millis(100);
        assert_eq!(answer_within(limit, || None), None);
        assert_eq!(answer_within(limit, || Some("x".into())), Some("x".into()));
        let crash = answer_within(limit, || panic!("on purpose")).unwrap();
        assert!(crash.contains("deny") && crash.contains("stopped with an error"));
        let hang = || {
            thread::sleep(Duration::from_secs(5));
            None
        };
        let hang = answer_within(limit, hang).unwrap();
        assert!(hang.contains("deny") && hang.contains("took too long"));
        // Counting that hangs does not hold back the answer, or the end.
        let started = std::time::Instant::now();
        let slow = |say: &dyn Fn(Option<String>)| {
            say(None);
            thread::sleep(Duration::from_secs(5));
        };
        super::answer_within(limit, slow, |answer| {
            assert_eq!(answer, None);
            assert!(started.elapsed() < COUNTING);
        });
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
