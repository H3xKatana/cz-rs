//! Usage counts, kept on this machine. Only the fixed labels below can be counted, so there is
//! no way to record a name, a path or a message. Nothing here runs unless a front end calls it.
//!
//! One file per label and week, one byte per event: appending needs no lock, and the file's
//! length is the count.

use crate::{hooks::Reviewed, Error, Finding, Repo};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fmt, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::OnceLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Set for hooks that run inside `cz-rs commit`, which has already counted this commit.
pub(crate) const INSIDE: &str = "CZ_INSIDE_COMMIT";
/// This week and the twelve before it.
const WEEKS: u64 = 13;
/// A label stops counting here, so the folder cannot grow without limit.
const MOST: u64 = 100_000;
const WEEK: u64 = 7 * 24 * 60 * 60;
/// A failed commit older than this has nothing to do with the next one.
const RETRY_WINDOW: Duration = Duration::from_secs(60 * 60);

macro_rules! labels {
    ($($(#[$note:meta])* $name:ident { $($label:ident = $text:literal),* $(,)? })*) => {$(
        $(#[$note])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($label),* }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$label),*];

            pub fn label(self) -> &'static str {
                match self { $(Self::$label => $text),* }
            }
        }
    )*};
}

labels! {
    /// The command that ran. `Git` is anything handed to git, without saying what it was.
    Command {
        Commit = "commit",
        Check = "check",
        Setup = "setup",
        Approve = "approve",
        PreCommit = "pre-commit",
        CommitMsg = "commit-msg",
        Doctor = "doctor",
        Pr = "pr",
        Issue = "issue",
        Watch = "watch",
        Ship = "ship",
        Brief = "brief",
        Stack = "stack",
        Queue = "queue",
        Upgrade = "upgrade",
        Scan = "scan",
        Pause = "pause",
        Run = "run",
        Import = "import",
        Owners = "owners",
        Protect = "protect",
        Start = "start",
        Sync = "sync",
        Finish = "finish",
        Trees = "trees",
        Undo = "undo",
        Split = "split",
        Changelog = "changelog",
        Release = "release",
        PrePush = "pre-push",
        Git = "git",
    }
    /// Who started the command.
    Caller {
        Claude = "claude",
        Codex = "codex",
        Opencode = "opencode",
        Pi = "pi",
        OtherAgent = "other-agent",
        NoAgent = "no-agent",
    }
    Commit {
        FirstTime = "first-time",
        AfterRetry = "after-retry",
    }
    /// Why something was refused or warned about.
    Rule {
        MessageForm = "message-form",
        EmptySubject = "empty-subject",
        HeaderLength = "header-length",
        UnknownType = "unknown-type",
        UnknownScope = "unknown-scope",
        VagueSubject = "vague-subject",
        TrailingPeriod = "trailing-period",
        Secret = "secret",
        PersonalData = "personal-data",
        RiskyFile = "risky-file",
        JunkFile = "junk-file",
        LargeFile = "large-file",
        IgnoredFile = "ignored-file",
        WrongAuthor = "wrong-author",
        ScannerMark = "scanner-mark",
        NotScanned = "not-scanned",
        BranchName = "branch-name",
        ProtectedBranch = "protected-branch",
        CodeOwner = "code-owner",
        NothingStaged = "nothing-staged",
        GitRefused = "git-refused",
        PrText = "pr-text",
        IssueText = "issue-text",
        UncommittedChanges = "uncommitted-changes",
        RawCommit = "raw-commit",
        RawPr = "raw-pr",
        RawIssue = "raw-issue",
        SkippedHooks = "skipped-hooks",
        ForcePush = "force-push",
        ResetHard = "reset-hard",
        CleanForce = "clean-force",
        WorktreeRemove = "worktree-remove",
        BranchDelete = "branch-delete",
        StashDrop = "stash-drop",
        JobsTrust = "jobs-trust",
        JobFailed = "job-failed",
        HookFailed = "hook-failed",
        NeedsPerson = "needs-person",
        SubagentPublish = "subagent-publish",
        DoublePush = "double-push",
        TooNested = "too-nested",
        Other = "other",
    }
    /// What `agent-hook` answered.
    Hook {
        Allowed = "allowed",
        Asked = "asked",
        Refused = "refused",
    }
    HookTime {
        Under10Ms = "under-10ms",
        Under50Ms = "under-50ms",
        Under200Ms = "under-200ms",
        Under1S = "under-1s",
        Over1S = "over-1s",
    }
    /// What a person answered when asked to approve something.
    Approval {
        Granted = "granted",
        Declined = "declined",
    }
}

/// Everything that can be counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    Command(Command),
    Caller(Caller),
    Commit(Commit),
    Refused(Rule),
    Warned(Rule),
    Hook(Hook),
    HookTime(HookTime),
    Approval(Approval),
}

impl Count {
    fn all() -> impl Iterator<Item = Self> {
        let commands = Command::ALL.iter().copied().map(Self::Command);
        commands
            .chain(Caller::ALL.iter().copied().map(Self::Caller))
            .chain(Commit::ALL.iter().copied().map(Self::Commit))
            .chain(Rule::ALL.iter().copied().map(Self::Refused))
            .chain(Rule::ALL.iter().copied().map(Self::Warned))
            .chain(Hook::ALL.iter().copied().map(Self::Hook))
            .chain(HookTime::ALL.iter().copied().map(Self::HookTime))
            .chain(Approval::ALL.iter().copied().map(Self::Approval))
    }

    fn parts(self) -> (&'static str, &'static str) {
        match self {
            Self::Command(x) => ("command", x.label()),
            Self::Caller(x) => ("caller", x.label()),
            Self::Commit(x) => ("commit", x.label()),
            Self::Refused(x) => ("refused", x.label()),
            Self::Warned(x) => ("warned", x.label()),
            Self::Hook(x) => ("hook", x.label()),
            Self::HookTime(x) => ("hook-time", x.label()),
            Self::Approval(x) => ("approval", x.label()),
        }
    }
}

/// Adds one. Never fails, prints or waits: what cannot be written is not counted.
pub fn count(what: Count) {
    static WEEK: OnceLock<Option<PathBuf>> = OnceLock::new();
    let week = WEEK.get_or_init(|| Some(store().ok()?.join(Week::now().to_string())));
    let Some(week) = week else { return };
    let (group, label) = what.parts();
    let file = week.join(format!("{group}.{label}"));
    let add = || {
        let file = fs::OpenOptions::new().append(true).create(true).open(&file);
        file.and_then(|mut f| f.write_all(b"."))
    };
    match fs::symlink_metadata(&file) {
        Ok(found) if found.is_file() && found.len() < MOST => drop(add()),
        // Full, or something that is not ours. Opening a named pipe would wait forever.
        Ok(_) => {}
        Err(_) if add().is_ok() => {}
        Err(_) => {
            if new_week(week).is_ok() {
                let _ = add();
            }
        }
    }
}

/// Counts a command and who started it. `hook` does this for `agent-hook`.
pub fn command(what: Command) {
    count(Count::Command(what));
    count(Count::Caller(caller()));
}

/// Counts the rules behind an error, each one once however many findings it has.
pub fn refused(error: &Error) {
    match error {
        Error::Rejected(_) | Error::Retry { .. } => each_rule(error.rules(), Count::Refused),
        Error::NothingStaged => count(Count::Refused(Rule::NothingStaged)),
        Error::Refused(_) => count(Count::Refused(Rule::GitRefused)),
        Error::NeedsApproval(_) => count(Count::Refused(Rule::NeedsPerson)),
        Error::Other(_) => count(Count::Refused(Rule::Other)),
    }
}

pub fn warned(found: &[Finding]) {
    each_rule(found.iter().map(|f| f.rule).collect(), Count::Warned);
}

fn each_rule(found: Vec<Rule>, what: fn(Rule) -> Count) {
    for rule in Rule::ALL {
        if found.contains(rule) {
            count(what(*rule));
        }
    }
}

/// Counts one answer of `agent-hook` and how long it took.
pub fn hook(seen: &Reviewed, took: Duration) {
    count(Count::Hook(match (&seen.answer, seen.refused) {
        (None, _) => Hook::Allowed,
        (Some(_), None) => Hook::Asked,
        (Some(_), Some(_)) => Hook::Refused,
    }));
    if let Some(rule) = seen.refused {
        count(Count::Refused(rule));
    }
    let agent = seen.caller.unwrap_or_else(caller);
    count(Count::Caller(match agent {
        Caller::NoAgent => Caller::OtherAgent,
        agent => agent,
    }));
    count(Count::HookTime(match took.as_millis() {
        0..10 => HookTime::Under10Ms,
        10..50 => HookTime::Under50Ms,
        50..200 => HookTime::Under200Ms,
        200..1000 => HookTime::Under1S,
        _ => HookTime::Over1S,
    }));
}

/// Leaves an empty file in the git folder, so the next commit counts as a retry.
pub fn commit_failed(repo: &Repo) {
    if store().is_ok() {
        let _ = repo.own_file("CZ_REFUSED").map(|p| fs::write(p, ""));
    }
}

pub fn commit_made(repo: &Repo) {
    if store().is_err() {
        return;
    }
    let Ok(mark) = repo.own_file("CZ_REFUSED") else {
        return;
    };
    let age = fs::metadata(&mark).and_then(|m| m.modified());
    let recent = age.is_ok_and(|t| t.elapsed().unwrap_or_default() < RETRY_WINDOW);
    let _ = fs::remove_file(mark);
    count(Count::Commit(match recent {
        true => Commit::AfterRetry,
        false => Commit::FirstTime,
    }));
}

/// Tells agents apart by the variables they set. The values are never kept.
/// The names come from the list in GitHub's own command, `internal/agents/detect.go`.
fn caller() -> Caller {
    let any = |names: &[&str]| {
        let set = |name: &&str| env::var_os(name).is_some_and(|v| !v.is_empty());
        names.iter().any(set)
    };
    match () {
        () if any(&["CODEX_SANDBOX", "CODEX_CI", "CODEX_THREAD_ID"]) => Caller::Codex,
        () if any(&["OPENCODE"]) => Caller::Opencode,
        () if any(&["CLAUDECODE"]) => Caller::Claude,
        () if any(&["PI_CODING_AGENT"]) => Caller::Pi,
        () if any(&["AI_AGENT", "GEMINI_CLI", "COPILOT_CLI", "CURSOR_AGENT"]) => Caller::OtherAgent,
        () => Caller::NoAgent,
    }
}

/// `name` is on, unless it is unset, empty, `0` or `false`.
fn is_on(name: &str) -> bool {
    env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

fn folder(variable: &str, fallback: &str) -> Option<PathBuf> {
    let set = env::var_os(variable).filter(|v| !v.is_empty());
    let dir = set.map(PathBuf::from).or_else(|| {
        // A home folder that does not exist belongs to a service account. Do not create it.
        let named = |name| env::var_os(name).filter(|v| !v.is_empty());
        let home = PathBuf::from(named("HOME").or_else(|| named("USERPROFILE"))?);
        home.is_dir().then(|| home.join(fallback))
    })?;
    // A relative path would put the counts inside a repo.
    dir.is_absolute().then(|| dir.join("cz-rs"))
}

/// The user's choices. A repo has no say: its `cz-rs.toml` has no such setting.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Keep counts on this machine.
    pub record: bool,
    /// Allow `cz-rs stats share send`.
    pub share: bool,
    /// Where to send. There is no built-in address.
    pub address: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            record: true,
            share: false,
            address: String::new(),
        }
    }
}

impl Settings {
    pub fn path() -> Result<PathBuf, String> {
        let dir = folder("XDG_CONFIG_HOME", ".config").ok_or("there is no home folder")?;
        Ok(dir.join("metrics.toml"))
    }

    pub fn load() -> Result<Self, String> {
        let path = Self::path()?;
        match fs::metadata(&path) {
            Ok(found) if !found.is_file() => return Err(crate::git::at(&path, "not a file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            _ => {}
        }
        let text = fs::read_to_string(&path).map_err(|e| crate::git::at(&path, e))?;
        toml::from_str(&text).map_err(|e| crate::git::at(&path, e.message()))
    }

    /// Whether the user allowed sharing and said where to.
    pub fn may_send(&self) -> bool {
        self.record && self.share && !self.address.is_empty()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path()?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| crate::git::at(dir, e))?;
        }
        let text = toml::to_string(self).expect("settings serialise");
        // Replaced in one step: a full disk must not empty the file and so undo an "off".
        // The real path, because the file may be a link into a dotfiles folder.
        let path = fs::canonicalize(&path).unwrap_or(path);
        let new = path.with_extension(format!("{}.tmp", std::process::id()));
        let done = fs::write(&new, text).and_then(|()| fs::rename(&new, &path));
        done.map_err(|e| {
            let _ = fs::remove_file(&new);
            crate::git::at(&path, e)
        })
    }
}

/// Why nothing may leave or be recorded now, whatever the user chose earlier.
pub fn forbidden() -> Option<&'static str> {
    let ci = ["CI", "TF_BUILD", "JENKINS_URL", "TEAMCITY_VERSION"];
    match () {
        () if is_on("DO_NOT_TRACK") => Some("DO_NOT_TRACK is set"),
        () if ci.iter().any(|name| is_on(name)) => Some("this is a CI machine"),
        () => None,
    }
}

/// The folder with the counts, or why nothing is recorded. Settings that cannot be read count
/// as off, because they may say so.
pub fn store() -> Result<PathBuf, String> {
    if let Some(why) = forbidden() {
        return Err(why.into());
    }
    if env::var_os(INSIDE).is_some() {
        return Err("the commit in progress is already counted".into());
    }
    if !Settings::load()?.record {
        return Err("you turned it off".into());
    }
    root()
}

fn root() -> Result<PathBuf, String> {
    let dir = folder("XDG_STATE_HOME", ".local/state").ok_or("there is no home folder")?;
    Ok(dir.join("metrics"))
}

/// Creates the folder for a week and deletes the weeks that are too old.
fn new_week(week: &Path) -> std::io::Result<()> {
    let mut create = fs::DirBuilder::new();
    create.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut create, 0o700);
    create.create(week)?;
    let kept: Vec<_> = Week::kept().map(|w| w.to_string()).collect();
    for entry in fs::read_dir(week.parent().unwrap_or(week))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let dated = name.len() == 10 && name.chars().all(|c| c.is_ascii_digit() || c == '-');
        if dated && !kept.contains(&name) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(())
}

/// A week, counted from the first Monday before 1970. Shown as the date of its Monday, in UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Week(u64);

impl Week {
    pub fn now() -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        // 1970 began on a Thursday, three days after a Monday.
        Self((since.map_or(0, |d| d.as_secs()) + 3 * 24 * 60 * 60) / WEEK)
    }

    pub fn last() -> Self {
        Self(Self::now().0.saturating_sub(1))
    }

    /// Oldest first.
    fn kept() -> impl Iterator<Item = Self> {
        let now = Self::now().0;
        (now.saturating_sub(WEEKS - 1)..=now).map(Self)
    }
}

impl fmt::Display for Week {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Days to a date, in years that start in March so the leap day comes last:
        // https://howardhinnant.github.io/date_algorithms.html#civil_from_days
        let days = self.0 * 7 + 719_468 - 3;
        let (era, day) = (days / 146_097, days % 146_097);
        let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day + 2) / 153;
        let date = day - (153 * month + 2) / 5 + 1;
        let (month, next) = if month < 10 {
            (month + 3, 0)
        } else {
            (month - 9, 1)
        };
        write!(f, "{:04}-{month:02}-{date:02}", era * 400 + year + next)
    }
}

impl Serialize for Week {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

/// Group, then label. Both can only be text from this file.
pub type Counts = BTreeMap<&'static str, BTreeMap<&'static str, u64>>;

#[derive(Clone, Debug, Serialize)]
pub struct Counted {
    pub week: Week,
    pub counts: Counts,
}

/// The exact counts of every week that has some, oldest first.
pub fn weeks() -> Result<Vec<Counted>, String> {
    let root = root()?;
    let read = |week| Counted {
        week,
        counts: read(&root, week),
    };
    let weeks = Week::kept().map(read);
    Ok(weeks.filter(|w| !w.counts.is_empty()).collect())
}

/// `weeks` as JSON, with what is switched on now.
pub fn export() -> Result<String, String> {
    let all = serde_json::json!({
        "counting": store().is_ok(),
        "sharing": Settings::load()?.may_send() && forbidden().is_none(),
        "weeks": weeks()?,
    });
    Ok(format!("{all:#}"))
}

/// Looks up known labels only, so a stray file in the folder is never read.
fn read(root: &Path, week: Week) -> Counts {
    let dir = root.join(week.to_string());
    let mut counts = Counts::new();
    if !dir.is_dir() {
        return counts;
    }
    for (group, label) in Count::all().map(Count::parts) {
        let found = fs::symlink_metadata(dir.join(format!("{group}.{label}")));
        if let Some(found) = found.ok().filter(|m| m.is_file() && m.len() > 0) {
            counts.entry(group).or_default().insert(label, found.len());
        }
    }
    counts
}

/// Deletes every count.
pub fn reset() -> Result<(), String> {
    let root = root()?;
    // Another process may add a file while this one deletes.
    let mut done = fs::remove_dir_all(&root);
    for _ in 0..3 {
        if done.is_ok() {
            break;
        }
        done = fs::remove_dir_all(&root);
    }
    match done {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(crate::git::at(&root, e)),
        _ => Ok(()),
    }
}

/// All that is ever sent. No field can hold text that is not in this program.
#[derive(Clone, Debug, Serialize)]
pub struct Payload {
    pub schema: u8,
    pub week: Week,
    pub version: &'static str,
    pub os: &'static str,
    /// Rounded down to 5, 10, 20, 50, 100 and so on. Smaller counts are left out.
    pub counts: Counts,
}

impl Payload {
    /// `None` when the week has too little to share.
    pub fn of(week: Week) -> Result<Option<Self>, String> {
        let mut counts = read(&root()?, week);
        for group in counts.values_mut() {
            group.retain(|_, n| {
                *n = rounded(*n);
                *n > 0
            });
        }
        counts.retain(|_, group| !group.is_empty());
        Ok((!counts.is_empty()).then_some(Self {
            schema: 1,
            week,
            version: env!("CARGO_PKG_VERSION"),
            os: match () {
                () if cfg!(target_os = "linux") => "linux",
                () if cfg!(target_os = "macos") => "macos",
                () if cfg!(target_os = "windows") => "windows",
                () => "other",
            },
            counts,
        }))
    }

    /// The exact bytes that `send` posts.
    pub fn text(&self) -> String {
        serde_json::to_string_pretty(self).expect("payload serialises")
    }
}

/// Rare counts and exact numbers could single a person out.
fn rounded(n: u64) -> u64 {
    let steps = (0..18).flat_map(|zeros| [1, 2, 5].map(|step| step * 10u64.pow(zeros)));
    let step = steps.take_while(|step| *step <= n).last().unwrap_or(0);
    if step < 5 {
        0
    } else {
        step
    }
}

/// Accepts `https`, and plain `http` only on this machine.
pub fn check_address(address: &str) -> Result<(), String> {
    let here = ["http://127.0.0.1", "http://localhost", "http://[::1]"];
    let here = here.iter().any(|host| {
        let rest = address.strip_prefix(host);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
    });
    let host = address.strip_prefix("https://");
    let secure = host.is_some_and(|host| !host.is_empty() && !host.starts_with('/'));
    // `@` can hide the real host, or hold a password.
    let plain = address.chars().all(|c| c.is_ascii_graphic()) && !address.contains(['@', '\\']);
    if plain && (here || secure) {
        Ok(())
    } else {
        Err("the address must start with https:// and hold no user name".into())
    }
}

/// Posts last week's counts to the user's address, once. `None` when there was nothing to send.
pub fn send() -> Result<Option<Payload>, String> {
    if let Some(why) = forbidden() {
        return Err(format!("nothing was sent: {why}"));
    }
    let settings = Settings::load()?;
    if !settings.record || !settings.share {
        return Err("nothing was sent: sharing is off".into());
    }
    if settings.address.is_empty() {
        return Err("nothing was sent: no address is set".into());
    }
    check_address(&settings.address)?;
    let Some(payload) = Payload::of(Week::last())? else {
        return Ok(None);
    };
    // Written first: when it cannot be written, the same week could be sent again and again.
    let mark = root()?.join(payload.week.to_string()).join("sent");
    match fs::File::create_new(&mark) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(None),
        made => made.map_err(|e| crate::git::at(&mark, e))?,
    };
    let sent = post(&settings.address, &payload.text());
    if sent.is_err() {
        let _ = fs::remove_file(&mark);
    }
    sent.map(|()| Some(payload))
}

fn post(address: &str, body: &str) -> Result<(), String> {
    let mut curl = Process::new("curl");
    // `--disable` must come first. It ignores the user's curl settings, which can hold a login.
    curl.args(["--disable", "--silent", "--show-error", "--globoff"])
        .args(["--max-time", "5", "--user-agent", "cz-rs"])
        .args(["--header", "Content-Type: application/json"])
        .args(["--data-binary", "@-", "--write-out", "%{http_code}"])
        .args(["--output", if cfg!(windows) { "NUL" } else { "/dev/null" }])
        .args(["--url", address])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = curl
        .spawn()
        .map_err(|e| format!("nothing was sent: cannot run curl: {e}"))?;
    // curl may exit before it reads; its own error is the useful one then.
    let _ = child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(body.as_bytes());
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let status = String::from_utf8_lossy(&out.stdout);
    match (out.status.success(), status.starts_with('2')) {
        (true, true) => Ok(()),
        (true, false) => Err(format!("the server answered {status}")),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn u3_labels_are_plain_and_unique() {
        let mut names: Vec<_> = Count::all().map(Count::parts).collect();
        let plain = |s: &str| {
            s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        assert!(names
            .iter()
            .all(|(group, label)| plain(group) && plain(label)));
        let total = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), total);
    }

    #[test]
    fn u5_a_week_is_the_date_of_its_monday() {
        assert_eq!(Week(0).to_string(), "1969-12-29");
        assert_eq!(Week(1).to_string(), "1970-01-05");
        // 2024-02-29 was a Thursday, 2000-02-28 and 2026-12-28 were Mondays.
        assert_eq!(
            Week((1_709_164_800 + 259_200) / WEEK).to_string(),
            "2024-02-26"
        );
        assert_eq!(
            Week((951_696_000 + 259_200) / WEEK).to_string(),
            "2000-02-28"
        );
        assert_eq!(
            Week((1_798_416_000 + 259_200) / WEEK).to_string(),
            "2026-12-28"
        );
    }

    #[test]
    fn u9_shared_counts_are_rounded_and_small_ones_left_out() {
        let pairs = [
            (0, 0),
            (4, 0),
            (5, 5),
            (9, 5),
            (10, 10),
            (49, 20),
            (50, 50),
            (999, 500),
        ];
        for (exact, shared) in pairs {
            assert_eq!(rounded(exact), shared, "{exact}");
        }
        assert_eq!(rounded(MOST), MOST);
    }

    #[test]
    fn u11_only_safe_addresses_are_accepted() {
        for good in [
            "https://example.com/v1",
            "http://127.0.0.1:8080/x",
            "http://localhost",
            "http://[::1]:9/",
        ] {
            assert!(check_address(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "https://",
            "https:///x",
            "http://example.com",
            "http://localhost.example.com",
            "http://localhost:80@example.com",
            "https://user:pass@example.com",
            "file:///etc/passwd",
            "--config=x",
            "https://example.com/a b",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
    }
}
