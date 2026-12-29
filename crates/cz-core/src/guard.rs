//! Decides whether a shell command an agent is about to run may touch git directly.
//! This is a guardrail: a script or alias can still call git, which the commit-msg hook covers.

use crate::metrics::Rule;
use std::{
    collections::HashMap,
    iter::Peekable,
    path::{Path, PathBuf},
    str::Chars,
};

pub(crate) const RECIPE: &str =
    "cz-rs commit --type <type> [--scope <scope>] --subject \"<what changed>\" [--body \"<why>\"]";
const PR: &str = "Open pull requests through cz-rs. Run: cz-rs pr --why \"<why>\" --tested \"<command and result>\" [--title \"<type>: <what>\"] [--base <branch>]";
const ISSUE: &str =
    "Open issues through cz-rs. Run: cz-rs issue bug --help, or cz-rs issue feature --help";
const KEEP_HOOKS: &str = "Hooks cannot be skipped. Remove the option that skips them.";
const UNDOES: Stop = Stop::Ask("removes the cz-rs hooks");
const EVERYWHERE: Stop = Stop::Ask("changes your settings for all repos");
const ONLY_USER: &str = "Only the user can do this. Ask them to run: cz-rs ";
/// A GraphQL request whose text is not in the command. `Plan::queries` says where it is.
pub(crate) const QUERY: Stop = Stop::Ask("runs a GraphQL query that cz-rs cannot read");
pub(crate) const PUSHES: Stop = Stop::Ask("pushes to a remote");
pub(crate) const OPENS_PR: Stop = Stop::Own("opens or changes a pull request");
const MAX_DEPTH: usize = 20;
/// Programs that run a command line of their own.
const SHELLS: &[&str] = &["eval", "bash", "sh", "zsh", "dash", "ksh"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Refused, with what to do instead.
    Deny(String),
    /// Allowed once a person agrees. Says what the command does.
    Ask(&'static str),
    /// Makes a commit, which needs a person only under some rules.
    Commit,
    /// A plain `git commit`. The hook lets it run where our git hooks check it, or where the repo
    /// never chose our rules. `review` knows no repo, so it refuses it. `plan` reads the message.
    Raw,
    /// Publishes through cz-rs, which shows the text and asks by itself.
    Own(&'static str),
    /// Different ones of the above in one command line, in order. Never a `Deny`.
    Several(Vec<Stop>),
}

impl From<&str> for Stop {
    fn from(reason: &str) -> Self {
        Self::Deny(reason.into())
    }
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Self::Deny(reason)
    }
}

/// Returns the reason to refuse a command outright, phrased as what to do instead.
pub fn inspect(command: &str) -> Option<String> {
    let parts = match review(command)? {
        Stop::Several(all) => all,
        one => vec![one],
    };
    parts.into_iter().find_map(|stop| match stop {
        Stop::Deny(reason) => Some(reason),
        _ => None,
    })
}

/// Decides about a whole command line. A refusal outranks a question.
pub fn review(command: &str) -> Option<Stop> {
    let asks_itself = |stop: &Stop| matches!(stop, Stop::Own(_));
    match stops(command)? {
        stop if stop.has_raw() => {
            let text = format!("{THROUGH_US}{RECIPE}");
            Some(plan(command).refusal(&text).into())
        }
        Stop::Several(all) => join(all.into_iter().filter(|s| !asks_itself(s)).collect()),
        one => Some(one).filter(|s| !asks_itself(s)),
    }
}

/// `review`, and also what cz-rs asks about by itself.
pub(crate) fn stops(command: &str) -> Option<Stop> {
    inspect_at(command, 0)
}

/// A `git push` in a command line.
#[derive(PartialEq)]
pub(crate) struct Push {
    /// The folder it runs in, seen from where the command line starts.
    pub dir: PathBuf,
    /// Everything after `push`.
    pub args: Vec<String>,
}

impl Stop {
    pub(crate) fn has_raw(&self) -> bool {
        self.has(&Self::Raw)
    }

    fn has(&self, stop: &Self) -> bool {
        match self {
            Self::Several(all) => all.contains(stop),
            one => one == stop,
        }
    }

    /// Refusals that a pause does not lift: they protect the hooks and the pause itself.
    pub(crate) fn is_lasting(&self) -> bool {
        let lasting = |r: &String| r.contains("Hooks cannot be skipped") || r.contains(ONLY_USER);
        matches!(self, Self::Deny(reason) if lasting(reason))
            || self.has(&UNDOES)
            || self.has(&EVERYWHERE)
    }
}

/// Names the rule behind a refusal, for the usage counts.
pub fn rule(reason: &str) -> Rule {
    let reason = reason.strip_prefix(NOTHING_RAN).unwrap_or(reason);
    let starts = [
        ("Commit through cz-rs", Rule::RawCommit),
        (PR, Rule::RawPr),
        (ISSUE, Rule::RawIssue),
        ("Hooks cannot be skipped", Rule::SkippedHooks),
        ("Force-push", Rule::ForcePush),
        ("reset --hard", Rule::ResetHard),
        ("clean -f", Rule::CleanForce),
        ("Only the user", Rule::NeedsPerson),
        ("This command is nested", Rule::TooNested),
        ("This also deletes ignored files", Rule::WorktreeRemove),
        ("branch -D", Rule::BranchDelete),
        ("This deletes saved work", Rule::StashDrop),
        ("--trust is for CI", Rule::JobsTrust),
    ];
    let known = starts.iter().find(|(start, _)| reason.starts_with(start));
    known.map_or(Rule::Other, |(_, rule)| *rule)
}

/// The refusal, or else each different thing once.
fn strictest(stops: impl Iterator<Item = Stop>) -> Option<Stop> {
    let mut found = Vec::new();
    let mut refused = None;
    for stop in stops {
        let parts = match stop {
            Stop::Deny(_) if stop.is_lasting() => return Some(stop),
            Stop::Deny(_) => {
                refused.get_or_insert(stop);
                continue;
            }
            Stop::Several(all) => all,
            one => vec![one],
        };
        for part in parts {
            if !found.contains(&part) {
                found.push(part);
            }
        }
    }
    refused.or_else(|| join(found))
}

fn join(mut found: Vec<Stop>) -> Option<Stop> {
    match found.len() {
        0 | 1 => found.pop(),
        _ => Some(Stop::Several(found)),
    }
}

fn inspect_at(command: &str, depth: usize) -> Option<Stop> {
    let mut parser = Parser::new(command, depth);
    let readable = depth < MAX_DEPTH && parser.list(None).is_some();
    if !readable {
        return Some("This command is nested too deeply to check. Split it up.".into());
    }
    let mut before: Option<&Simple> = None;
    let stop = strictest(parser.done.iter().filter_map(|command| {
        // `cat <<EOF | bash` runs the text that `cat` was given.
        let piped = before.replace(command).filter(|c| c.piped);
        inspect_one(command, piped.and_then(|c| c.heredoc.as_deref()), depth)
    }))?;
    let Stop::Deny(reason) = stop else {
        return Some(stop);
    };
    Some(if depth == 0 && is_chain(&parser.done) {
        format!("{NOTHING_RAN}{reason}").into()
    } else {
        reason.into()
    })
}

/// Agents assume an earlier `git add` in the same chain took effect, so a refusal says otherwise.
const NOTHING_RAN: &str = "Nothing ran, redo the other steps. ";

fn is_chain(all: &[Simple]) -> bool {
    all.iter().filter(|c| c.top).count() > 1
}

pub(crate) const THROUGH_US: &str = "Commit through cz-rs. Run: ";

/// What a command line with a commit does around it.
#[derive(Default)]
pub(crate) struct Plan {
    /// The message of each plain `git commit` that the text holds. `None` when an editor opens.
    pub messages: Vec<Option<String>>,
    /// The folders its guarded steps run in, seen from where it starts.
    pub places: Vec<PathBuf>,
    /// Whether a guarded step runs in a folder that the text does not say.
    pub unclear: bool,
    /// Empty when an earlier step may change the branch or the folder: what they push is only
    /// known when git runs the hook.
    pub pushes: Vec<Push>,
    /// Whether an edited `cz-rs.toml` that is not staged yet can end up in the commit.
    pub takes_rules: bool,
    /// Whether a step before a commit writes `cz-rs.toml`. Reading it does not count.
    pub edits_rules: bool,
    /// Where the text of each `QUERY` is: a file, or `None` when that is not known.
    pub queries: Vec<Option<String>>,
    /// What its publishing steps name that can be a file, seen from where it starts.
    pub files: Vec<PathBuf>,
    /// Whether a step can switch the git hooks off.
    pub hooks_off: bool,
    /// Whether a step so far may have changed the branch, or `cz-rs.toml`.
    moved: bool,
    edited: bool,
    /// Whether it has more than one step.
    pub chained: bool,
}

impl Plan {
    pub fn refusal(&self, reason: &str) -> String {
        let start = if self.chained { NOTHING_RAN } else { "" };
        format!("{start}{reason}")
    }

    /// Notes where a guarded step runs.
    fn visit(&mut self, place: Option<PathBuf>) {
        match place {
            Some(place) if self.places.contains(&place) => {}
            Some(place) if self.places.len() < MAX_PLACES => self.places.push(place),
            _ => self.unclear = true,
        }
    }

    /// Notes the words of a step in this folder that can name a file.
    fn name<'a>(&mut self, dir: Option<&PathBuf>, words: impl Iterator<Item = &'a String>) {
        let dir = dir.map_or(Path::new(""), PathBuf::as_path);
        let files = words.map(|word| named_file(word)).filter(|f| is_place(f));
        let files = files.map(|file| enter(dir, Path::new(file)));
        self.files.extend(files.take(MAX_FILES - self.files.len()));
    }
}

/// Reads a command line that `stops` found something in. When in doubt it says true.
pub(crate) fn plan(command: &str) -> Plan {
    let mut plan = Plan::default();
    read_plan(command, Some(PathBuf::new()), 0, &mut plan);
    if plan.moved {
        plan.pushes.clear();
    }
    plan
}

/// Adds what a command line does that starts in this folder.
fn read_plan(command: &str, start: Option<PathBuf>, depth: usize, plan: &mut Plan) {
    let mut parser = Parser::new(command, depth);
    if depth >= MAX_DEPTH || parser.list(None).is_none() {
        plan.unclear = true;
        return;
    }
    if depth == 0 {
        plan.chained = is_chain(&parser.done);
    }
    // Where each shell is after its last `cd`. `None` once that is unclear.
    let mut dirs: Vec<Option<Option<PathBuf>>> = vec![None; parser.outer.len()];
    dirs[0] = Some(start);
    let mut texts = Texts::default();
    let mut before: Option<&Simple> = None;
    // A variable that names another repo stays set.
    let mut elsewhere = false;
    for (at, command) in parser.done.iter().enumerate() {
        let piped = before.replace(command).filter(|c| c.piped);
        let last = at.checked_sub(1).map(|at| &parser.done[at]);
        let written = command
            .heredoc
            .as_deref()
            .filter(|_| command.words == ["cat"]);
        for file in &command.writes {
            texts.set(file, written);
        }
        let words = unwrap(&command.words).unwrap_or_default();
        let wrappers = &command.words[..command.words.len() - words.len()];
        let name = words.first().map_or("", |word| program(word));
        let args = words.get(1..).unwrap_or_default();
        let names_repo = |w: &String| w.starts_with("GIT_DIR=") || w.starts_with("GIT_WORK_TREE=");
        plan.hooks_off |= switches_hooks_off(name, args, command);
        if name.is_empty() || name == "export" {
            elsewhere |= command.words.iter().any(names_repo);
            for (name, text) in command.words.iter().filter_map(|w| w.split_once('=')) {
                texts.set(name, Some(text));
            }
            continue;
        }
        let mut shell = command.shell;
        while dirs[shell].is_none() {
            shell = parser.outer[shell];
        }
        let moves = |w: &String| names_repo(w) || w == "-C" || w.starts_with("--chdir");
        let known = !elsewhere && !wrappers.iter().any(moves);
        let dir = dirs[shell].clone().flatten().filter(|_| known);
        let given = piped.and_then(|c| c.heredoc.as_deref());
        plan.edited |= writes(name, args, command, "cz-rs.toml");
        if name == "cat" && (command.piped || !command.top) {
            plan.name(dir.as_ref(), args.iter());
        }
        if SHELLS.contains(&name) {
            plan.takes_rules = true;
            let joined;
            let text = match shell_script(args) {
                _ if name == "eval" => {
                    joined = args.join(" ");
                    Some(joined.as_str())
                }
                Script::Text(text) => Some(text),
                Script::Stdin => command.heredoc.as_deref().or(given),
                Script::File => None,
            };
            if let Some(text) = text {
                read_plan(text, dir, depth + 1, plan);
            }
            continue;
        }
        let git = match name {
            "git" | "cz-rs" => Git::read(args, name != "git"),
            _ => None,
        };
        let place = match &git {
            // It runs in every submodule.
            Some(git) if git.sub == "submodule" => None,
            Some(git) => git.to.as_ref().and_then(|to| {
                let mut to = to.iter();
                to.try_fold(dir.clone()?, |dir, to| texts.enter(&dir, to))
            }),
            None => dir.clone(),
        };
        let stop = inspect_one(command, given, 0);
        if stop.is_some() {
            if git.is_none() {
                plan.name(place.as_ref(), args.iter().chain(&command.reads));
            }
            plan.visit(place.clone());
        }
        if stop == Some(QUERY) {
            let file = match query(args) {
                Query::File(file) => Some(file),
                Query::Stdin => command.reads.as_deref().or(piped.and_then(shown)),
                Query::Variable(name) => match texts.get(name) {
                    Some(Some(text)) if !mutates(text) => continue,
                    _ => None,
                },
                // What stands inside `"$(...)"` was read just before.
                _ => last.and_then(shown),
            };
            match file.map(|file| (file, texts.get(file))) {
                Some((_, Some(Some(text)))) if !mutates(text) => {}
                Some((file, None)) => plan.queries.push(Some(file.into())),
                _ => plan.queries.push(None),
            }
        }
        match name {
            "cd" | "pushd" => {
                let options = ["-P", "-L", "--"];
                let mut to = args.iter().skip_while(|a| options.contains(&a.as_str()));
                let top = ["git", "rev-parse", "--show-toplevel"];
                let to = match (to.next(), to.next()) {
                    // The same repo.
                    (Some(to), None) if to == "$()" && last.is_some_and(|c| c.words == top) => dir,
                    (Some(to), None) => dir.and_then(|dir| texts.enter(&dir, to)),
                    _ => None,
                };
                dirs[command.shell] = Some(to);
            }
            "popd" => dirs[command.shell] = Some(None),
            "find" => plan.takes_rules = true,
            _ => {}
        }
        let Some(git) = git else {
            continue;
        };
        let ours = name != "git";
        match git.sub {
            "switch" | "checkout" | "branch" | "rebase" | "merge" => plan.moved = true,
            "push" => {
                let args = git.given.to_vec();
                match place.map(|dir| Push { dir, args }) {
                    Some(push) if plan.pushes.contains(&push) => {}
                    Some(push) if plan.pushes.len() < MAX_PUSHES => plan.pushes.push(push),
                    _ => plan.unclear = true,
                }
            }
            _ => {}
        }
        match git.sub {
            "commit" => plan.edits_rules |= plan.edited,
            "status" | "diff" | "log" | "show" | "push" | "fetch" | "branch" | "rev-parse" => {
                continue
            }
            "add" => {
                let harmless = ["--", "-v", "-f", "--verbose", "--force"];
                let takes = |a: &String| {
                    !harmless.contains(&a.as_str()) && (a.starts_with('-') || may_hold_rules(a))
                };
                plan.takes_rules |= git.given.iter().any(takes);
                continue;
            }
            _ => {
                plan.takes_rules |= !ours;
                continue;
            }
        }
        if ours && git.only_dir {
            let split = git.given.iter().position(|a| a == "--");
            let (own, rest) = git.given.split_at(split.unwrap_or(git.given.len()));
            let all = |a: &String| a == "--all" || a == "--retry";
            plan.takes_rules |= own.iter().any(all) || has_short("commit", own, 'a');
            plan.takes_rules |= CommitArgs::read(rest.get(1..).unwrap_or_default()).takes;
            continue;
        }
        let commit = CommitArgs::read(git.given);
        plan.takes_rules |= commit.takes;
        if git.given.iter().any(|a| a == "--no-edit") {
            continue;
        }
        // A message that the text does not hold is left to the git hook.
        match commit.message(command.heredoc.as_deref().or(given)) {
            None if commit.opens_editor() => plan.messages.push(None),
            None => {}
            text => plan.messages.push(text),
        }
    }
}

/// What a command line puts into files and variables, or `None` where the text does not say.
#[derive(Default)]
struct Texts<'a>(HashMap<&'a str, Option<&'a str>>);

impl<'a> Texts<'a> {
    fn get(&self, name: &str) -> Option<Option<&'a str>> {
        self.0.get(name).copied()
    }

    /// Which of two texts counts can depend on what happens, so then none is known.
    fn set(&mut self, name: &'a str, text: Option<&'a str>) {
        let known = self.0.insert(name, text).is_none();
        if !known {
            self.0.insert(name, None);
        }
    }

    /// The folder after `cd <to>`, where `to` can start with a variable that is known here.
    fn enter(&self, dir: &Path, to: &str) -> Option<PathBuf> {
        let to = match to.strip_prefix('$') {
            None => to.to_string(),
            Some(rest) => {
                let end = |c: char| !c.is_ascii_alphanumeric() && c != '_';
                let (name, rest) = match rest.strip_prefix('{') {
                    Some(rest) => rest.split_once('}')?,
                    None => rest.split_at(rest.find(end).unwrap_or(rest.len())),
                };
                let value = match name {
                    "PWD" => ".",
                    "HOME" => "~",
                    name => self.get(name)??,
                };
                format!("{value}{rest}")
            }
        };
        let to = Some(to).filter(|to| is_place(to))?;
        Some(enter(dir, Path::new(&to))).filter(|to| to.as_os_str().len() < MAX_PATH)
    }
}

/// The file that an argument can name: `n.md`, `--notes-file=n.md`, `body=@n.md`, `app.zip#Label`.
fn named_file(arg: &str) -> &str {
    let text = arg.split_once('=').map_or(arg, |(_, value)| value);
    let text = text.strip_prefix("-F").unwrap_or(text);
    let text = text.strip_prefix('@').unwrap_or(text);
    text.split('#').next().unwrap_or_default()
}

/// The file that a plain `cat` prints.
fn shown(command: &Simple) -> Option<&str> {
    match command.words.as_slice() {
        [cat, file] if cat == "cat" => Some(file),
        _ => None,
    }
}

/// Whether a step can switch the git hooks off before a commit.
fn switches_hooks_off(name: &str, args: &[String], command: &Simple) -> bool {
    let settings = ["GIT_CONFIG", "HUSKY=", "LEFTHOOK="];
    let git = |sub| Git::read(args, name != "git").is_some_and(|git| git.sub == sub);
    let key = |a: &String| a.to_lowercase().starts_with("core.hookspath");
    // `git config core.hooksPath` only shows the value.
    let sets = || !args.last().is_some_and(key) || args.iter().any(|a| a.contains("unset"));
    command
        .words
        .iter()
        .any(|word| settings.iter().any(|s| word.starts_with(s)))
        || writes(name, args, command, ".git/hooks")
        || match name {
            "git" => args.iter().any(key) && git("config") && sets(),
            "cz-rs" => args.iter().any(|a| a == "--undo") && git("setup"),
            _ => false,
        }
}

/// Whether a step writes a file with this in its path.
fn writes(name: &str, args: &[String], command: &Simple, file: &str) -> bool {
    let names = |text: &String| text.contains(file);
    let option = |start: &str| args.iter().any(|a| a.starts_with(start));
    let writer = match name {
        "sed" => option("-i") || option("--in-place"),
        "tee" | "cp" | "mv" | "install" | "ln" | "patch" => true,
        "rm" | "chmod" => true,
        "git" => args.iter().any(|a| a == "checkout" || a == "restore"),
        // What a script does with the file is not known.
        "eval" | "bash" | "sh" | "zsh" | "dash" | "ksh" => true,
        _ => ["python", "node", "ruby", "perl"]
            .iter()
            .any(|p| name.starts_with(p)),
    };
    let mut told = args.iter().chain(&command.heredoc);
    command.writes.iter().any(names) || (writer && told.any(names))
}

/// Longer paths come from repeated input, not from people.
const MAX_PATH: usize = 1000;
/// Files that one approval covers.
const MAX_FILES: usize = 100;
/// Each push costs a few git processes.
const MAX_PUSHES: usize = 20;
/// Checking a folder costs a few git processes.
const MAX_PLACES: usize = 4;

/// A folder that the shell does not compute.
fn is_place(path: &str) -> bool {
    path == "~" || is_plain_path(path.strip_prefix("~/").unwrap_or(path))
}

fn enter(dir: &Path, to: &Path) -> PathBuf {
    match to.starts_with("~") {
        true => to.into(),
        // Joining nothing would add a slash.
        false if to.as_os_str().is_empty() => dir.into(),
        false => dir.join(to),
    }
}

/// A path that the shell does not change.
fn is_plain_path(path: &str) -> bool {
    !path.is_empty() && !path.starts_with(['-', '~']) && !path.contains(['$', '*', '?', '[', '`'])
}

/// Whether a path given to git can stand for the `cz-rs.toml` at the top.
fn may_hold_rules(path: &str) -> bool {
    path.contains("cz-rs.toml")
        || !is_plain_path(path)
        || path.contains(':')
        || path.starts_with('/')
        || path.split('/').any(|part| part == "..")
        || path.split('/').all(|part| part.is_empty() || part == ".")
}

/// The options of `git commit` that matter here.
#[derive(Default)]
struct CommitArgs {
    messages: Vec<String>,
    /// The message comes from stdin.
    stdin: bool,
    /// The message comes from somewhere else, such as a file or another commit.
    elsewhere: bool,
    /// It commits more than what is staged, and that can include `cz-rs.toml`.
    takes: bool,
}

impl CommitArgs {
    fn read(args: &[String]) -> Self {
        const VALUED: &[&str] = &[
            "--author",
            "--cleanup",
            "--date",
            "--fixup",
            "--reedit-message",
            "--reuse-message",
            "--squash",
            "--template",
            "--trailer",
        ];
        const TAKING: &[&str] = &[
            "--all",
            "--include",
            "--interactive",
            "--only",
            "--patch",
            "--pathspec-from-file",
        ];
        let mut found = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                found.takes |= args.any(|a| may_hold_rules(a));
                break;
            }
            if arg.starts_with("--") {
                let (name, value) = match arg.split_once('=') {
                    Some((name, value)) => (name, Some(value.to_string())),
                    None => (arg.as_str(), None),
                };
                // Git also accepts the start of a long option.
                found.takes |= name.len() > 3 && TAKING.iter().any(|t| t.starts_with(name));
                match name {
                    "--message" => found
                        .messages
                        .extend(value.or_else(|| args.next().cloned())),
                    "--file" => found.file(value.or_else(|| args.next().cloned())),
                    _ if VALUED.contains(&name) => {
                        found.elsewhere |=
                            !["--author", "--cleanup", "--date", "--trailer"].contains(&name);
                        if value.is_none() {
                            args.next();
                        }
                    }
                    _ => {}
                }
            } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty()) {
                for (at, c) in cluster.char_indices() {
                    let rest = &cluster[at + c.len_utf8()..];
                    let mut value = || match rest {
                        "" => args.next().cloned(),
                        text => Some(text.to_string()),
                    };
                    match c {
                        'a' | 'i' | 'o' | 'p' => found.takes = true,
                        'm' => found.messages.extend(value()),
                        'F' => found.file(value()),
                        'C' | 'c' | 't' => {
                            value();
                            found.elsewhere = true;
                        }
                        _ => {}
                    }
                    if "mFCctuS".contains(c) {
                        break;
                    }
                }
            } else {
                found.takes |= may_hold_rules(arg);
            }
        }
        found
    }

    fn file(&mut self, name: Option<String>) {
        match name.as_deref() {
            Some("-") => self.stdin = true,
            _ => self.elsewhere = true,
        }
    }

    fn opens_editor(&self) -> bool {
        self.messages.is_empty() && !self.stdin && !self.elsewhere
    }

    fn message(&self, heredoc: Option<&str>) -> Option<String> {
        let text = match (self.stdin, self.elsewhere) {
            (_, true) => return None,
            (true, _) if !self.messages.is_empty() => return None,
            (true, _) => heredoc?.to_string(),
            _ => self.messages.join("\n\n"),
        };
        let text = text.trim();
        // A variable: its value is not in the command.
        let known = !text.starts_with('$') && !text.contains("$()");
        (!text.is_empty() && known).then(|| text.into())
    }
}

/// A git command line, split at its command.
struct Git<'a> {
    sub: &'a str,
    /// What follows the command.
    given: &'a [String],
    /// No global option but `-C`.
    only_dir: bool,
    /// The folders of `-C`. `None` when another option names the repo.
    to: Option<Vec<&'a str>>,
    /// `-c core.hooksPath=...` puts other hooks, or none, in the place of ours.
    other_hooks: bool,
}

impl<'a> Git<'a> {
    fn read(args: &'a [String], ours: bool) -> Option<Self> {
        let mut i = 0;
        let mut only_dir = true;
        let mut to = Some(Vec::new());
        let mut other_hooks = false;
        while let Some(arg) = args.get(i).filter(|a| a.starts_with('-')) {
            if ours && only_dir && is_commit_option(arg) {
                let (sub, given) = ("commit", &args[i..]);
                return Some(Self {
                    sub,
                    given,
                    only_dir,
                    to,
                    other_hooks,
                });
            }
            let valued = ["-C", "-c", "--git-dir", "--work-tree", "--namespace"];
            only_dir &= arg == "-C";
            if arg == "-C" {
                if let (Some(to), Some(dir)) = (&mut to, args.get(i + 1)) {
                    to.push(dir.as_str());
                }
            } else if arg == "-c" {
                let key = args.get(i + 1).and_then(|a| a.split('=').next());
                other_hooks |= key.is_some_and(|k| k.eq_ignore_ascii_case("core.hooksPath"));
            } else if arg.starts_with("--git-dir") || arg.starts_with("--work-tree") {
                to = None;
            }
            i += if valued.contains(&arg.as_str()) { 2 } else { 1 };
        }
        let sub = args.get(i)?;
        let given = &args[i + 1..];
        Some(Self {
            sub,
            given,
            only_dir,
            to,
            other_hooks,
        })
    }
}

struct Simple {
    words: Vec<String>,
    /// The text it is given, or what `echo` prints.
    heredoc: Option<String>,
    /// False for a command inside `$(...)`.
    top: bool,
    /// The files its output is sent to.
    writes: Vec<String>,
    /// The file it reads with `<`.
    reads: Option<String>,
    /// The next command reads what this one prints.
    piped: bool,
    /// The shell it runs in: `(...)` and `$(...)` start one, and a `cd` ends with it.
    shell: usize,
}

/// Finds the simple commands in shell text. It understands quoting, substitution, comments,
/// redirection and heredocs, and expands nothing.
struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    done: Vec<Simple>,
    depth: usize,
    quoted: usize,
    shell: usize,
    /// For each shell, the one that started it.
    outer: Vec<usize>,
}

/// A heredoc's end marker, and the index of the command it feeds once that is known.
type Heredoc = (String, Option<usize>);

impl<'a> Parser<'a> {
    fn new(text: &'a str, depth: usize) -> Self {
        Self {
            chars: text.chars().peekable(),
            done: Vec::new(),
            depth,
            quoted: 0,
            shell: 0,
            outer: Vec::new(),
        }
    }

    /// Reads commands up to `end`. Returns `None` when nesting is too deep.
    fn list(&mut self, end: Option<char>) -> Option<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let outer = std::mem::replace(&mut self.shell, self.outer.len());
        self.outer.push(outer);
        let mut words = Vec::new();
        let mut word: Option<String> = None;
        let mut heredocs: Vec<Heredoc> = Vec::new();
        while let Some(c) = self.chars.next() {
            if Some(c) == end {
                break;
            }
            match c {
                '\'' => {
                    let w = word.get_or_insert_with(String::new);
                    w.extend(self.chars.by_ref().take_while(|&c| c != '\''));
                }
                '$' if self.chars.peek() == Some(&'\'') => {
                    // `$'...'` is the one single-quoted form with escapes.
                    self.chars.next();
                    let w = word.get_or_insert_with(String::new);
                    while let Some(c) = self.chars.next().filter(|&c| c != '\'') {
                        if c == '\\' {
                            w.extend(self.chars.next());
                        } else {
                            w.push(c);
                        }
                    }
                }
                '"' => self.double_quoted(word.get_or_insert_with(String::new))?,
                '\\' => match self.chars.next() {
                    Some('\n') | None => {}
                    Some(c) => word.get_or_insert_with(String::new).push(c),
                },
                '$' if self.chars.peek() == Some(&'(') => {
                    word.get_or_insert_with(String::new).push_str("$()");
                    self.substitution()?;
                }
                '`' => {
                    word.get_or_insert_with(String::new).push_str("$()");
                    self.nested('`')?;
                }
                '#' if word.is_none() => while self.chars.next_if(|&c| c != '\n').is_some() {},
                '<' | '>' => {
                    // `2>` is one operator; in `x>` the word ends first.
                    if !word
                        .as_ref()
                        .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                    {
                        words.extend(word.take());
                    }
                    let operator = word.get_or_insert_with(String::new);
                    operator.push(c);
                    while let Some(c) = self.chars.next_if(|c| "<>&|".contains(*c)) {
                        operator.push(c);
                    }
                    if operator.ends_with("<<") && !operator.ends_with("<<<") {
                        word = None;
                        heredocs.push((self.heredoc_end(), None));
                    } else if self.chars.next_if_eq(&'(').is_some() {
                        self.nested(')')?;
                    }
                }
                '&' if self.chars.peek() == Some(&'>') => {
                    words.extend(word.take());
                    word = Some("&".into());
                }
                ' ' | '\t' | '\r' => words.extend(word.take()),
                '\n' | ';' | '&' | '|' | '(' | ')' => {
                    words.extend(word.take());
                    self.finish(&mut words, &mut heredocs);
                    if c == '|' && self.chars.next_if_eq(&'|').is_none() {
                        if let Some(last) = self.done.last_mut() {
                            last.piped = true;
                        }
                    }
                    if c == '(' {
                        self.list(Some(')'))?;
                    }
                    if c == '\n' {
                        self.read_heredocs(&mut heredocs);
                    }
                }
                c => word.get_or_insert_with(String::new).push(c),
            }
        }
        words.extend(word);
        self.finish(&mut words, &mut heredocs);
        self.shell = outer;
        self.depth -= 1;
        Some(())
    }

    fn finish(&mut self, all: &mut Vec<String>, heredocs: &mut [Heredoc]) {
        let (mut words, mut writes, mut reads, mut given) = (Vec::new(), Vec::new(), None, None);
        for (operator, word) in split_redirects(std::mem::take(all)) {
            match operator {
                "" => words.push(word),
                "<" => reads = Some(word),
                "<<<" => given = Some(word),
                _ => writes.push(word),
            }
        }
        if words.is_empty() {
            // `$(<file)` prints a file, as `$(cat file)` does.
            let Some(file) = reads.take() else {
                return;
            };
            words = vec!["cat".into(), file];
        }
        // Those without a command are the newest, so one line full of heredocs stays cheap.
        for (_, owner) in heredocs.iter_mut().rev().take_while(|h| h.1.is_none()) {
            *owner = Some(self.done.len());
        }
        self.done.push(Simple {
            heredoc: given.or_else(|| printed(&words)),
            words,
            writes,
            reads,
            top: self.quoted == 0,
            piped: false,
            shell: self.shell,
        });
    }

    fn double_quoted(&mut self, word: &mut String) -> Option<()> {
        while let Some(c) = self.chars.next() {
            match c {
                '"' => break,
                '\\' => match self.chars.next() {
                    Some('\n') | None => {}
                    Some(c @ ('$' | '`' | '"' | '\\')) => word.push(c),
                    // Kept before anything else, as in a Windows path.
                    Some(c) => word.extend(['\\', c]),
                },
                '$' if self.chars.peek() == Some(&'(') => {
                    let from = self.done.len();
                    self.substitution()?;
                    let known = word.len();
                    // `"$(cat <<EOF ...)"` is how agents write a text of several lines.
                    if let Some(
                        [Simple {
                            words,
                            heredoc: Some(text),
                            ..
                        }],
                    ) = self.done.get(from..)
                    {
                        if *words == ["cat"] {
                            word.push_str(text.trim_end_matches('\n'));
                        }
                    }
                    if word.len() == known {
                        word.push_str("$()");
                    }
                }
                '`' => {
                    word.push_str("$()");
                    self.nested('`')?;
                }
                c => word.push(c),
            }
        }
        Some(())
    }

    /// Reads from the `(` of `$(...)`, or skips the arithmetic of `$((...))`.
    fn substitution(&mut self) -> Option<()> {
        self.chars.next();
        if self.chars.next_if_eq(&'(').is_none() {
            return self.nested(')');
        }
        let mut open = 2;
        while open > 0 {
            match self.chars.next() {
                Some('(') => open += 1,
                Some(')') => open -= 1,
                Some(_) => {}
                None => break,
            }
        }
        Some(())
    }

    fn nested(&mut self, end: char) -> Option<()> {
        self.quoted += 1;
        self.list(Some(end))?;
        self.quoted -= 1;
        Some(())
    }

    fn heredoc_end(&mut self) -> String {
        self.chars.next_if_eq(&'-');
        while self.chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
        let mut end = String::new();
        let inside = |c: &char| !c.is_whitespace() && !";&|<>()".contains(*c);
        while let Some(c) = self.chars.next_if(inside) {
            if !"'\"\\".contains(c) {
                end.push(c);
            }
        }
        end
    }

    fn read_heredocs(&mut self, heredocs: &mut Vec<Heredoc>) {
        for (end, owner) in heredocs.drain(..) {
            let mut body = String::new();
            while self.chars.peek().is_some() {
                let line: String = self.chars.by_ref().take_while(|&c| c != '\n').collect();
                if line.trim_start_matches('\t') == end {
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            if let Some(owner) = owner {
                self.done[owner].heredoc = Some(body);
            }
        }
    }
}

/// The words of a command, each after the `<`, `<<<` or `>` that it belongs to.
fn split_redirects(words: Vec<String>) -> Vec<(&'static str, String)> {
    let mut all = Vec::new();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        let operator = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        let kind = match operator {
            o if o.starts_with("<<<") => "<<<",
            o if o.starts_with('<') => "<",
            o if o.starts_with('>') => ">",
            _ => {
                all.push(("", word));
                continue;
            }
        };
        let file = match operator.trim_start_matches(['<', '>', '&', '|']) {
            "" => words.next(),
            file => Some(file.to_string()),
        };
        all.extend(file.map(|file| (kind, file)));
    }
    all
}

/// What `echo` or `printf` prints, near enough to find a command in it.
fn printed(words: &[String]) -> Option<String> {
    let (name, args) = words.split_first()?;
    if name != "echo" && name != "printf" {
        return None;
    }
    let args = args.iter().skip_while(|a| a.starts_with('-'));
    let args: Vec<_> = args.map(String::as_str).collect();
    Some(args.join(" ").replace("\\n", "\n"))
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Skips keywords, assignments and wrappers such as `timeout 5` to reach the real program.
fn unwrap(mut words: &[String]) -> Option<&[String]> {
    loop {
        let first = words.first()?;
        if is_assignment(first) {
            words = &words[1..];
            continue;
        }
        // Options that take a separate value, then how many operands come before the program.
        let (valued, operands): (&[&str], usize) = match program(first) {
            "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{" => (&[], 0),
            "builtin" | "nohup" | "setsid" => (&[], 0),
            // Output filter for agents: `rtk git ...` and `rtk proxy git ...` run git.
            "rtk" if words.get(1).is_some_and(|w| w == "proxy") => (&[], 1),
            "rtk" => (&[], 0),
            "command" if words.get(1).is_some_and(|w| w == "-v" || w == "-V") => return None,
            "command" => (&[], 0),
            "function" => (&[], 1),
            "exec" => (&["-a"], 0),
            "time" => (&["-f", "-o"], 0),
            "sudo" => (
                &["-u", "-g", "-h", "-p", "-C", "-T", "--user", "--group"],
                0,
            ),
            "npx" => (&["-p", "--package"], 0),
            "uv" | "poetry" if words.get(1).is_some_and(|w| w == "run") => {
                words = &words[1..];
                (
                    &[
                        "--with",
                        "--python",
                        "-p",
                        "--extra",
                        "--group",
                        "--env-file",
                        "--project",
                        "--directory",
                    ],
                    0,
                )
            }
            "mise" if words.get(1).is_some_and(|w| w == "exec" || w == "x") => {
                words = &words[words.iter().position(|w| w == "--")?..];
                (&[], 0)
            }
            "env" => (&["-u", "-C", "-S"], 0),
            "nice" => (&["-n"], 0),
            "ionice" => (&["-c", "-n"], 0),
            "stdbuf" => (&["-i", "-o", "-e"], 0),
            "xargs" => (
                &[
                    "-n",
                    "-P",
                    "-I",
                    "-L",
                    "-d",
                    "-s",
                    "-a",
                    "--max-args",
                    "--max-procs",
                    "--delimiter",
                    "--arg-file",
                ],
                0,
            ),
            "systemd-run" => (&["-p", "-u"], 0),
            "timeout" => (&["-s", "-k", "--signal", "--kill-after"], 1),
            "taskset" => (&[], 1),
            "flock" => (&["-w", "-E"], 1),
            _ => return Some(words),
        };
        words = &words[1..];
        while let Some(flag) = words.first().filter(|w| w.starts_with('-')) {
            let skip = if valued.contains(&flag.as_str()) {
                2
            } else {
                1
            };
            words = words.get(skip..)?;
        }
        words = words.get(operands..)?;
    }
}

fn inspect_one(command: &Simple, piped: Option<&str>, depth: usize) -> Option<Stop> {
    let words = unwrap(&command.words)?;
    if program(&words[0]) != "find" {
        return inspect_program(words, command.heredoc.as_deref().or(piped), depth);
    }
    // `find` runs what follows each `-exec`. Splitting once keeps very long commands cheap.
    let runs = |a: &String| matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir");
    let commands = words.split(runs).skip(1).filter_map(unwrap);
    strictest(commands.filter_map(|words| inspect_program(words, None, depth)))
}

fn inspect_program(words: &[String], heredoc: Option<&str>, depth: usize) -> Option<Stop> {
    let args = &words[1..];
    let name = program(&words[0]);
    if let Some(program) = HOST_PROGRAMS.iter().find(|p| p.name == name) {
        return inspect_host(program, args);
    }
    match name {
        "eval" => inspect_at(&args.join(" "), depth + 1),
        "bash" | "sh" | "zsh" | "dash" | "ksh" => match shell_script(args) {
            Script::Text(text) => inspect_at(text, depth + 1),
            Script::Stdin => inspect_at(heredoc?, depth + 1),
            Script::File => None,
        },
        "git" => inspect_git(args, false, depth),
        "cz-rs" => inspect_git(args, true, depth),
        // Commitizen commits through git, so our git hooks check what it does.
        "cz" if args.iter().any(|a| a == "--no-verify") => Some(KEEP_HOOKS.into()),
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "poetry" | "uv" | "hatch"
            if publishes(args) =>
        {
            Some(Stop::Ask("publishes a package"))
        }
        "twine" if args.first()? == "upload" && !asks_help(args) => {
            Some(Stop::Ask("publishes a package"))
        }
        "helm" | "gem" if args.first()? == "push" && !asks_help(args) => {
            Some(Stop::Ask("publishes a package"))
        }
        "docker" | "podman" | "docker-compose" if publishes_image(args) => {
            Some(Stop::Ask("publishes an image"))
        }
        _ if name.starts_with("python") && args.first()? == "-m" && args.get(1)? == "twine" => {
            inspect_program(&args[1..], None, depth)
        }
        _ => None,
    }
}

fn asks_help(args: &[String]) -> bool {
    args.iter().any(|a| a == "--help" || a == "-h")
}

/// Whether a container program was asked to push.
fn publishes_image(args: &[String]) -> bool {
    let valued = [
        "--context",
        "-c",
        "--host",
        "-H",
        "--config",
        "--log-level",
        "-l",
        "--file",
        "-f",
        "--project-name",
        "-p",
        "--project-directory",
        "--profile",
        "--env-file",
    ];
    let mut words = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next().filter(|_| words.len() < 2) {
        if valued.contains(&arg.as_str()) {
            rest.next();
        } else if !arg.starts_with('-') {
            words.push(arg.as_str());
        }
    }
    let pushes = || args.iter().any(|a| a == "--push" || a == "--push=true");
    let harmless = asks_help(args) || args.iter().any(|a| a == "--dry-run");
    !harmless
        && match words[..] {
            ["push", ..] | ["image" | "manifest" | "compose", "push"] => true,
            ["build" | "buildx", ..] | ["image" | "compose", "build"] => pushes(),
            _ => false,
        }
}

/// Whether a package manager was asked to publish for real.
fn publishes(args: &[String]) -> bool {
    let harmless = ["--dry-run", "--help", "-h", "-n"];
    if args.iter().any(|a| harmless.contains(&a.as_str())) {
        return false;
    }
    let valued = [
        "--prefix",
        "--filter",
        "-F",
        "-C",
        "--dir",
        "--cwd",
        "-w",
        "--workspace",
        "--tag",
        "--registry",
        "--access",
        "--otp",
        "--config",
        "--directory",
        "--project",
        // `yarn workspace <name> publish`
        "workspace",
    ];
    // Words before `publish`: `yarn npm publish`, `yarn workspaces foreach npm publish`.
    let before = ["npm", "recursive", "workspaces", "foreach"];
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if valued.contains(&arg.as_str()) {
            rest.next();
        } else if !before.contains(&arg.as_str()) && !arg.starts_with(['-', '+']) {
            return match arg.as_str() {
                "publish" | "unpublish" | "yank" => true,
                "dist-tag" => rest.next().is_some_and(|a| a != "ls" && a != "list"),
                _ => false,
            };
        }
    }
    false
}

/// How the guard answers a publishing command.
enum Answer {
    /// Says what the command does.
    Ask(&'static str),
    /// Says what to run instead.
    Deny(&'static str),
}
use Answer::{Ask, Deny};

/// The command line program of a host, and its commands that change something others see.
struct HostProgram {
    name: &'static str,
    /// Options whose value is the next word.
    valued: &'static [&'static str],
    /// First words of a command, with `|` between equal ones and `*` for any. The first match counts.
    commands: &'static [(&'static str, Answer)],
    /// What a request through its `api` command does, unless it only reads.
    api: &'static str,
}

const CLOSES: Answer = Ask("closes or moves it for everyone");
const POSTS: Answer = Ask("posts publicly under your name");
const RELEASE: Answer = Ask("changes a public release");
const REPOSITORY: Answer = Ask("changes a repository");
const SETTINGS: Answer = Ask("changes repository settings");
const WORKFLOW: Answer = Ask("starts or changes a workflow");

#[rustfmt::skip]
const HOST_PROGRAMS: &[HostProgram] = &[
    HostProgram {
        name: "gh",
        valued: &["-R", "--repo", "--hostname", "-b", "--branch", "-s", "--source"],
        commands: &[
            ("pr merge", Ask("merges a pull request")),
            ("pr|issue close|delete|lock|transfer", CLOSES),
            ("pr create|new", Deny(PR)),
            ("issue create|new", Deny(ISSUE)),
            ("pr|issue comment|edit|review|reopen|ready", POSTS),
            ("pr revert|update-branch", Ask("changes a pull request")),
            ("release create|new|edit|delete|upload|delete-asset", RELEASE),
            ("repo create|new|delete|edit|rename|archive|fork", REPOSITORY),
            // Without a name it updates the local clone.
            ("repo sync *", REPOSITORY),
            ("label create|edit|delete|clone", REPOSITORY),
            ("gist create|new|edit|delete", Ask("changes a gist")),
            ("secret|variable set|delete|remove", SETTINGS),
            ("workflow run|enable|disable", WORKFLOW),
            ("run cancel|delete", WORKFLOW),
        ],
        api: "changes something through the GitHub API",
    },
    // https://docs.gitlab.com/cli/
    HostProgram {
        name: "glab",
        valued: &["-R", "--repo", "--hostname"],
        commands: &[
            ("mr merge|accept", Ask("merges a merge request")),
            ("mr|issue|incident close|delete", CLOSES),
            ("mr|issue|incident create|new|note|comment|update|reopen|approve|revoke|rebase", POSTS),
            ("release create|delete|upload", RELEASE),
            ("repo|project create|delete|fork|transfer|archive|update|mirror|publish", REPOSITORY),
            ("repo|project members add|remove", REPOSITORY),
            ("snippet create|new", Ask("changes a snippet")),
            ("variable|var set|new|create|update|delete|import", SETTINGS),
            ("ci|pipe|pipeline run|create|run-trig|trigger|retry|cancel|delete", WORKFLOW),
        ],
        api: "changes something through the GitLab API",
    },
    // https://gitea.com/gitea/tea/src/branch/main/docs/CLI.md
    HostProgram {
        name: "tea",
        valued: &["-r", "--repo", "-R", "--remote", "-l", "--login", "-o", "--output"],
        commands: &[
            ("pulls|pull|pr merge|m", Ask("merges a pull request")),
            ("pulls|pull|pr|issues|issue|i close", CLOSES),
            ("pulls|pull|pr|issues|issue|i create|c|edit|e|reopen|open", POSTS),
            ("pulls|pull|pr review|approve|lgtm|a|reject|reply|resolve|unresolve", POSTS),
            ("comments|comment|c add|a|edit|e|delete|rm", POSTS),
            ("releases|release|r create|c|edit|e|delete|rm", RELEASE),
            ("releases|release|r assets|asset|a create|c|delete|rm", RELEASE),
            ("repos|repo create|c|create-from-template|ct|fork|f|migrate|m|edit|e|delete|rm", REPOSITORY),
            ("branches|branch|b protect|P|unprotect|U|rename|rn", SETTINGS),
            ("webhooks|webhook|hooks|hook create|c|edit|update|u|delete|rm", SETTINGS),
            ("actions|action secrets|secret create|add|set|delete|remove|rm", SETTINGS),
            ("actions|action variables|variable|vars|var set|create|update|delete|remove|rm", SETTINGS),
            ("actions|action workflows|workflow dispatch|trigger|run|enable|disable", WORKFLOW),
            ("actions|action runs|run delete|remove|rm|cancel", WORKFLOW),
            ("wiki create|c|edit|e|delete|rm", REPOSITORY),
        ],
        api: "changes something through the Gitea API",
    },
];

fn inspect_host(program: &HostProgram, args: &[String]) -> Option<Stop> {
    let mut words = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if program.valued.contains(&arg.as_str()) {
            rest.next();
        } else if !arg.starts_with('-') {
            words.push(arg.as_str());
        }
    }
    let harmless = ["--help", "-h", "--dry-run"];
    if args.iter().any(|a| harmless.contains(&a.as_str())) {
        return None;
    }
    if *words.first()? == "api" {
        if words.get(1) == Some(&"graphql") {
            return match query(args) {
                Query::None => None,
                Query::Text(text) => mutates(text).then_some(Stop::Ask(program.api)),
                _ => Some(QUERY),
            };
        }
        return api_writes(args).then_some(Stop::Ask(program.api));
    }
    let matches = |command: &str| {
        let mut parts = command.split(' ').enumerate();
        parts.all(|(at, part)| {
            words
                .get(at)
                .is_some_and(|w| part.split('|').any(|p| p == *w || p == "*"))
        })
    };
    let (_, answer) = program.commands.iter().find(|(c, _)| matches(c))?;
    Some(match answer {
        Ask(what) => Stop::Ask(what),
        Deny(instead) => (*instead).into(),
    })
}

/// Options of `api` with a value that changes nothing about what is sent.
const SHOWS: &[&str] = &[
    "-H",
    "--header",
    "-q",
    "--jq",
    "-t",
    "--template",
    "--cache",
    "-p",
    "--preview",
];

/// Whether `gh api`, or the same command of another program, sends something.
fn api_writes(args: &[String]) -> bool {
    let method = args
        .iter()
        .enumerate()
        .find_map(|(at, a)| match a.as_str() {
            "-X" | "--method" => args.get(at + 1).map(String::as_str),
            _ => a.strip_prefix("--method=").or_else(|| a.strip_prefix("-X")),
        });
    // `--form` is from glab; `-d`, `--data` and `--Field` are from tea. The value can be attached:
    // `-ftitle=x`, `--field=title=x`.
    let sends = [
        "-f",
        "-F",
        "--field",
        "--raw-field",
        "--input",
        "--form",
        "-d",
        "--data",
        "--Field",
    ];
    let shown = |at: usize| at > 0 && SHOWS.contains(&args[at - 1].as_str());
    let sends = |(at, a): (usize, &String)| !shown(at) && sends.iter().any(|s| a.starts_with(s));
    match method {
        Some(method) => !method.eq_ignore_ascii_case("get"),
        None => args.iter().enumerate().any(sends),
    }
}

/// Where the text of a GraphQL request is.
enum Query<'a> {
    None,
    Text(&'a str),
    File(&'a str),
    Stdin,
    /// The name of a shell variable.
    Variable(&'a str),
    /// Built by the shell.
    Computed,
}

fn query(args: &[String]) -> Query<'_> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let long = ["--raw-field", "--field", "--input"];
        let name = long.into_iter().find(|l| arg.starts_with(l));
        let Some(name) = name.or_else(|| ["-f", "-F"].into_iter().find(|s| arg.starts_with(s)))
        else {
            continue;
        };
        let value = match arg[name.len()..]
            .strip_prefix('=')
            .unwrap_or(&arg[name.len()..])
        {
            "" => args.next().map_or("", String::as_str),
            value => value,
        };
        let file = match (name, value.strip_prefix("query=")) {
            ("--input", _) => value,
            (_, None) => continue,
            ("-F" | "--field", Some(text)) if text.starts_with('@') => &text[1..],
            (_, Some(text)) if text.is_empty() || text.starts_with("$()") => {
                return Query::Computed
            }
            (_, Some(text)) if text.starts_with('$') => {
                return Query::Variable(text[1..].trim_matches(['{', '}']))
            }
            (_, Some(text)) => return Query::Text(text),
        };
        return match file {
            "-" => Query::Stdin,
            file if is_plain_path(file) => Query::File(file),
            _ => Query::Computed,
        };
    }
    Query::None
}

/// Whether a GraphQL text, or a JSON request with one inside, changes something.
pub(crate) fn mutates(text: &str) -> bool {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    // In JSON the text is a string, so any such word counts.
    let json = text.trim_start().starts_with('{') && text.contains("\"query\"");
    let (mut depth, mut word) = (0_i32, String::new());
    let mut chars = text.chars().chain([' ']);
    while let Some(c) = chars.next() {
        if is_name(c) {
            word.push(c);
            continue;
        }
        if word == "mutation" && (json || depth == 0) {
            return true;
        }
        word.clear();
        match c {
            '{' | '(' => depth += 1,
            '}' | ')' => depth -= 1,
            '#' if !json => drop(chars.by_ref().find(|&c| c == '\n')),
            _ => {}
        }
    }
    false
}

/// Whether a short option is set, alone or in a cluster such as `-an`.
pub(crate) fn has_short(sub: &str, args: &[String], flag: char) -> bool {
    // Options whose value is the rest of the cluster or the next word, then those whose
    // value can only be the rest of the cluster.
    let (valued, attached) = match sub {
        "commit" => ("mFCct", "uS"),
        "push" => ("o", ""),
        "clean" => ("e", ""),
        "am" => ("Cp", "S"),
        _ => ("", ""),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.starts_with('-')) else {
            continue;
        };
        for (at, c) in cluster.char_indices() {
            if c == flag {
                return true;
            }
            if valued.contains(c) {
                if at + 1 == cluster.len() {
                    args.next();
                }
                break;
            }
            if attached.contains(c) {
                break;
            }
        }
    }
    false
}

/// What a shell was asked to run.
enum Script<'a> {
    Text(&'a str),
    Stdin,
    File,
}

fn shell_script(args: &[String]) -> Script<'_> {
    let (mut text, mut stdin) = (false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" || arg == "-" {
            break;
        }
        if arg == "--rcfile" || arg == "--init-file" {
            args.next();
        } else if let Some(cluster) = arg.strip_prefix(['-', '+']) {
            if !cluster.starts_with('-') {
                text |= cluster.contains('c');
                stdin |= cluster.contains('s');
                // `-euo pipefail`: the next word names the option.
                if cluster.ends_with(['o', 'O']) {
                    args.next();
                }
            }
        } else if text {
            return Script::Text(arg);
        } else {
            return if stdin { Script::Stdin } else { Script::File };
        }
    }
    match args.next() {
        Some(arg) if text => Script::Text(arg),
        Some(_) if !stdin => Script::File,
        _ => Script::Stdin,
    }
}

/// Options of `cz-rs commit` that also work without the word `commit`: `cz-rs --amend`.
/// None of them is an option of git itself.
pub fn is_commit_option(arg: &str) -> bool {
    const LONG: &[&str] = &[
        "--all",
        "--amend",
        "--body",
        "--breaking",
        "--closes",
        "--dry-run",
        "--message",
        "--refs",
        "--retry",
        "--scope",
        "--subject",
        "--type",
    ];
    let name = arg.split('=').next().unwrap_or_default();
    arg.starts_with("-a") || arg.starts_with("-m") || LONG.contains(&name)
}

fn inspect_git(args: &[String], ours: bool, depth: usize) -> Option<Stop> {
    let Git {
        sub,
        given,
        only_dir,
        other_hooks,
        ..
    } = Git::read(args, ours)?;
    let rest = given;
    // With other global options, `cz-rs` hands the whole command to git.
    let checked = ours && only_dir && sub == "commit";
    let split = rest.iter().position(|a| a == "--").unwrap_or(rest.len());
    let rest = match checked {
        // Only what follows `--` reaches git.
        true => rest.get(split + 1..).unwrap_or_default(),
        false if matches!(sub, "submodule" | "rebase") => rest,
        false => &rest[..split],
    };
    let has = |long: &str| rest.iter().any(|a| a == long);
    let short = |flag| has_short(sub, rest, flag);
    let harmless = |args: &[String]| {
        let modes = ["--help", "-h", "--dry-run"];
        args.iter().any(|a| modes.contains(&a.as_str()))
    };
    let has_hooks = matches!(sub, "commit" | "push" | "merge" | "rebase" | "am" | "pull");
    // Git also accepts the start of a long option.
    let starts = |long: &str, least: usize| {
        let mut rest = rest.iter();
        rest.any(|a| a.len() >= least && long.starts_with(a.as_str()))
    };
    let help = has("--help") || has("-h");
    let skips_hooks = (has_hooks && (other_hooks || starts("--no-verify", "--no-ve".len())))
        || (matches!(sub, "commit" | "am") && short('n'));
    let first = rest.first().map(String::as_str);
    let drops_branch = {
        let forced = short('f') || starts("--force", "--fo".len());
        // A copy of a remote branch comes back with the next fetch.
        let copy = short('r') || has("--remotes");
        !copy && (short('D') || (forced && (short('d') || starts("--delete", "--de".len()))))
    };
    match sub {
        "commit" if checked && skips_hooks => Some(KEEP_HOOKS.into()),
        "commit" if checked => (!harmless(given)).then_some(Stop::Commit),
        "release" if ours && has("--branch") && !harmless(rest) => Some(Stop::Commit),
        "pr" | "ship" | "issue" | "stack" | "queue" | "release" if ours => {
            if !only_dir || harmless(rest) {
                return None;
            }
            match (sub, first) {
                ("pr" | "ship", _) => Some(OPENS_PR),
                ("issue", _) => Some(Stop::Own("opens an issue")),
                ("release", _) if has("--push") => Some(Stop::Own("publishes a release")),
                ("stack", Some("submit")) => Some(Stop::Own("pushes a stack")),
                ("stack", Some("land")) => Some(Stop::Own("merges a pull request")),
                ("queue", Some("add" | "remove")) => Some(Stop::Own("changes the merge queue")),
                _ => None,
            }
        }
        "stats" if ours && !help && has("share") && has("on") => {
            Some(format!("{ONLY_USER}stats share on").into())
        }
        "stats" if ours && !help && has("share") && has("send") => {
            Some(format!("{ONLY_USER}stats share send").into())
        }
        "approve" | "pause" | "setup" if ours && help => None,
        "approve" | "pause" if ours => Some(format!("{ONLY_USER}{sub}").into()),
        "run" if ours && has("--trust") => {
            Some("--trust is for CI. Leave it out, the user accepts jobs once.".into())
        }
        "setup" if ours && has("--undo") => Some(UNDOES),
        "setup" if ours && has("--global") => {
            Some(EVERYWHERE)
        }
        "commit" => {
            // Finishing a merge or amending content writes no new message.
            let long = |a: &String| a.starts_with("--message") || a.starts_with("--file");
            let writes = rest.iter().any(long) || short('m') || short('F');
            let keeps_message = has("--no-edit") && !writes && !skips_hooks;
            match keeps_message {
                _ if harmless(rest) => None,
                _ if skips_hooks => {
                    Some(format!("Hooks cannot be skipped. {THROUGH_US}{RECIPE}").into())
                }
                true => Some(Stop::Commit),
                false => Some(Stop::Raw),
            }
        }
        _ if skips_hooks => Some(KEEP_HOOKS.into()),
        "push"
            if short('f')
                || rest
                    .iter()
                    .any(|a| a.starts_with("--forc") || a.starts_with('+')) =>
        {
            Some("Force-push is blocked. After an amend, run: git reset --soft origin/<branch> && cz-rs commit -m '<type>: <what changed>' && git push origin HEAD".into())
        }
        "push" if !(short('n') || has("--dry-run") || help) => Some(PUSHES),
        "lfs" if first == Some("push") && !harmless(rest) => Some(PUSHES),
        "subtree" if !harmless(rest) => {
            let parts = ["add", "merge", "split", "pull", "push"];
            let part = rest.iter().find(|a| parts.contains(&a.as_str()));
            (part? == "push").then_some(PUSHES)
        }
        "reset" if starts("--hard", "--h".len()) && !help => {
            Some("reset --hard discards work. Run: git stash push -u".into())
        }
        "clean" if (short('f') || starts("--force", "--f".len())) && !(short('n') || has("--dry-run")) => Some(
            "clean -f deletes files for good. Set them aside. Run: git stash push -u -- <paths>"
                .into(),
        ),
        "worktree" if first == Some("remove") && !harmless(rest) => Some(
            "This also deletes ignored files such as .env. Run: cz-rs finish <folder>, or ask the user."
                .into(),
        ),
        "branch" if drops_branch && !harmless(rest) => Some(
            "branch -D can lose commits. Run: cz-rs finish <branch>, or git branch -d <branch>. If both refuse, ask the user."
                .into(),
        ),
        "stash" if matches!(first, Some("drop" | "clear")) && !harmless(rest) => Some(
            "This deletes saved work. The stash can stay, or ask the user. To use it, run: git stash pop"
                .into(),
        ),
        "submodule" => {
            let at = rest.iter().position(|a| a == "foreach")?;
            let command: Vec<_> = rest[at + 1..]
                .iter()
                .skip_while(|a| a.starts_with('-'))
                .map(String::as_str)
                .collect();
            inspect_at(&command.join(" "), depth + 1)
        }
        "rebase" => strictest(rest.iter().enumerate().filter_map(|(at, arg)| {
            let script = match arg.strip_prefix("--exec=") {
                Some(script) => script,
                None if arg == "-x" || arg == "--exec" => rest.get(at + 1)?,
                None => return None,
            };
            inspect_at(script, depth + 1)
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denies_direct_commits_in_every_shape() {
        for c in [
            "git commit -m x",
            "git -C /tmp/r -c user.name=x commit -m x",
            "/usr/bin/git commit",
            "cd r && git add . && git commit -m 'a; b'",
            "GIT_EDITOR=true git commit",
            "timeout 5 git commit -m x",
            "if true; then git commit -m x; fi",
            "bash -lc 'git commit -m x'",
            "git commit -m \"$(cat <<'EOF'\nfeat: x\nEOF\n)\"",
            "cat <<EOF > f\nhi\nEOF\ngit commit -m x",
            "echo $(git commit -m x)",
            "git commit --amend --no-edit --no-verify",
            "git commit \\\n -m x",
        ] {
            assert!(
                inspect(c).is_some_and(|r| r.contains("cz-rs commit")),
                "{c}"
            );
        }
    }

    #[test]
    fn reads_the_message_of_a_plain_commit() {
        for (command, message) in [
            ("git commit -m 'fix: a b'", "fix: a b"),
            (
                "git add x && git commit -qam 'fix: a b' -m Why.",
                "fix: a b\n\nWhy.",
            ),
            (
                "git commit --message='fix: a b' --author 'A <a@b>'",
                "fix: a b",
            ),
            (
                "git commit -m \"$(cat <<'EOF'\nfix: a b\n\nIt's `x`.\nEOF\n)\"",
                "fix: a b\n\nIt's `x`.",
            ),
            ("git commit -F - <<'EOF'\nfix: a b\nEOF", "fix: a b"),
            ("cat <<EOF | git commit --file=-\nfix: a b\nEOF", "fix: a b"),
            ("A=1 git -C sub commit -m 'fix: a b'", "fix: a b"),
            ("git -c user.name=t commit -m 'fix: a b'", "fix: a b"),
            ("timeout 120 git commit -m 'fix: a b'", "fix: a b"),
            (
                "env GIT_COMMITTER_DATE=1 git commit -m 'fix: a b'",
                "fix: a b",
            ),
            (
                "bash -lc \"git add a && git commit -m 'fix: a b'\"",
                "fix: a b",
            ),
            ("OUT=$(git commit -m 'fix: a b')", "fix: a b"),
        ] {
            assert!(stops(command).is_some_and(|s| s.has_raw()), "{command}");
            assert_eq!(plan(command).messages, [Some(message.into())], "{command}");
        }
        assert_eq!(plan("git commit").messages, [None]);
        assert_eq!(plan("git commit --amend -v").messages, [None]);
        for command in [
            "git commit -m \"$MSG\"",
            "git commit -F message.txt",
            "git commit -C HEAD",
            "git commit -m x -F y",
            "git commit --fixup HEAD~1",
        ] {
            assert_eq!(plan(command).messages, [], "{command}");
        }
    }

    #[test]
    fn knows_a_step_that_switches_hooks_off_from_one_that_names_them() {
        let commit = "git commit -m 'fix: a b'";
        for step in [
            "git config core.hooksPath /dev/null",
            "git -C a config --local core.hookspath x",
            "git config --unset core.hooksPath",
            "rm .git/hooks/pre-commit",
            "chmod -x .git/hooks/*",
            "echo > .git/hooks/commit-msg",
            "export HUSKY=0",
            "cz-rs setup --undo",
            "bash -c 'rm -r .git/hooks'",
        ] {
            assert!(plan(&format!("{step}; {commit}")).hooks_off, "{step}");
        }
        assert!(plan(&format!("LEFTHOOK=0 {commit}")).hooks_off);
        assert!(plan(&format!("GIT_CONFIG_COUNT=1 {commit}")).hooks_off);
        for step in [
            "git config core.hooksPath",
            "git config --get core.hooksPath",
            "ls .git/hooks && cat .git/hooks/pre-commit",
            "git add src/git/hooks.rs",
            "rm src/git/hooks.rs",
            "git commit -m 'docs: explain core.hooksPath and HUSKY=0'",
        ] {
            assert!(!plan(&format!("{step}; {commit}")).hooks_off, "{step}");
        }
    }

    #[test]
    fn a_plain_commit_never_skips_hooks() {
        for c in [
            "git commit -m 'fix: a b' --no-verify",
            "git commit -m 'fix: a b' --no-verif",
            "git commit -nm 'fix: a b'",
            "git reset --hard; git commit -m 'fix: a b' -n",
            "git push --no-veri",
        ] {
            assert!(stops(c).is_some_and(|s| s.is_lasting()), "{c}");
        }
        assert!(!stops("git reset --hard").unwrap().is_lasting());
        for c in ["cz-rs approve", "cz-rs pause", "cd x && cz-rs pause 1h"] {
            assert!(stops(c).is_some_and(|s| s.is_lasting()), "{c}");
        }
    }

    #[test]
    fn knows_when_an_edited_cz_rs_toml_can_be_committed() {
        let commit = "git commit -m 'fix: a b'";
        for c in [
            "git add . && git commit -m x",
            "git add -A && cz-rs commit -m x",
            "git add src/.. && cz-rs commit -m x",
            "git add /repo && cz-rs commit -m x",
            "git add *.toml && cz-rs commit -m x",
            "git add ./cz-rs.toml; cz-rs commit -m x",
            "git stash pop && cz-rs commit -m x",
            "bash -c 'git add . && cz-rs commit -m x'",
            "git commit -am x",
            "git commit -m x --al",
            "git commit -m x .",
            "git commit -m x -- cz-rs.toml",
            "cz-rs commit -am x",
            "cz-rs -a -m x",
            "cz-rs commit --retry",
            "cz-rs commit -m x -- -- .",
            "cz-rs commit -m x -- --include cz-rs.toml",
        ] {
            assert!(plan(c).takes_rules, "{c}");
        }
        for c in [
            commit,
            "cz-rs commit --type fix --subject 'read cz-rs.toml'",
            "git add src/lib.rs docs && cz-rs commit -m x",
            "cargo test && git add -- src && git commit -m x && git push",
            "git commit -m x -- src",
            "cz-rs commit -m x -- -- src",
        ] {
            assert!(!plan(c).takes_rules, "{c}");
        }
    }

    #[test]
    fn u4_every_refusal_has_a_rule() {
        for (command, expected) in [
            ("git commit -m x", Rule::RawCommit),
            ("git add a && git commit -m x", Rule::RawCommit),
            ("gh pr create -t x", Rule::RawPr),
            ("gh issue create", Rule::RawIssue),
            ("git push --no-verify", Rule::SkippedHooks),
            ("git push -f", Rule::ForcePush),
            ("git reset --hard", Rule::ResetHard),
            ("git clean -fd", Rule::CleanForce),
            ("git commit -nm x", Rule::SkippedHooks),
            ("git worktree remove x", Rule::WorktreeRemove),
            ("git branch -D x", Rule::BranchDelete),
            ("git stash clear", Rule::StashDrop),
            ("cz-rs run --trust", Rule::JobsTrust),
            ("cz-rs approve", Rule::NeedsPerson),
            ("cz-rs pause", Rule::NeedsPerson),
            ("cz-rs stats share on", Rule::NeedsPerson),
            ("cz-rs -C sub stats share send", Rule::NeedsPerson),
            (&"$(".repeat(30), Rule::TooNested),
        ] {
            assert_eq!(rule(&inspect(command).unwrap()), expected, "{command}");
        }
        for command in [
            "cz-rs stats",
            "cz-rs stats share",
            "cz-rs stats share off",
            "cz-rs stats share on --help",
            "cz-rs stats off",
        ] {
            assert_eq!(review(command), None, "{command}");
        }
    }

    #[test]
    fn a_denied_chain_says_that_nothing_ran() {
        let chained = inspect("git add a && git commit -m x").unwrap();
        assert!(
            chained.starts_with("Nothing ran, redo the other steps."),
            "{chained}"
        );
        assert!(chained.len() <= 200, "{}", chained.len());
        assert!(!inspect("git commit -m x").unwrap().contains("Nothing ran"));
    }

    #[test]
    fn denies_destructive_commands_even_through_cz_rs() {
        for c in [
            "git push -f",
            "git push --force-with-lease origin main",
            "git push origin +main",
            "git reset --hard HEAD~1",
            "git clean -fd",
            "cz-rs reset --hard",
            "cz-rs push --force",
            "cz-rs commit --type fix --subject x -- --no-verify",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
    }

    #[test]
    fn the_cz_of_commitizen_is_not_ours() {
        for c in [
            "cz commit",
            "cz c -s -- -a",
            "cz bump --yes --changelog",
            "cz push --force",
            "cz reset --hard",
            "cz approve",
            "cz setup --undo",
            "cz pr",
            "cz -m x",
        ] {
            assert!(stops(c).is_none(), "{c}");
        }
        assert!(!plan("git commit -m x; cz setup --undo").hooks_off);
        // Both reach `git commit`.
        for c in ["cz bump --no-verify", "cz commit -- --no-verify"] {
            assert!(inspect(c).is_some(), "{c}");
        }
    }

    #[test]
    fn r6_refuses_to_throw_away_saved_work() {
        for (command, named) in [
            ("git worktree remove ../b", "cz-rs finish <folder>"),
            (
                "git -C /r worktree remove --force ../b",
                "cz-rs finish <folder>",
            ),
            ("cz-rs worktree remove ../b", "cz-rs finish <folder>"),
            ("git branch -D x", "git branch -d <branch>"),
            ("git branch -qD x", "cz-rs finish <branch>"),
            ("git branch -df x", "cz-rs finish <branch>"),
            ("git branch --delete --force x", "cz-rs finish <branch>"),
            ("bash -c 'git branch x -D'", "cz-rs finish <branch>"),
            ("git stash drop", "git stash pop"),
            ("git stash drop 'stash@{1}'", "git stash pop"),
            ("git stash clear", "git stash pop"),
        ] {
            for command in [command.to_string(), format!("cd r && {command}")] {
                let reason = inspect(&command).unwrap_or_else(|| panic!("{command}"));
                assert!(reason.contains(named) && reason.len() <= 200, "{reason}");
            }
        }
    }

    #[test]
    fn r6_allows_commands_near_the_ones_that_lose_work() {
        for c in [
            "git branch -d x",
            "git branch --delete x",
            "git branch -f x main",
            "git branch -rD origin/x",
            "git branch --list D",
            "git branch new-D",
            "git worktree list",
            "git worktree prune",
            "git worktree add ../remove",
            "git worktree remove --help",
            "git stash",
            "git stash push -u -m drop",
            "git stash pop",
            "git stash apply",
            "git stash list",
            "git restore --staged a",
            "git restore a",
            "git checkout -- a",
            "cz-rs finish x",
            "echo git stash drop",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn allows_everything_else() {
        for c in [
            "git status",
            "git log --grep commit",
            "echo 'git commit -m x'",
            "echo git commit",
            "rg 'git commit' src",
            "cat > notes.md <<'EOF'\ngit commit -m x\nEOF",
            "# git commit\nls",
            "cz-rs commit --type fix --subject x",
            "git commit --no-edit",
            "git push -u origin feat/x",
            "git reset HEAD f",
            "git clean -n",
            "",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn looks_inside_quoted_substitutions() {
        for c in [
            "OUT=\"$(git commit -m x 2>&1)\"",
            "echo \"$(git reset --hard)\"",
            "echo \"`git commit -m x`\"",
            "gh x --body \"$(cat <<'EOF'\nA 5\" screen.\nEOF\n)\" && git push --force",
            "echo $((1 << 4))\ngit commit -m x",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "cz-rs commit --type docs --subject x --body \"$(cat <<'EOF'\nRun \"cd app && git commit -m x\" now.\nEOF\n)\"",
            "gh pr comment 3 --body \"$(cat <<'EOF'\nIt's `git push --force` that broke (again).\nEOF\n)\"",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn denies_skipping_hooks_anywhere() {
        for c in [
            "cz-rs commit --type fix --subject x -- -n",
            "cz-rs commit --type fix --subject x -- -an",
            "git push --no-verify",
            "cz-rs push --no-verify",
            "git merge --no-verify x",
            "git rebase --no-verify main",
            "git commit --no-edit -m 'bad message'",
            "git commit --no-edit -n",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in ["git push -n", "git merge -n x", "git cherry-pick -n x"] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn knows_the_short_spellings_that_git_accepts() {
        for c in [
            "git commit --amend --no-edit --no-verif",
            "cz-rs commit --type fix --subject x -- --no-veri",
            "git -c core.hooksPath=/dev/null commit --amend --no-edit",
            "git -c user.name=x -c core.hookspath= push",
            "cz-rs -c core.hooksPath=x commit -m x",
        ] {
            let reason = inspect(c).unwrap_or_default();
            assert!(reason.contains("Hooks cannot be skipped"), "{c}: {reason}");
        }
        for c in [
            "git reset --har HEAD~1",
            "git push --forc",
            "git clean -d --forc",
            "git branch --delet --forc x",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
    }

    #[test]
    fn a1_common_ways_to_publish_need_a_person() {
        for c in [
            "npm -w a publish",
            "npm --workspace a publish",
            "npm --tag beta publish",
            "npm --registry https://x.test publish",
            "npx npm publish",
            "yarn workspace a publish",
            "yarn workspaces foreach --all npm publish",
            "pnpm recursive publish",
            "cargo --config x publish",
            "python -m twine upload dist/*",
            "python3.12 -m twine upload dist/*",
            "uv run twine upload dist/*",
            "uv run --with twine twine upload dist/*",
            "poetry run twine upload dist/*",
            "mise exec node@22 -- npm publish",
            "mise x -- git push",
            "npm unpublish a@1",
            "npm dist-tag add a@1 latest",
            "cargo yank --version 1.0.0",
            "hatch publish",
            "helm push a.tgz oci://x",
            "gem push a.gem",
            "docker image push x",
            "docker manifest push x",
            "docker compose -f a.yml push",
            "docker-compose push",
            "docker --context x push y",
            "docker buildx build --push -t x .",
            "docker build -t x --push .",
            "git lfs push origin main",
            "git subtree push --prefix=docs origin pages",
            "git subtree --prefix docs push origin pages",
            "gh repo sync me/fork",
            "gh run cancel 5",
            "gh label create bug",
            "sudo --user bob git push",
            "xargs --max-args 1 git push",
            "echo 'git push' | bash",
            "printf '%s\\n' 'git push' | sh",
            "bash <<< 'git push'",
        ] {
            assert!(
                matches!(stops(c), Some(Stop::Ask(_))),
                "{c}: {:?}",
                stops(c)
            );
        }
        assert!(inspect("echo 'git reset --hard' | bash").is_some());
        let plan = plan("echo 'fix: a b' | git commit -F -");
        assert_eq!(plan.messages, [Some("fix: a b".into())]);
    }

    #[test]
    fn commands_near_the_ones_that_publish_stay_free() {
        for c in [
            "npm -w publish test",
            "npm run publish",
            "npm dist-tag",
            "npm dist-tag ls a",
            "helm install push .",
            "gem push --help",
            "hatch build",
            "npm --tag publish view x",
            "yarn workspace publish test",
            "yarn workspaces foreach run publish",
            "pnpm recursive run build",
            "npx tsc --noEmit",
            "python -m twine check dist/*",
            "python -m twine upload --help",
            "python -m pytest -k upload",
            "uv run pytest",
            "uv run publish",
            "poetry run python push.py",
            "mise exec -- npm test",
            "mise exec",
            "docker build -t push .",
            "docker build --push --help",
            "docker image ls push",
            "docker compose up push",
            "docker compose -p push up",
            "docker compose push --dry-run",
            "docker run --rm x push",
            "docker buildx ls",
            "git lfs pull",
            "git lfs push --dry-run origin main",
            "git lfs track push",
            "git subtree split --prefix=push",
            "gh repo sync",
            "gh repo sync -b main",
            "gh repo sync --source a/b",
            "gh run list",
            "gh run view 5 --log-failed",
            "gh run watch 5",
            "gh label list",
            "sudo --user git push",
            "echo 'git push' | tee notes",
            "echo 'git push' && bash x.sh",
            "echo 'git push' | bash x.sh",
            "echo 'cargo test' | bash",
            "cat <<< 'git push'",
            "grep push <<< 'git push'",
        ] {
            assert_eq!(stops(c), None, "{c}");
        }
    }

    #[test]
    fn near_spellings_and_help_stay_free() {
        for c in [
            "git push -h",
            "git push --help",
            "git reset --hard --help",
            "git reset --he",
            "git reset -- --hard",
            "git branch --format x --delete y",
            "git -c core.hooksPath=/dev/null log",
            "git -c core.editor=true rebase --continue",
            "git merge --no-ver-x",
            "git commit --no-edit --help",
            "git clean --dry-run --force",
            "cz-rs approve --help",
            "cz-rs pause -h",
            "cz-rs setup --undo --help",
            "cz-rs setup --global -h",
        ] {
            assert_eq!(stops(c), None, "{c}");
        }
        assert!(stops("cz-rs approve -- --help").is_some());
        assert!(stops("git push -u origin -- -h").is_some());
    }

    #[test]
    fn follows_wrappers_and_nested_shells() {
        for c in [
            "bash <<'EOF'\ngit reset --hard\nEOF",
            "git submodule foreach --recursive git clean -ffdx",
            "git submodule foreach 'git reset --hard'",
            "systemd-run --scope -p MemoryMax=4G git commit -m x",
            "setsid git commit -m x",
            "stdbuf -oL git commit -m x",
            "taskset -c 0-3 git commit -m x",
            "timeout -k 5 60 git commit -m x",
            "sudo -u me env A=1 git commit -m x",
            "git rebase -x 'git commit --amend -m x' main",
            "dash -c 'git commit -m x'",
            "git.exe commit -m x",
            "SHELL=/bin/bash git commit -m x",
            "git commit -m x>log",
            "cz-rs --no-pager commit -m x",
            "rtk git commit -m x",
            "rtk proxy git push --force",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
    }

    #[test]
    fn allows_mentions_after_wrappers_and_harmless_modes() {
        for c in [
            "for f in a b; do echo git commit; done",
            "timeout 5 rg git commit src",
            "find . | xargs grep -l git commit",
            "command -v git commit",
            "git clean -nfd",
            "git clean --dry-run -f",
            "git commit --help",
            "git commit --dry-run",
            "cz-rs -C dir commit --type fix --subject x",
            "bash script.sh git commit",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn only_real_chains_say_that_nothing_ran() {
        for c in [
            "git commit -m x 2>&1",
            "git commit -m \"$(cat <<'EOF'\nx\nEOF\n)\"",
        ] {
            assert!(!inspect(c).unwrap().contains("Nothing ran"), "{c}");
        }
    }

    #[test]
    fn deep_nesting_is_denied_without_crashing() {
        assert!(inspect(&"eval ".repeat(50_000)).is_some());
        assert!(inspect(&"$(".repeat(50_000)).is_some());
    }

    #[test]
    fn option_values_do_not_hide_or_fake_a_flag() {
        for c in [
            "git push -uf origin main",
            "git push --force-with-lease=main origin",
            "git commit --no-edit --message=bad",
            "git am -n x.patch",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "git log -S --no-verify",
            "git grep -e --no-verify",
            "git log --grep '--no-verify'",
            "git push -o ci.skip origin",
            "git clean -n -e f",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn reads_scripts_given_to_a_shell() {
        for c in [
            "bash -euo pipefail <<'EOF'\ngit reset --hard\nEOF",
            "bash -s -- a <<EOF\ngit reset --hard\nEOF",
            "bash -o pipefail -c 'git reset --hard'",
            "bash --norc -ec 'git reset --hard'",
            "echo $'it\\'s' && git reset --hard",
            "function f { git reset --hard; }",
            "find . -name x -execdir git reset --hard \\;",
            "timeout --signal KILL 5 git reset --hard",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        assert_eq!(inspect("bash run.sh <<EOF\ngit reset --hard\nEOF"), None);
    }

    #[test]
    fn a1_publishing_needs_a_person() {
        for c in [
            "git push -u origin feat/x",
            "cz-rs push",
            "git add . && git push",
            "gh pr comment 3 --body y",
            "gh -R a/b pr merge 3 --squash",
            "gh issue comment 3 --body hi",
            "gh release create v1",
            "gh api -X POST repos/a/b/issues",
            "gh api repos/a/b/issues -f title=x",
            "npm publish",
            "cargo +nightly publish",
            "docker push x",
            "bash -c 'git push'",
        ] {
            assert!(
                matches!(review(c), Some(Stop::Ask(_))),
                "{c} {:?}",
                review(c)
            );
        }
        for c in [
            "git push --dry-run",
            "gh pr view 3",
            "gh pr list --search create",
            "gh api repos/a/b/issues",
            "gh api graphql -f query='query { viewer { login } }'",
            "gh run watch 3",
            "npm run publish-docs",
            "cargo test",
            "docker build .",
        ] {
            assert_eq!(review(c), None, "{c}");
        }
    }

    #[test]
    fn a1_every_action_in_a_chain_is_named() {
        let Some(Stop::Several(all)) = review(
            "cz-rs commit -m 'fix: a b' && git push && git push origin b && gh pr comment 3 -b x",
        ) else {
            panic!();
        };
        let says = Stop::Ask("posts publicly under your name");
        assert_eq!(all, [Stop::Commit, PUSHES, says]);
    }

    #[test]
    fn what_cz_rs_publishes_is_known() {
        for c in [
            "cz-rs pr --tested x",
            "cd x && cz-rs ship",
            "cz-rs issue bug --title x",
            "cz-rs stack submit",
            "cz-rs stack land",
            "bash -c 'cz-rs queue add'",
            "cz-rs release --version 1.0.0 --push",
        ] {
            assert!(matches!(stops(c), Some(Stop::Own(_))), "{c}");
            assert_eq!(review(c), None, "{c}");
        }
        for c in [
            "cz-rs stack",
            "cz-rs queue",
            "cz-rs stack create x",
            "cz-rs pr --help",
            "cz-rs release",
            "cz-rs release --push --help",
            "git pr",
        ] {
            assert_eq!(stops(c), None, "{c}");
        }
    }

    #[test]
    fn a_commit_without_its_name_is_read_like_one() {
        for c in [
            "cz-rs --amend -- --no-verify",
            "cz-rs -am 'fix: a b' -- -n",
            "cz-rs -C . --type fix --subject x -- --no-verify",
            "cz-rs --message=x -- --no-verify",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "cz-rs -a",
            "cz-rs --amend",
            "cz-rs -C . -m 'fix: a b'",
            "cz-rs --retry",
        ] {
            assert_eq!(review(c), Some(Stop::Commit), "{c}");
        }
        for c in [
            "cz-rs --dry-run --type fix",
            "cz-rs --version",
            "cz-rs -c a=b log",
            "git -a",
        ] {
            assert_eq!(review(c), None, "{c}");
        }
    }

    #[test]
    fn a6_raw_creates_are_refused_and_name_the_command() {
        for (c, ours) in [
            ("gh pr create --fill", "cz-rs pr"),
            ("gh -R a/b pr new --title x --body y", "cz-rs pr"),
            ("cd x && gh issue create --title x", "cz-rs issue"),
        ] {
            assert!(inspect(c).is_some_and(|r| r.contains(ours)), "{c}");
        }
        for c in [
            "gh pr create --help",
            "cz-rs pr --why x --tested y",
            "cz-rs ship",
            "cz-rs watch",
        ] {
            assert_eq!(review(c), None, "{c}");
        }
    }

    #[test]
    fn a1_publishing_on_other_hosts_needs_a_person() {
        for c in [
            "glab mr create --fill",
            "glab -R a/b/c mr merge 3",
            "cd x && glab mr note 3 -m hi",
            "glab issue new --title x",
            "glab repo members add --username x",
            "glab ci run",
            "glab api projects/1/issues --form title=x",
            "tea pr create --title x",
            "tea pr -r a/b merge 3",
            "tea pulls lgtm 3",
            "tea actions secrets set A",
            "tea branch protect main",
            "tea api repos/a/b/issues -d '{}'",
            "tea api -X DELETE repos/a/b",
            "tea api repos/a/b/issues -d{}",
            "glab api projects/1/issues -ftitle=x",
        ] {
            assert!(matches!(review(c), Some(Stop::Ask(_))), "{c}");
        }
        for c in [
            "glab mr list --search create",
            "glab mr view 3 --comments",
            "glab mr create --help",
            "glab ci status",
            "glab api projects/1/issues",
            "glab repo members list",
            "tea pr 3",
            "tea pr checkout 3",
            "tea actions runs logs 3",
            "tea api repos/a/b",
            "tea",
            "echo glab mr merge",
        ] {
            assert_eq!(review(c), None, "{c}");
        }
    }

    #[test]
    fn j7_agents_cannot_trust_jobs() {
        assert!(inspect("cz-rs run --all --trust").is_some());
        assert!(inspect("cz-rs -C sub run lint --trust").is_some());
        assert!(inspect("cz-rs run --all").is_none());
        assert!(inspect("pnpm run lint --trust").is_none());
    }

    #[test]
    fn a4_agents_cannot_approve_and_a_refusal_outranks_a_question() {
        assert!(matches!(review("cz-rs approve"), Some(Stop::Deny(_))));
        assert!(matches!(
            review("git push && git reset --hard"),
            Some(Stop::Deny(_))
        ));
    }

    #[test]
    fn finds_every_exec_and_shell_options_with_values() {
        assert!(inspect("find . -exec echo {} \\; -exec git reset --hard \\;").is_some());
        assert!(inspect("bash -O extglob -c 'git reset --hard'").is_some());
    }

    #[test]
    fn follows_a_heredoc_through_a_pipe() {
        for c in [
            "cat <<EOF | bash\ngit reset --hard\nEOF",
            "cat <<'EOF' | sudo bash -s\ngit reset --hard\nEOF",
            "cat <<EOF |\ngit reset --hard\nEOF\nsh",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "cat <<EOF | grep x\ngit reset --hard\nEOF",
            "cat <<EOF || bash\ngit reset --hard\nEOF",
            "cat <<EOF; bash\ngit reset --hard\nEOF",
            "cat <<EOF | bash x.sh\ngit reset --hard\nEOF",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn backslashes_in_double_quotes_follow_the_shell() {
        for c in [
            "bash -c \"git \\\nreset --hard\"",
            "\"C:\\Program Files\\Git\\bin\\git.exe\" reset --hard",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        assert_eq!(inspect("echo \"\\\"; git reset --hard\""), None);
    }

    #[test]
    fn a1_harmless_modes_need_nobody_and_other_spellings_do() {
        for c in [
            "npm publish --dry-run",
            "cargo publish -n",
            "cargo publish --help",
            "gh pr create -h",
            "gh pr create --dry-run",
            "cargo test publish",
        ] {
            assert_eq!(review(c), None, "{c}");
        }
        for c in [
            "npm --prefix web publish",
            "pnpm --filter web publish",
            "yarn npm publish",
            "gh api repos/a/b/issues -ftitle=x",
            "gh pr update-branch 3",
        ] {
            assert!(matches!(review(c), Some(Stop::Ask(_))), "{c}");
        }
    }

    #[test]
    fn knows_a_step_that_writes_cz_rs_toml_from_one_that_reads_it() {
        for step in [
            "echo x > cz-rs.toml",
            "echo x>>./cz-rs.toml",
            "cat <<EOF > cz-rs.toml\nmode = 'normal'\nEOF\n",
            "sed -i s/9/1/ cz-rs.toml",
            "echo commit; sed -i.bak s/9/1/ cz-rs.toml",
            "echo x | tee -a cz-rs.toml",
            "mv new.toml cz-rs.toml",
            "git checkout main -- cz-rs.toml",
            "python3 - <<'EOF'\nopen('cz-rs.toml', 'w')\nEOF\n",
            "bash -c 'echo x > cz-rs.toml'",
        ] {
            assert!(
                plan(&format!("{step}; cz-rs commit -am x")).edits_rules,
                "{step}"
            );
        }
        for step in [
            "cat cz-rs.toml",
            "ls cz-rs.toml",
            "sed -n 1,5p cz-rs.toml",
            "grep mode cz-rs.toml > out.txt",
            "git diff -- . ':!cz-rs.toml'",
            "git add notes.md cz-rs.toml",
            "cz-rs commit -m 'docs: explain cz-rs.toml'",
            "echo cz-rs.toml",
        ] {
            let command = format!("{step}; cz-rs commit -am x; echo x > cz-rs.toml");
            assert!(!plan(&command).edits_rules, "{step}");
        }
    }

    #[test]
    fn follows_the_folder_a_step_runs_in() {
        for (command, places) in [
            ("git push", &[""][..]),
            ("cd a && git push", &["a"]),
            ("cd a && cd b && make && git push", &["a/b"]),
            ("cd /x && cd ~/y && git push", &["~/y"]),
            ("git -C a -C b push", &["a/b"]),
            ("cd a && cz-rs -C ../c commit -m x", &["a/../c"]),
            ("(cd a && make) && git push", &[""]),
            ("(cd a && git push); (cd b; npm publish)", &["a", "b"]),
            ("echo $(cd a && ls) && git push", &[""]),
            ("cd a && (git push)", &["a"]),
            ("cd a && bash -c 'git push'", &["a"]),
            ("git push && cd a", &[""]),
            ("bash -c 'cd a && git push'", &["a"]),
            ("cd a && echo 'cd b; git push' | sh", &["a/b"]),
            ("pushd a && git push", &["a"]),
            ("cd -P a && git push", &["a"]),
            ("cd -- a && git push", &["a"]),
            ("D=../a; cd $D && git push", &["../a"]),
            ("export D=../a; cd \"${D}/b\" && git push", &["../a/b"]),
            ("D=a; git -C $D push", &["a"]),
            ("cd $HOME/x && git push", &["~/x"]),
            ("cd \"$PWD\" && git push", &["."]),
            (
                "cd a && cd \"$(git rev-parse --show-toplevel)\" && git push",
                &["a"],
            ),
        ] {
            let places: Vec<_> = places.iter().map(PathBuf::from).collect();
            let plan = plan(command);
            assert_eq!((plan.places, plan.unclear), (places, false), "{command}");
        }
        for command in [
            "cd $X && git push",
            "cd \"$(git rev-parse --show-toplevel)/a\" && git push",
            "cd - && git push",
            "cd && git push",
            "popd && git push",
            "D=a; [ -d b ] && D=b; cd $D && git push",
            "D=$(mktemp -d); cd $D && git push",
            "for d in a b; do cd $d; git push; done",
            "env -C a git push",
            "export GIT_DIR=x; git push",
            "git submodule foreach 'git push'",
            &(0..30)
                .map(|n| format!("git push o b{n};"))
                .collect::<String>(),
            "git -C \"$X\" push",
            "git --git-dir x push",
            "GIT_DIR=x git push",
            "bash -c 'cd $1 && git push' x a",
        ] {
            assert!(plan(command).unclear, "{command}");
        }
    }

    #[test]
    fn l4_finds_the_pushes_it_can_place() {
        let found = |c: &str| -> Vec<String> {
            let all = plan(c).pushes.into_iter();
            all.map(|p| format!("{}|{}", p.dir.display(), p.args.join(" ")))
                .collect()
        };
        assert_eq!(found("git push origin main"), ["|origin main"]);
        assert_eq!(found("git add a && timeout 5 cz-rs -C sub push"), ["sub|"]);
        assert_eq!(found("cd x && git push origin main"), ["x|origin main"]);
        for c in [
            "cd $X && git push origin main",
            "git switch -c x && git push",
            "git --git-dir x push",
            "git -C",
            "echo git push",
        ] {
            assert!(found(c).is_empty(), "{c}");
        }
    }
}
