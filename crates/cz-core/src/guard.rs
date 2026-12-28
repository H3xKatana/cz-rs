//! Decides whether a shell command an agent is about to run may touch git directly.
//! This is a guardrail: a script or alias can still call git, which the commit-msg hook covers.

use std::{iter::Peekable, str::Chars};

const RECIPE: &str =
    "cz-rs commit --type <type> [--scope <scope>] --subject \"<what changed>\" [--body \"<why>\"]";
const PR: &str = "Open pull requests through cz-rs. Run: cz-rs pr --why \"<why>\" --tested \"<command and result>\" [--title \"<type>: <what>\"] [--base <branch>]";
const ISSUE: &str =
    "Open issues through cz-rs. Run: cz-rs issue bug --help, or cz-rs issue feature --help";
const KEEP_HOOKS: &str = "Hooks cannot be skipped. Remove the option that skips them.";
pub(crate) const PUSHES: Stop = Stop::Ask("pushes to a remote");
pub(crate) const OPENS_PR: Stop = Stop::Own("opens or changes a pull request");
const MAX_DEPTH: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Refused, with what to do instead.
    Deny(String),
    /// Allowed once a person agrees. Says what the command does.
    Ask(&'static str),
    /// Makes a commit, which needs a person only under some rules.
    Commit,
    /// Makes a commit without cz-rs. Says how to do it through cz-rs. The hook refuses it where
    /// the repo uses our message rules, and treats it as `Commit` elsewhere.
    Raw(String),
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
        Stop::Deny(reason) | Stop::Raw(reason) => Some(reason),
        _ => None,
    })
}

/// Decides about a whole command line. A refusal outranks a question.
pub fn review(command: &str) -> Option<Stop> {
    let asks_itself = |stop: &Stop| matches!(stop, Stop::Own(_));
    match stops(command)? {
        Stop::Several(all) => join(all.into_iter().filter(|s| !asks_itself(s)).collect()),
        one => Some(one).filter(|s| !asks_itself(s)),
    }
}

/// `review`, and also what cz-rs asks about by itself.
pub(crate) fn stops(command: &str) -> Option<Stop> {
    inspect_at(command, 0)
}

/// A `git push` in a command line.
pub(crate) struct Push {
    /// Folder from `-C`, or empty.
    pub dir: String,
    /// Everything after `push`.
    pub args: Vec<String>,
}

/// The pushes in a command line. None when an earlier step may change the folder or the branch:
/// what they push is only known when git runs the hook.
pub(crate) fn pushes(command: &str) -> Vec<Push> {
    let mut parser = Parser {
        chars: command.chars().peekable(),
        done: Vec::new(),
        depth: 0,
        quoted: 0,
    };
    let _ = parser.list(None);
    let mut found = Vec::new();
    for words in parser.done.iter().filter_map(|c| unwrap(&c.words)) {
        match program(&words[0]) {
            "cd" | "pushd" | "popd" => return Vec::new(),
            "git" | "cz" | "cz-rs" => {}
            _ => continue,
        }
        let mut dir = Vec::new();
        let mut rest = words[1..].iter();
        let sub = loop {
            match rest.next().map(String::as_str) {
                Some("-C") => dir.extend(rest.next().cloned()),
                Some("-c") => drop(rest.next()),
                Some("--git-dir" | "--work-tree" | "--namespace") => return Vec::new(),
                Some(a) if a.starts_with('-') => {}
                other => break other,
            }
        };
        match sub {
            Some("switch" | "checkout" | "branch" | "rebase" | "merge") => return Vec::new(),
            Some("push") => found.push(Push {
                dir: dir.join("/"),
                args: rest.cloned().collect(),
            }),
            _ => {}
        }
    }
    found
}

/// The refusal, or else each different thing once.
fn strictest(stops: impl Iterator<Item = Stop>) -> Option<Stop> {
    let mut found = Vec::new();
    for stop in stops {
        let parts = match stop {
            Stop::Deny(_) => return Some(stop),
            Stop::Several(all) => all,
            one => vec![one],
        };
        for part in parts {
            if !found.contains(&part) {
                found.push(part);
            }
        }
    }
    join(found)
}

fn join(mut found: Vec<Stop>) -> Option<Stop> {
    match found.len() {
        0 | 1 => found.pop(),
        _ => Some(Stop::Several(found)),
    }
}

fn inspect_at(command: &str, depth: usize) -> Option<Stop> {
    let mut parser = Parser {
        chars: command.chars().peekable(),
        done: Vec::new(),
        depth,
        quoted: 0,
    };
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
    // Agents assume an earlier `git add` in the same chain took effect.
    let chained = depth == 0 && parser.done.iter().filter(|c| c.top).count() > 1;
    if !chained {
        return Some(stop);
    }
    let full = |reason| format!("Nothing ran, redo the other steps. {reason}");
    let prefixed = |stop| match stop {
        Stop::Deny(reason) => Stop::Deny(full(reason)),
        Stop::Raw(reason) => Stop::Raw(full(reason)),
        other => other,
    };
    Some(match stop {
        Stop::Several(all) => Stop::Several(all.into_iter().map(prefixed).collect()),
        one => prefixed(one),
    })
}

struct Simple {
    words: Vec<String>,
    heredoc: Option<String>,
    /// False for a command inside `$(...)`.
    top: bool,
    /// The next command reads what this one prints.
    piped: bool,
}

/// Finds the simple commands in shell text. It understands quoting, substitution, comments,
/// redirection and heredocs, and expands nothing.
struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    done: Vec<Simple>,
    depth: usize,
    quoted: usize,
}

/// A heredoc's end marker, and the index of the command it feeds once that is known.
type Heredoc = (String, Option<usize>);

impl Parser<'_> {
    /// Reads commands up to `end`. Returns `None` when nesting is too deep.
    fn list(&mut self, end: Option<char>) -> Option<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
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
        self.depth -= 1;
        Some(())
    }

    fn finish(&mut self, words: &mut Vec<String>, heredocs: &mut [Heredoc]) {
        let words = drop_redirects(std::mem::take(words));
        if words.is_empty() {
            return;
        }
        // Those without a command are the newest, so one line full of heredocs stays cheap.
        for (_, owner) in heredocs.iter_mut().rev().take_while(|h| h.1.is_none()) {
            *owner = Some(self.done.len());
        }
        self.done.push(Simple {
            words,
            heredoc: None,
            top: self.quoted == 0,
            piped: false,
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
                '$' if self.chars.peek() == Some(&'(') => self.substitution()?,
                '`' => self.nested('`')?,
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

fn drop_redirects(words: Vec<String>) -> Vec<String> {
    let mut kept = Vec::new();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        let operator = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if !operator.starts_with(['<', '>']) {
            kept.push(word);
        } else if operator.trim_start_matches(['<', '>', '&', '|']).is_empty() {
            words.next();
        }
    }
    kept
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
            "sudo" => (&["-u", "-g", "-h", "-p", "-C", "-T"], 0),
            "env" => (&["-u", "-C", "-S"], 0),
            "nice" => (&["-n"], 0),
            "ionice" => (&["-c", "-n"], 0),
            "stdbuf" => (&["-i", "-o", "-e"], 0),
            "xargs" => (&["-n", "-P", "-I", "-L", "-d", "-s", "-a"], 0),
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
        "cz" | "cz-rs" => inspect_git(args, true, depth),
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "poetry" | "uv" if publishes(args) => {
            Some(Stop::Ask("publishes a package"))
        }
        "twine" if args.first()? == "upload" => Some(Stop::Ask("publishes a package")),
        "docker" | "podman" if args.first()? == "push" => Some(Stop::Ask("publishes an image")),
        _ => None,
    }
}

/// Whether a package manager was asked to publish for real.
fn publishes(args: &[String]) -> bool {
    let harmless = ["--dry-run", "--help", "-h", "-n"];
    if args.iter().any(|a| harmless.contains(&a.as_str())) {
        return false;
    }
    let valued = ["--prefix", "--filter", "-F", "-C", "--dir", "--cwd"];
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if valued.contains(&arg.as_str()) {
            rest.next();
        } else if arg != "npm" && !arg.starts_with(['-', '+']) {
            // `yarn npm publish` is how newer versions of yarn spell it.
            return arg == "publish";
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
    /// First words of a command, with `|` between equal ones. The first match counts.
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
        valued: &["-R", "--repo", "--hostname"],
        commands: &[
            ("pr merge", Ask("merges a pull request")),
            ("pr|issue close|delete|lock|transfer", CLOSES),
            ("pr create|new", Deny(PR)),
            ("issue create|new", Deny(ISSUE)),
            ("pr|issue comment|edit|review|reopen|ready", POSTS),
            ("pr revert|update-branch", Ask("changes a pull request")),
            ("release create|new|edit|delete|upload|delete-asset", RELEASE),
            ("repo create|new|delete|edit|rename|archive|fork", REPOSITORY),
            ("gist create|new|edit|delete", Ask("changes a gist")),
            ("secret|variable set|delete|remove", SETTINGS),
            ("workflow run|enable|disable", WORKFLOW),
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
        return api_writes(args, &words).then_some(Stop::Ask(program.api));
    }
    let matches = |command: &str| {
        let mut parts = command.split(' ').enumerate();
        parts.all(|(at, part)| {
            words
                .get(at)
                .is_some_and(|w| part.split('|').any(|p| p == *w))
        })
    };
    let (_, answer) = program.commands.iter().find(|(c, _)| matches(c))?;
    Some(match answer {
        Ask(what) => Stop::Ask(what),
        Deny(instead) => (*instead).into(),
    })
}

/// Whether `gh api`, or the same command of another program, sends something.
fn api_writes(args: &[String], words: &[&str]) -> bool {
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
    let sends = args.iter().any(|a| sends.iter().any(|s| a.starts_with(s)));
    let query = words.get(1) == Some(&"graphql") && !args.iter().any(|a| a.contains("mutation"));
    match method {
        Some(m) => !m.eq_ignore_ascii_case("get") && !query,
        None => sends && !query,
    }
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
    let mut i = 0;
    let mut only_dir = true;
    let mut named = true;
    while let Some(arg) = args.get(i).filter(|a| a.starts_with('-')) {
        if ours && only_dir && is_commit_option(arg) {
            named = false;
            break;
        }
        let valued = ["-C", "-c", "--git-dir", "--work-tree", "--namespace"];
        only_dir &= arg == "-C";
        i += if valued.contains(&arg.as_str()) { 2 } else { 1 };
    }
    let sub = if named { args.get(i)? } else { "commit" };
    let given = &args[i + usize::from(named)..];
    let rest = given;
    // With other global options, `cz` hands the whole command to git.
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
    let skips_hooks =
        (has_hooks && has("--no-verify")) || (matches!(sub, "commit" | "am") && short('n'));
    match sub {
        "commit" if checked && skips_hooks => Some(KEEP_HOOKS.into()),
        "commit" if checked => (!harmless(given)).then_some(Stop::Commit),
        "release" if ours && has("--branch") && !harmless(rest) => Some(Stop::Commit),
        "pr" | "ship" | "issue" | "stack" | "queue" | "release" if ours => {
            if !only_dir || harmless(rest) {
                return None;
            }
            match (sub, rest.first().map(String::as_str)) {
                ("pr" | "ship", _) => Some(OPENS_PR),
                ("issue", _) => Some(Stop::Own("opens an issue")),
                ("release", _) if has("--push") => Some(Stop::Own("publishes a release")),
                ("stack", Some("submit")) => Some(Stop::Own("pushes a stack")),
                ("stack", Some("land")) => Some(Stop::Own("merges a pull request")),
                ("queue", Some("add" | "remove")) => Some(Stop::Own("changes the merge queue")),
                _ => None,
            }
        }
        "approve" if ours => {
            Some("Only the user can approve. Ask them to run: cz-rs approve".into())
        }
        "setup" if ours && has("--undo") => Some(Stop::Ask("removes the cz-rs hooks")),
        "setup" if ours && has("--global") => {
            Some(Stop::Ask("changes your settings for all repos"))
        }
        "commit" => {
            // Finishing a merge or amending content writes no new message.
            let long = |a: &String| a.starts_with("--message") || a.starts_with("--file");
            let writes = rest.iter().any(long) || short('m') || short('F');
            let keeps_message = has("--no-edit") && !writes && !skips_hooks;
            let reason = format!("Commit through cz-rs. Run: {RECIPE}");
            match keeps_message {
                _ if harmless(rest) => None,
                true => Some(Stop::Commit),
                false if skips_hooks => Some(reason.into()),
                false => Some(Stop::Raw(reason)),
            }
        }
        _ if skips_hooks => Some(KEEP_HOOKS.into()),
        "push"
            if short('f')
                || rest
                    .iter()
                    .any(|a| a.starts_with("--force") || a.starts_with('+')) =>
        {
            Some("Force-push is blocked. Add a new commit, then run: git push origin HEAD".into())
        }
        "push" if !(short('n') || has("--dry-run") || has("--help")) => Some(PUSHES),
        "reset" if has("--hard") => {
            Some("reset --hard discards work. Run: git stash push -u".into())
        }
        "clean" if (short('f') || has("--force")) && !(short('n') || has("--dry-run")) => Some(
            "clean -f deletes files for good. Set them aside. Run: git stash push -u -- <paths>"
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
    fn denies_destructive_commands_even_through_cz() {
        for c in [
            "git push -f",
            "git push --force-with-lease origin main",
            "git push origin +main",
            "git reset --hard HEAD~1",
            "git clean -fd",
            "cz reset --hard",
            "cz-rs push --force",
            "cz-rs commit --type fix --subject x -- --no-verify",
        ] {
            assert!(inspect(c).is_some(), "{c}");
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
            "cz push --no-verify",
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
            "cz --no-pager commit -m x",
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
            "cz -C dir commit --type fix --subject x",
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
            "cz push",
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
    fn what_cz_publishes_is_known() {
        for c in [
            "cz-rs pr --tested x",
            "cd x && cz ship",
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
            "cz -am 'fix: a b' -- -n",
            "cz-rs -C . --type fix --subject x -- --no-verify",
            "cz-rs --message=x -- --no-verify",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "cz-rs -a",
            "cz-rs --amend",
            "cz -C . -m 'fix: a b'",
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
    fn l4_finds_the_pushes_it_can_place() {
        let found = |c: &str| -> Vec<String> {
            let all = pushes(c).into_iter();
            all.map(|p| format!("{}|{}", p.dir, p.args.join(" ")))
                .collect()
        };
        assert_eq!(found("git push origin main"), ["|origin main"]);
        assert_eq!(found("git add a && timeout 5 cz -C sub push"), ["sub|"]);
        for c in [
            "cd x && git push origin main",
            "git switch -c x && git push",
            "git --git-dir x push",
            "git -C",
            "echo git push",
        ] {
            assert!(found(c).is_empty(), "{c}");
        }
    }
}
