//! Looks for secrets, personal data and files that should not be committed.
//! Findings name the place and the kind, never the value.

mod gitleaks;
mod secret;

use crate::{
    guard::has_short, message::is_agent_email, metrics::Rule, Config, Finding, Level, Repo,
};
use gitleaks::Gitleaks;
use secret::{custom, is_token_char, known_format, secret, Secret};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
    thread,
    time::Duration,
};

/// A longer line is read in parts of this size, so memory stays flat.
const MAX_LINE: u64 = 64 * 1024;
/// How much of one part is read again with the next, for a token that crosses the cut.
const OVERLAP: usize = 1024;
const MAX_FINDINGS: usize = 20;
const MAX_LEAKS: usize = 10_000;
const MAX_FILE: u64 = 5 * 1024 * 1024;
/// At the end of a line that a person accepts. The gitleaks mark counts too.
const MARKS: [&str; 2] = ["cz:allow", "gitleaks:allow"];
const MARKED: &str = " (accepted in the line)";
const CHANGED: &str = "changes what the scanner accepts";

/// How findings name the message of a commit, where a path would stand.
pub(crate) const MESSAGE: &str = "commit message";

/// `[scan.tokens]` in the config: a prefix, and what it starts.
pub type Tokens = BTreeMap<String, Token>;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Token {
    pub name: String,
    /// How many characters follow the prefix at least.
    pub length: usize,
}

/// A secret that `cz-rs scan` found. It says where, never what.
#[derive(Debug, Serialize)]
pub struct Leak {
    /// `commit:path:line`, or `path:line` for a file that was read from disk.
    pub place: String,
    pub path: String,
    pub line: usize,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Whether a remote has the commit. Unknown for a file that was read from disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pushed: Option<bool>,
    /// How a person accepted it: `line`, `config` or `gitleaks`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted: Option<&'static str>,
}

#[derive(Debug, Default, Serialize)]
pub struct Leaks {
    pub findings: Vec<Leak>,
    /// Findings beyond the limit.
    pub more: usize,
    /// What was not read: the paths that the config allows, and files that cannot be opened.
    pub not_scanned: Vec<String>,
    /// Parts of the gitleaks config that were not applied.
    pub notes: Vec<String>,
}

impl Leaks {
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(self).expect("strings serialise")
    }
}

/// What `leaks` reads.
pub enum Source<'a> {
    /// The files in the working tree that git does not ignore.
    Files,
    /// The commits that `git log` lists for this range.
    Range(&'a str),
    /// Every commit of every branch and tag.
    History,
}

/// Looks for secrets only, in more than the next commit.
pub fn leaks(repo: &Repo, config: &Config, source: &Source) -> Result<Leaks, String> {
    if config.rules.secret == Level::Off {
        return Err("the rule `secret` is off in your config, so nothing was scanned".into());
    }
    let mut report = Report::with_gitleaks(repo, config)?;
    let not_scanned = config.scan.allow_paths.clone();
    report.leaks = Some(Leaks {
        not_scanned,
        ..Leaks::default()
    });
    let commits = match source {
        Source::Files => None,
        Source::Range(range) => Some(*range),
        Source::History => Some("--all"),
    };
    if let Some(commits) = commits {
        if commits != "--all" && commits.starts_with('-') {
            return Err(format!("{commits} is not a range of commits"));
        }
        if !repo.output(&["remote"])?.is_empty() {
            let new = repo.output(&["rev-list", commits, "--not", "--remotes", "--"])?;
            report.unpushed = Some(new.lines().map(String::from).collect());
        }
        report.lines(&[&LOG[..], &[commits, "--"]].concat())?;
        report.run_gitleaks(&["git", &format!("--log-opts={commits}")])?;
    } else {
        report.here()?;
        report.run_gitleaks(&["dir"])?;
    }
    let mut leaks = report.leaks.unwrap_or_default();
    leaks.notes = report.notes;
    Ok(leaks)
}

const NOT_SHOWN: &str = "git could not show the changes, so they were not scanned";

/// The messages of commits and the lines they add, each commit after a line with its name. A line
/// of a message starts with a space, so it looks like nothing else.
const LOG: [&str; 16] = [
    "-c",
    "core.quotePath=false",
    "-c",
    "log.showRoot=true",
    "log",
    "--no-relative",
    "-p",
    "--format=commit %H%n%w(0,1,1)%B",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--text",
    // Of a merge, what none of its parents has.
    "--cc",
    "-U0",
    "--no-prefix",
    // Of a deleted file, only its name.
    "--irreversible-delete",
];

/// Whether the finding is about something that only a person may accept: a mark in the line, or
/// a change to what gitleaks accepts.
pub fn is_marked(finding: &Finding) -> bool {
    needs_person(&finding.text)
}

fn needs_person(text: &str) -> bool {
    text.ends_with(MARKED) || text.ends_with(CHANGED)
}

/// Scans what `git commit` with these options adds: the index, or with `--all` or paths what
/// is in the working tree.
pub fn changes(repo: &Repo, config: &Config, git_args: &[String]) -> Result<Vec<Finding>, String> {
    let next = "take the secret out of the file. If it is not one, end its line with `cz:allow`, which a person has to approve";
    Ok(added(repo, config, git_args)?.done_with(next))
}

/// The findings of `changes` that only a person may accept, each with the git blob it is in. The
/// blob changes with the value and does not show it.
pub(crate) fn marked(
    repo: &Repo,
    config: &Config,
    git_args: &[String],
) -> Result<BTreeMap<String, String>, String> {
    Ok(added(repo, config, git_args)?.marked)
}

/// The words between options of `git commit` that are neither options nor their values, so git
/// takes them for paths or patterns.
fn words(options: &[String]) -> Vec<&str> {
    let valued = [
        "--message",
        "--file",
        "--author",
        "--date",
        "--template",
        "--cleanup",
        "--reuse-message",
        "--reedit-message",
        "--fixup",
        "--squash",
        "--trailer",
        "--pathspec-from-file",
    ];
    let mut found = Vec::new();
    let mut options = options.iter();
    while let Some(word) = options.next() {
        let takes_next = match word.strip_prefix('-') {
            None => {
                found.push(word.as_str());
                false
            }
            // Git accepts the start of a long name too.
            Some(long) if long.starts_with('-') => {
                valued.iter().any(|v| v.starts_with(word.as_str()))
            }
            // Of `-am`, the `m` takes the next word. Of `-mtext`, the rest is the value.
            Some(short) => short
                .find(['m', 'F', 'C', 'c', 't', 'u', 'S'])
                .is_some_and(|at| at + 1 == short.len() && !short.ends_with(['u', 'S'])),
        };
        if takes_next {
            options.next();
        }
    }
    found
}

fn added<'a>(
    repo: &'a Repo,
    config: &'a Config,
    git_args: &[String],
) -> Result<Report<'a>, String> {
    let split = git_args.iter().position(|a| a == "--");
    let (options, after) = git_args.split_at(split.unwrap_or(git_args.len()));
    let mut only = words(options);
    only.extend(after.iter().skip(1).map(String::as_str));
    let has = |long: &str, short| {
        options.iter().any(|a| a == long) || has_short("commit", options, short)
    };
    // `git diff` cannot read a list of paths, so then every change is scanned.
    let listed = |a: &String| a.starts_with("--pathspec-from");
    let include = has("--include", 'i') || options.iter().any(listed);
    if include {
        only.clear();
    }
    let all = include || has("--all", 'a') || !only.is_empty();
    let base = match all.then(|| repo.has_ref("HEAD")) {
        None => "--cached".to_string(),
        Some(true) => "HEAD".to_string(),
        // The empty tree, which git knows in every repo.
        Some(false) => repo.output(&["hash-object", "-t", "tree", "--stdin"])?,
    };
    let against = [&[base.as_str(), "--"][..], &only].concat();
    let list = [
        "diff",
        "--name-only",
        "-z",
        "--no-relative",
        "--diff-filter=ACMRT",
    ];
    let names = repo.output(&[&list[..], &against].concat())?;
    let paths: Vec<&str> = names.split('\0').filter(|p| !p.is_empty()).collect();
    if paths.contains(&"cz-rs.toml") {
        // Once committed, a file with a mistake would stop every later commit.
        let text = match all {
            true => {
                fs::read_to_string(repo.root()?.join("cz-rs.toml")).map_err(|e| e.to_string())?
            }
            false => repo.output(&["show", ":cz-rs.toml"])?,
        };
        crate::config::from_layers(&[("cz-rs.toml".into(), text)])?;
    }
    let mut report = Report::with_gitleaks(repo, config)?;
    if repo.has_ref("MERGE_HEAD") {
        // What the other side already committed is not new.
        let theirs: &[&str] = match all {
            true => &["MERGE_HEAD", "--"],
            false => &["--cached", "MERGE_HEAD", "--"],
        };
        let names = repo.output(&[&list[..], theirs].concat())?;
        report.new_here = Some(names.split('\0').map(String::from).collect());
    }
    report.files(&paths, all)?;
    let edited = match config.scan.gitleaks {
        // gitleaks reads its ignore file from disk, so an edit counts before it is committed.
        true => repo.output(&["status", "--porcelain", "--", ":/.gitleaksignore"])?,
        false => String::new(),
    };
    for name in gitleaks::FILES {
        if paths.contains(&name) || edited.ends_with(name) {
            // What git commits, or the file on disk when gitleaks reads it. A deleted one has none.
            let staged = format!(":{name}");
            let blob = match all || config.scan.gitleaks {
                true => Repo::at(repo.root()?).output(&["hash-object", "--", name]),
                false => repo.output(&["rev-parse", &staged]),
            };
            report.blob = blob.unwrap_or_default();
            report.insert(name.into(), Level::Warn, Rule::ScannerMark, CHANGED.into());
        }
    }
    let diff = [
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--text",
        ][..],
        &["-U0", "--no-prefix", "--no-relative", "--full-index"],
        &["--diff-filter=ACMRT"],
        &against,
    ];
    report.marks_count = true;
    report.lines(&diff.concat())?;
    report.run_gitleaks(&["git", "--staged"])?;
    if all {
        report.run_gitleaks(&["git", "--pre-commit"])?;
    }
    Ok(report)
}

/// Whether the text holds a token of a known format.
pub(crate) fn has_token(text: &str) -> bool {
    known_format(text).is_some()
}

/// Scans the message of a commit. Returns what it found, and what only a person may accept, with
/// the blob that git makes of the marked lines.
pub(crate) fn message(
    repo: &Repo,
    config: &Config,
    text: &str,
) -> Result<(Vec<Finding>, BTreeMap<String, String>), String> {
    let is_marked = |line: &&str| MARKS.iter().any(|m| line.contains(m));
    let marked: Vec<_> = text.lines().filter(is_marked).collect();
    let blob = match marked.is_empty() {
        true => String::new(),
        false => repo.blob(&marked.join("\n"))?,
    };
    let read = |report: &mut Report| {
        report.notes.clear();
        report.blob.clone_from(&blob);
        for (number, line) in text.lines().enumerate() {
            report.message_line(number + 1, line);
        }
    };
    let mut report = Report::new(repo, config);
    read(&mut report);
    if report.has_secret {
        // Only now it matters what the repo decided for gitleaks, which takes git to read.
        report = Report::with_gitleaks(repo, config)?;
        read(&mut report);
    }
    let marked = std::mem::take(&mut report.marked);
    let next = "take the secret out of the message. If it is not one, end its line with `cz:allow`, which a person has to approve";
    Ok((report.done_with(next), marked))
}

/// Scans text that is about to be published. `place` names it in the findings.
pub fn text(repo: &Repo, config: &Config, place: &str, text: &str) -> Vec<Finding> {
    let mut report = Report::new(repo, config);
    for (number, line) in text.lines().enumerate() {
        report.line(place, number + 1, line);
    }
    report.done()
}

/// Scans everything that commits not yet on any remote add.
pub fn unpushed(repo: &Repo, config: &Config) -> Result<Vec<Finding>, String> {
    unpushed_from(repo, config, "HEAD")
}

/// `unpushed`, for the commits that lead to `tip`.
pub fn unpushed_from(repo: &Repo, config: &Config, tip: &str) -> Result<Vec<Finding>, String> {
    let mut report = Report::with_gitleaks(repo, config)?;
    if repo.has_ref(tip) {
        let range = [tip, "--not", "--remotes"];
        report.lines(&[&LOG[..], &range].concat())?;
        let new = format!("--log-opts={tip} --not --remotes");
        report.run_gitleaks(&["git", &new])?;
        let names = [
            "-c",
            "log.showRoot=true",
            "log",
            "--no-relative",
            "--format=",
            "--name-only",
            "--cc",
            "-z",
            "--diff-filter=ACMRT",
            tip,
            "--not",
            "--remotes",
        ];
        let names = repo.output(&names)?;
        let paths = names.split(['\0', '\n']).filter(|p| !p.is_empty());
        for path in paths {
            report.file(path);
        }
    }
    let next = "a commit here holds the secret, and no remote has it yet. Take it out of that commit. If anyone else could read it, replace it at its provider";
    Ok(report.done_with(next))
}

/// Untracked files that `.gitignore` should cover, as lines to add to it.
pub fn missing_ignores(repo: &Repo) -> Result<Vec<String>, String> {
    // Streamed, because a forgotten node_modules can hold a million names.
    let list = ["ls-files", "--others", "--exclude-standard", "-z"];
    let mut child = Repo::at(repo.root()?).stream(&list)?;
    let names = BufReader::new(child.stdout.take().expect("stdout is piped"));
    let mut lines = BTreeSet::new();
    for name in names.split(0) {
        let name = name.map_err(|e| e.to_string())?;
        lines.extend(ignore_line(&String::from_utf8_lossy(&name)));
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err("git could not list the new files".into());
    }
    Ok(lines.into_iter().collect())
}

struct Report<'a> {
    repo: &'a Repo,
    config: &'a Config,
    own_email: String,
    found: BTreeMap<(String, String), Finding>,
    /// Findings beyond the limit: those that block, then the rest.
    more: [usize; 2],
    /// While merging, the files that differ from the other side.
    new_here: Option<HashSet<String>>,
    /// The commit that `lines` is in, while it reads a log.
    commit: Option<String>,
    has_secret: bool,
    /// Filled instead of `found` when only secrets are wanted.
    leaks: Option<Leaks>,
    /// Commits that no remote has. `None` without a remote.
    unpushed: Option<HashSet<String>>,
    /// What the repo decided for gitleaks. `None` when it does not use it.
    gitleaks: Option<Gitleaks>,
    /// Whether the lines are new, so that a mark in them is too.
    marks_count: bool,
    /// The new content of the file that `lines` is in, as git names it.
    blob: String,
    /// The findings that need a person, each with its blob.
    marked: BTreeMap<String, String>,
    /// Changed files that a config allows, so they were not read.
    skipped: BTreeSet<String>,
    notes: Vec<String>,
}

impl<'a> Report<'a> {
    fn new(repo: &'a Repo, config: &'a Config) -> Self {
        let own_email = repo.setting("user.email").unwrap_or_default();
        Self {
            repo,
            config,
            own_email: own_email.to_lowercase(),
            found: BTreeMap::new(),
            more: [0; 2],
            new_here: None,
            commit: None,
            has_secret: false,
            leaks: None,
            unpushed: None,
            gitleaks: None,
            marks_count: false,
            blob: String::new(),
            marked: BTreeMap::new(),
            skipped: BTreeSet::new(),
            notes: Vec::new(),
        }
    }

    fn with_gitleaks(repo: &'a Repo, config: &'a Config) -> Result<Self, String> {
        let mut report = Self::new(repo, config);
        report.gitleaks = gitleaks::load(repo)?;
        if let (true, Some(own)) = (config.scan.own_only, &mut report.gitleaks) {
            own.accept_nothing();
        }
        let Some(own) = &report.gitleaks else {
            return Ok(report);
        };
        let mut missed = own.unread.clone();
        let mut next = "";
        if !own.rules.is_empty() && !config.scan.gitleaks {
            missed.push(format!("the rules {}", own.rules.join(", ")));
            next = ". To apply rules, install gitleaks and set `gitleaks = true` under [scan] in cz-rs.toml";
        }
        if !missed.is_empty() {
            let text = format!(
                "not applied from .gitleaks.toml: {}{next}",
                missed.join(", ")
            );
            report.notes.push(text);
        }
        Ok(report)
    }

    /// Adds what gitleaks finds and this scanner did not.
    fn run_gitleaks(&mut self, args: &[&str]) -> Result<(), String> {
        if !self.config.scan.gitleaks || self.config.rules.secret == Level::Off {
            return Ok(());
        }
        let own = self.gitleaks.get_or_insert_default();
        let Some(hits) = gitleaks::run(self.repo, own, args)? else {
            let text = "gitleaks is not installed, so its rules were not applied".to_string();
            if !self.notes.contains(&text) {
                self.notes.push(text);
            }
            return Ok(());
        };
        for (path, line, rule, commit) in hits {
            let place = format!("{path}:{line}");
            let known = match &self.leaks {
                Some(leaks) => {
                    let same = |l: &Leak| l.path == path && l.line == line && l.commit == commit;
                    leaks.findings.iter().any(same)
                }
                None => self.found.keys().any(|(at, _)| *at == place),
            };
            if !known && !self.allowed(&path) {
                self.commit = commit;
                let kind = format!("{rule} (gitleaks)");
                let secret = Secret {
                    kind: &kind,
                    rule: "",
                    value: "",
                };
                self.record(&path, line, &secret, false);
            }
        }
        self.commit = None;
        Ok(())
    }

    fn allowed(&self, path: &str) -> bool {
        // A quoted path comes from the diff and is not in the set, so it is scanned.
        let old = |new: &HashSet<String>| !path.starts_with('"') && !new.contains(path);
        self.new_here.as_ref().is_some_and(old) || self.skips(path)
    }

    /// Whether a config says not to read this path.
    fn skips(&self, path: &str) -> bool {
        if self.gitleaks.as_ref().is_some_and(|g| g.allows_path(path)) {
            return true;
        }
        let allow = &self.config.scan.allow_paths;
        allow
            .iter()
            .any(|a| path == a || (a.ends_with('/') && path.starts_with(a.as_str())))
    }

    fn add(&mut self, place: String, level: Level, rule: Rule, what: &str) {
        self.insert(place, self.config.effective(level), rule, what.into());
    }

    fn insert(&mut self, place: String, level: Level, rule: Rule, what: String) {
        if level == Level::Off {
            return;
        }
        let text = format!("{place}: {what}");
        let marked = needs_person(&text);
        if marked {
            self.marked.insert(text.clone(), self.blob.clone());
        }
        // Counted per level, so that many warnings cannot push out what blocks. What a person has
        // to see is never left out.
        let same = self.found.values().filter(|f| f.level == level).count();
        if !marked
            && same >= MAX_FINDINGS
            && !self.found.contains_key(&(place.clone(), what.clone()))
        {
            self.more[usize::from(level != Level::Block)] += 1;
            return;
        }
        self.found
            .insert((place, what), Finding { level, rule, text });
    }

    fn file(&mut self, path: &str) {
        let rules = &self.config.rules;
        if self.skips(path) {
            self.skipped.insert(path.into());
        } else if self.allowed(path) {
        } else if let Some(what) = risky_file(path) {
            self.add(path.into(), rules.risky_file, Rule::RiskyFile, what);
        } else if let Some((what, _)) = junk_file(path) {
            self.add(path.into(), rules.junk_file, Rule::JunkFile, what);
        }
    }

    fn files(&mut self, paths: &[&str], all: bool) -> Result<(), String> {
        let root = self.repo.root()?;
        let skipped = paths.iter().filter(|p| self.skips(p));
        self.skipped = skipped.map(|p| p.to_string()).collect();
        let checked: Vec<_> = paths.iter().filter(|p| !self.allowed(p)).collect();
        let sizes = if all {
            let size = |p: &&&str| fs::symlink_metadata(root.join(p)).map(|m| m.len()).ok();
            checked.iter().map(size).collect()
        } else {
            let staged: Vec<_> = checked.iter().map(|p| format!(":{p}")).collect();
            self.repo.sizes(&staged)?
        };
        for (path, size) in checked.into_iter().copied().zip(sizes) {
            self.file(path);
            if size.is_some_and(|s| s > MAX_FILE) && !(all && self.in_lfs(&root, path)) {
                self.add(
                    path.into(),
                    self.config.rules.large_file,
                    Rule::LargeFile,
                    "larger than 5 MB",
                );
            }
        }
        let mut list = vec!["--literal-pathspecs", "ls-files", "--cached", "--ignored"];
        list.extend(["--exclude-standard", "-z", "--"]);
        // Asks about these files only. Without names git checks the whole repo, which is needed
        // when they do not fit on a command line or are not UTF-8.
        let length: usize = paths.iter().map(|p| p.len() + 1).sum();
        if length < 8_000 && !paths.iter().any(|p| p.contains('\u{fffd}')) {
            list.extend(paths);
        }
        let ignored = Repo::at(root).output(&list)?;
        for path in ignored.split('\0').filter(|p| paths.contains(p)) {
            if !self.allowed(path) {
                self.add(
                    path.into(),
                    self.config.rules.ignored_file,
                    Rule::IgnoredFile,
                    "listed in .gitignore",
                );
            }
        }
        Ok(())
    }

    /// Git LFS commits a short pointer instead of the file.
    fn in_lfs(&self, root: &Path, path: &str) -> bool {
        let filter = Repo::at(root).output(&["check-attr", "filter", "--", path]);
        filter.is_ok_and(|f| f.ends_with(": lfs"))
    }

    fn lines(&mut self, diff: &[&str]) -> Result<(), String> {
        // `--all` also reads the worktrees, and git gives up before the first line when another
        // call adds or removes one.
        let mut left = if diff.contains(&"--all") { 50 } else { 0 };
        while !self.lines_once(diff)? {
            if left == 0 {
                return Err(NOT_SHOWN.into());
            }
            left -= 1;
            thread::sleep(Duration::from_millis(40));
        }
        Ok(())
    }

    /// False when git failed without showing anything.
    fn lines_once(&mut self, diff: &[&str]) -> Result<bool, String> {
        let mut empty = true;
        let mut child = self.repo.stream(diff)?;
        let mut input = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let (mut path, mut skip, mut number) = (String::new(), true, 0usize);
        // Counts from the hunk header tell added text from headers that look like it.
        let mut added = 0usize;
        // A merge has a column of signs for each parent.
        let mut signs = 1;
        // Lines read of a commit message, while in one.
        let mut told = None;
        let mut buffer = Vec::new();
        while let Some(whole) = read_part(&mut input, &mut buffer)? {
            empty = false;
            let line = decode(&buffer);
            let line = line.trim_end_matches(['\n', '\r']);
            let sign = line.as_bytes().get(..signs).unwrap_or_default();
            let is_added = added > 0 && !sign.is_empty() && sign.iter().all(|&s| s == b'+');
            if added > 0 {
                if is_added && !skip {
                    self.line(&path, number, &line[signs..]);
                }
                // Settings and the environment can add context lines despite `-U0`.
                if !sign.contains(&b'-') && !line.starts_with('\\') {
                    number += 1;
                    added -= 1;
                }
            } else if let (Some(count), Some(text)) = (told.as_mut(), line.strip_prefix(' ')) {
                *count += 1;
                (path, number) = (MESSAGE.into(), *count + 1);
                self.message_line(*count, text);
            } else if let Some((_, new)) =
                line.strip_prefix("index ").and_then(|i| i.split_once(".."))
            {
                self.blob = new.split(' ').next().unwrap_or(new).into();
            } else if let Some(name) = line.strip_prefix("+++ ") {
                let name = name.trim_end_matches('\t');
                path = name.trim_matches('"').into();
                skip = self.allowed(if name.starts_with('"') { name } else { &path });
            } else if let Some((start, count)) = hunk(line) {
                (number, added) = (start, count);
                signs = line.bytes().take_while(|&b| b == b'@').count() - 1;
            } else if let Some(name) = line.strip_prefix("diff --cc ") {
                told = None;
                path = name.trim_matches('"').into();
                skip = self.allowed(name);
            } else if line == "Binary files differ" && !skip {
                self.not_shown(&path);
            } else if let Some(commit) = line.strip_prefix("commit ") {
                (self.commit, told) = (Some(commit.into()), Some(0));
            } else if line.starts_with("diff --") {
                told = None;
            }
            if !whole {
                let is_told = told.is_some_and(|count| count > 0);
                let place = (is_told || (is_added && !skip)).then_some((path.as_str(), number - 1));
                self.rest_of_line(&mut input, &mut buffer, place)?;
            }
        }
        match child.wait().map_err(|e| e.to_string())?.success() {
            false if !empty => Err(NOT_SHOWN.into()),
            done => Ok(done),
        }
    }

    /// Names a file of a merge that git takes for binary, because it shows no lines of it there.
    fn not_shown(&mut self, path: &str) {
        let commit = self.commit.as_deref().unwrap_or_default();
        let place = format!("{}:{path}", commit.get(..12).unwrap_or(commit));
        match &mut self.leaks {
            Some(leaks) => leaks.not_scanned.push(place),
            None => self.notes.push(format!("binary, not scanned: {place}")),
        }
    }

    /// Reads the files in the working tree.
    fn here(&mut self) -> Result<(), String> {
        let root = self.repo.root()?;
        let list = ["ls-files", "-z", "--cached", "--others"];
        let list = [&list[..], &["--exclude-standard", "--deduplicate"]].concat();
        let mut child = Repo::at(&root).stream(&list)?;
        let names = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let mut buffer = Vec::new();
        for name in names.split(0) {
            let name = name.map_err(|e| e.to_string())?;
            let path = String::from_utf8_lossy(&name);
            let file = root.join(path.as_ref());
            // A deleted file, a link or a submodule holds nothing to read. A name that is not
            // UTF-8 looks deleted.
            let is_file = file.symlink_metadata().is_ok_and(|m| m.is_file());
            if self.allowed(&path) || (!is_file && !path.contains('\u{fffd}')) {
                continue;
            }
            match File::open(&file) {
                Ok(file) => self.whole_file(&path, file, &mut buffer)?,
                Err(_) => {
                    let leaks = self.leaks.get_or_insert_default();
                    leaks.not_scanned.push(path.into_owned());
                }
            }
        }
        match child.wait().map_err(|e| e.to_string())?.success() {
            true => Ok(()),
            false => Err("git could not list the files".into()),
        }
    }

    fn whole_file(&mut self, path: &str, file: File, buffer: &mut Vec<u8>) -> Result<(), String> {
        let mut input = BufReader::with_capacity(MAX_LINE as usize, file);
        let mut number = 0;
        while let Some(whole) = read_part(&mut input, buffer)? {
            number += 1;
            let line = decode(buffer);
            self.line(path, number, line.trim_end_matches(['\n', '\r']));
            if !whole {
                self.rest_of_line(&mut input, buffer, Some((path, number)))?;
            }
        }
        Ok(())
    }

    /// Reads on to the end of a long line, and looks for secrets when it has a place.
    fn rest_of_line(
        &mut self,
        input: &mut impl BufRead,
        buffer: &mut Vec<u8>,
        place: Option<(&str, usize)>,
    ) -> Result<(), String> {
        loop {
            buffer.drain(..buffer.len().saturating_sub(OVERLAP));
            let Some(whole) = read_more(input, buffer)? else {
                return Ok(());
            };
            if let Some((path, number)) = place {
                self.secret(path, number, &decode(buffer));
            }
            if whole {
                return Ok(());
            }
        }
    }

    fn line(&mut self, path: &str, number: usize, text: &str) {
        let binary = text.contains('\0');
        if self.secret(path, number, text) || self.leaks.is_some() || binary {
            return;
        }
        if self.marks_count && self.gitleaks.is_some() && text.contains(MARKS[1]) {
            let what = format!("mark that hides the line from gitleaks{MARKED}");
            self.insert(
                format!("{path}:{number}"),
                Level::Warn,
                Rule::ScannerMark,
                what,
            );
        }
        if let Some(what) = personal(text, &self.own_email) {
            let level = self.config.effective(self.config.rules.personal_data);
            // A warning needs no mark.
            let marked = level == Level::Block && MARKS.iter().any(|m| text.contains(m));
            let (level, end) = if marked {
                (Level::Warn, MARKED)
            } else {
                (level, "")
            };
            self.insert(
                self.place(path, number),
                level,
                Rule::PersonalData,
                format!("{what}{end}"),
            );
        }
    }

    fn message_line(&mut self, number: usize, text: &str) {
        // `Signed-off-by:` and the like are there to hold an address.
        let key = text.split_once(": ").map(|t| t.0.to_ascii_lowercase());
        if key.is_some_and(|k| k == "cc" || (k.ends_with("-by") && !k.contains(' '))) {
            self.secret(MESSAGE, number, text);
        } else {
            self.line(MESSAGE, number, text);
        }
    }

    /// Where a finding is. Of a past message, the commit has to be in it.
    fn place(&self, path: &str, number: usize) -> String {
        match &self.commit {
            Some(commit) if path == MESSAGE || self.leaks.is_some() => {
                format!("{}:{path}:{number}", commit.get(..12).unwrap_or(commit))
            }
            _ => format!("{path}:{number}"),
        }
    }

    /// Whether the text holds a secret. Records it with what a person decided about it.
    fn secret(&mut self, path: &str, number: usize, text: &str) -> bool {
        let config = self.config;
        let own = || custom(&config.scan.tokens, text);
        let found = match text.contains('\0') {
            true => known_format(text),
            false => secret(path, text),
        };
        let Some(secret) = found.or_else(own) else {
            return false;
        };
        let marked = MARKS.iter().any(|m| text.contains(m));
        self.record(path, number, &secret, marked);
        true
    }

    fn record(&mut self, path: &str, number: usize, secret: &Secret, marked: bool) {
        let (config, what) = (self.config, secret.kind);
        let commit = self.commit.as_deref();
        let place = match commit {
            Some(commit) => format!("{}:{path}:{number}", commit.get(..12).unwrap_or(commit)),
            None => format!("{path}:{number}"),
        };
        let scan = &config.scan;
        let value = secret.value.to_lowercase();
        let in_config = (commit.is_some() && scan.accept.contains(&place))
            || scan
                .allow_words
                .iter()
                .any(|w| value.contains(&w.to_lowercase()))
            || scan
                .allow_kinds
                .iter()
                .any(|k| k == what || k == secret.rule);
        let in_gitleaks = |g: &Gitleaks| g.accepts(secret, commit, &format!("{path}:{number}"));
        let accepted = match () {
            () if in_config => Some("config"),
            () if self.gitleaks.as_ref().is_some_and(in_gitleaks) => Some("gitleaks"),
            () => marked.then_some("line"),
        };
        if let Some(leaks) = &mut self.leaks {
            let same = |l: &Leak| l.place == place && l.kind == what;
            if leaks.findings.last().is_some_and(same) {
            } else if leaks.findings.len() == MAX_LEAKS {
                leaks.more += 1;
            } else {
                let new = self.unpushed.as_ref();
                leaks.findings.push(Leak {
                    place,
                    path: path.into(),
                    line: number,
                    kind: what.into(),
                    pushed: commit.map(|c| new.is_some_and(|new| !new.contains(c))),
                    commit: commit.map(String::from),
                    accepted,
                });
            }
            return;
        }
        let level = config.effective(config.rules.secret);
        let (level, end) = match accepted {
            _ if level == Level::Off => return,
            Some("config") => (Level::Warn, " (accepted in the config)"),
            Some("gitleaks") => (Level::Warn, " (accepted for gitleaks)"),
            Some(_) if level == Level::Block => (Level::Warn, MARKED),
            _ => (level, ""),
        };
        self.has_secret |= level == Level::Block;
        self.insert(
            self.place(path, number),
            level,
            Rule::Secret,
            format!("{what}{end}"),
        );
    }

    /// `done`, and after a secret also what to do about it.
    fn done_with(self, next: &str) -> Vec<Finding> {
        let has_secret = self.has_secret;
        let mut found = self.done();
        if has_secret {
            let (level, rule, text) = (Level::Block, Rule::Secret, next.into());
            found.push(Finding { level, rule, text });
        }
        found
    }

    fn done(mut self) -> Vec<Finding> {
        if !self.skipped.is_empty() {
            let shown: Vec<_> = self.skipped.iter().take(5).cloned().collect();
            let mut text = shown.join(", ");
            if self.skipped.len() > shown.len() {
                text += &format!(" and {} more", self.skipped.len() - shown.len());
            }
            let why = "not scanned, because the config allows it";
            self.notes.push(format!("{why}: {text}"));
        }
        let mut found: Vec<_> = self.found.into_values().collect();
        let levels = [Level::Block, Level::Warn];
        for (more, level) in self.more.into_iter().zip(levels) {
            if more > 0 {
                let text = format!("and {more} more");
                // The usage counts hold each rule once, so a rule already listed adds nothing.
                let listed = found.iter().find(|f| f.level == level);
                let rule = listed.map_or(Rule::Other, |f| f.rule);
                found.push(Finding { level, rule, text });
            }
        }
        // Never a reason to stop, also in strict mode: nobody can fix them in this commit.
        let (level, rule) = (Level::Warn, Rule::NotScanned);
        let notes = self.notes.into_iter();
        found.extend(notes.map(|text| Finding { level, rule, text }));
        found
    }
}

/// Reads one line, or the first part of a long one. Says whether that was the whole line, and
/// `None` at the end of the input.
fn read_part(input: &mut impl BufRead, buffer: &mut Vec<u8>) -> Result<Option<bool>, String> {
    buffer.clear();
    read_more(input, buffer)
}

fn read_more(input: &mut impl BufRead, buffer: &mut Vec<u8>) -> Result<Option<bool>, String> {
    let read = input.take(MAX_LINE).read_until(b'\n', buffer);
    let read = read.map_err(|e| e.to_string())?;
    let whole = buffer.last() == Some(&b'\n') || (read as u64) < MAX_LINE;
    Ok((read > 0).then_some(whole))
}

/// The text of a line. UTF-16 loses its zero bytes. Other zero bytes stay: they are the sign of
/// binary data, where only formats with a clear shape count.
fn decode(line: &[u8]) -> Cow<'_, str> {
    if !line.contains(&0) {
        return String::from_utf8_lossy(line);
    }
    let zero = |at: Option<usize>| at.and_then(|at| line.get(at)) == Some(&0);
    let is_half = |at: usize| {
        let beside = zero(at.checked_sub(1)) || zero(Some(at + 1));
        line[at] == 0 && !beside && (zero(at.checked_sub(2)) || zero(Some(at + 2)))
    };
    let kept = (0..line.len()).filter(|&at| !is_half(at));
    // Nothing that counts here is outside ASCII, and one byte for each keeps binary data small.
    let ascii = |at: usize| if line[at].is_ascii() { line[at] } else { 1 };
    let kept: String = kept.map(|at| char::from(ascii(at))).collect();
    kept.into()
}

/// Start line and count of the added side of `@@ -a,b +c,d @@`, or of the longer form of a merge.
fn hunk(line: &str) -> Option<(usize, usize)> {
    let side = line.strip_prefix("@@")?.trim_start_matches('@');
    let side = side.strip_prefix(" -")?.split_once(" +")?.1;
    let side = side.split_once(" @@")?.0;
    let (start, count) = side.split_once(',').unwrap_or((side, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn risky_file(path: &str) -> Option<&'static str> {
    let name = file_name(path).to_lowercase();
    let sample = ["example", "sample", "template", "dist", "defaults"];
    if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") {
        let is_sample = name.split('.').any(|part| sample.contains(&part));
        return (!is_sample).then_some("environment file, it usually holds secrets");
    }
    let keys = [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
        ".ppk",
    ];
    let key_names = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
    if keys.iter().any(|k| name.ends_with(k)) || key_names.contains(&name.as_str()) {
        return Some("key or certificate store");
    }
    let stores = [
        ".netrc",
        ".pypirc",
        ".npmrc",
        ".pgpass",
        ".htpasswd",
        ".git-credentials",
        "credentials.json",
        "auth.json",
        "service-account.json",
        "kubeconfig",
        "terraform.tfstate",
        "terraform.tfvars",
    ];
    if stores.contains(&name.as_str()) {
        return Some("credential store");
    }
    let data = [".sqlite", ".sqlite3", ".db", ".dump", ".rdb", ".bak"];
    let is_data = data.iter().any(|d| name.ends_with(d));
    is_data.then_some("database or backup, it may hold real data")
}

/// What is wrong with the file, and the `.gitignore` line that covers it.
pub(crate) fn junk_file(path: &str) -> Option<(&'static str, &'static str)> {
    let folders = [
        ("node_modules", "node_modules/"),
        ("__pycache__", "__pycache__/"),
        (".venv", ".venv/"),
        (".pytest_cache", ".pytest_cache/"),
        (".mypy_cache", ".mypy_cache/"),
        (".ruff_cache", ".ruff_cache/"),
        (".terraform", ".terraform/"),
        (".gradle", ".gradle/"),
        (".next", ".next/"),
    ];
    let mut parts: Vec<_> = path.trim_end_matches('/').split('/').collect();
    let name = if path.ends_with('/') {
        ""
    } else {
        parts.pop()?
    };
    if let Some((_, line)) = folders.iter().find(|(f, _)| parts.contains(f)) {
        return Some(("dependency or cache folder", line));
    }
    match name {
        ".DS_Store" => return Some(("system file", ".DS_Store")),
        "Thumbs.db" => return Some(("system file", "Thumbs.db")),
        "desktop.ini" => return Some(("system file", "desktop.ini")),
        _ => {}
    }
    let ends = [
        (".log", "*.log"),
        (".pyc", "*.pyc"),
        (".swp", "*.swp"),
        (".orig", "*.orig"),
    ];
    let (_, line) = ends.iter().find(|(end, _)| name.ends_with(end))?;
    Some(("generated or temporary file", line))
}

fn ignore_line(path: &str) -> Option<String> {
    if let Some((_, line)) = junk_file(path) {
        return Some(line.into());
    }
    risky_file(path)?;
    let name = file_name(path);
    Some(match name.starts_with(".env") {
        true => ".env*\n!.env.example".into(),
        false => name.into(),
    })
}

fn personal(text: &str, own_email: &str) -> Option<&'static str> {
    if text
        .match_indices('@')
        .any(|(at, _)| is_private_email(text, at, own_email))
    {
        return Some("email address");
    }
    let has_digit = text.bytes().any(|b| b.is_ascii_digit());
    let numbers = if has_digit { text } else { "" };
    let digits = |c: char| c.is_ascii_digit() || c == ' ' || c == '-';
    let mut start = 0;
    for run in numbers.split(|c| !digits(c)) {
        let (before, after) = (&text[..start], &text[start + run.len()..]);
        start += run.len() + after.chars().next().map_or(0, char::len_utf8);
        if run.len() < 15 {
            continue;
        }
        // Part of a longer value: a fraction such as 0.4111, or a hash.
        let digit = |c: char| c.is_ascii_digit();
        let joined = |c: char| c == '.' || c.is_ascii_alphanumeric();
        if (run.starts_with(digit) && before.ends_with(joined))
            || (run.ends_with(digit) && after.starts_with(|c: char| c.is_ascii_alphanumeric()))
        {
            continue;
        }
        let run = run.trim_matches([' ', '-']);
        let groups: Vec<_> = run.split([' ', '-']).map(str::len).collect();
        let grouped = matches!(groups[..], [15 | 16] | [4, 4, 4, 4] | [4, 6, 5]);
        let number: Vec<u32> = run.chars().filter_map(|c| c.to_digit(10)).collect();
        // American Express has 15 digits, the other issuers 16.
        let issued = match number[..] {
            [3, 4 | 7, ..] => number.len() == 15,
            [4, ..] | [5, 1..=5, ..] | [3, 5, ..] | [6, 0, 1, 1, ..] | [6, 4 | 5, ..] => {
                number.len() == 16
            }
            _ => false,
        };
        if grouped && issued && luhn(&number) {
            return Some("card number");
        }
    }
    if numbers
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(is_iban)
    {
        return Some("bank account number");
    }
    let is_phone = |(at, _): (usize, &str)| {
        let run = &text[at + 1..];
        let run = &run[..run.find(|c| !digits(c)).unwrap_or(run.len())];
        let count = run.chars().filter(char::is_ascii_digit).count();
        let free = !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || ")]".contains(c));
        free && (10..=15).contains(&count) && !run.starts_with([' ', '-', '0'])
    };
    if text.match_indices('+').any(is_phone) {
        return Some("phone number");
    }
    let is_home = |start: &str| {
        text.match_indices(start).any(|(at, _)| {
            let rest = &text[at + start.len()..];
            let name = &rest[..rest.find(|c| !is_token_char(c)).unwrap_or(rest.len())];
            let shared = [
                "user",
                "username",
                "you",
                "me",
                "runner",
                "ubuntu",
                "node",
                "app",
                "shared",
                "public",
                "default",
                "vscode",
                "coder",
                "circleci",
                "ec2-user",
                "appuser",
                "nonroot",
                "jovyan",
                "linuxbrew",
            ];
            // After a host or a folder it is a page or a route.
            let whole = !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
            whole && name.len() > 1 && !shared.contains(&name.to_lowercase().as_str())
        })
    };
    let home = is_home("/home/") || is_home("/Users/") || is_home("C:\\Users\\");
    let home = home || is_home("C:\\\\Users\\\\");
    home.then_some("home folder path, it shows a user name")
}

fn is_private_email(text: &str, at: usize, own_email: &str) -> bool {
    let is_part = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let start = text[..at].rfind(|c| !is_part(c)).map_or(0, |i| {
        i + text[i..].chars().next().map_or(1, char::len_utf8)
    });
    let rest = &text[at + 1..];
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || ".-".contains(c)));
    let domain = rest[..end.unwrap_or(rest.len())]
        .trim_end_matches('.')
        .to_lowercase();
    let name = text[start..at].to_lowercase();
    // `git@host:path` is an address for ssh, and a purely numeric ending is a version.
    let ending = domain.rsplit('.').next().unwrap_or_default();
    let real = domain.contains('.')
        && ending.len() >= 2
        && ending.chars().all(|c| c.is_ascii_alphabetic());
    let reserved = |d: &&str| domain == **d || domain.ends_with(&format!(".{d}"));
    // `logo@2x.png`, `getty@tty1.service` and Kotlin's `this@Screen.close()` are not addresses.
    let files = [
        "png", "jpg", "jpeg", "gif", "webp", "svg", "service", "socket", "timer",
    ];
    let nobody = |part: &str| part.contains("noreply") || part.contains("no-reply");
    let safe = ["example.com", "example.org", "example.net"]
        .iter()
        .any(reserved)
        || ["example", "test", "invalid", "localhost", "local"].contains(&ending)
        || files.contains(&ending)
        || nobody(&name)
        || nobody(&domain)
        || is_agent_email(&format!("{name}@{domain}"))
        || ["git", "this", "super"].contains(&name.as_str());
    real && !name.is_empty() && !safe && format!("{name}@{domain}") != own_email
}

fn luhn(number: &[u32]) -> bool {
    let sum: u32 = number
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 0 {
                d
            } else {
                d * 2 / 10 + d * 2 % 10
            }
        })
        .sum();
    sum.is_multiple_of(10) && number.iter().any(|&d| d != number[0])
}

fn is_iban(word: &str) -> bool {
    let bytes = word.as_bytes();
    let shaped = (15..=34).contains(&bytes.len())
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..4].iter().all(u8::is_ascii_digit)
        && !bytes.iter().any(u8::is_ascii_lowercase);
    if !shaped {
        return false;
    }
    let moved = bytes[4..].iter().chain(&bytes[..4]);
    let rest = moved.fold(0u32, |rest, &b| match b {
        b'0'..=b'9' => (rest * 10 + u32::from(b - b'0')) % 97,
        _ => (rest * 100 + u32::from(b - b'A') + 10) % 97,
    });
    rest == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s3_finds_personal_data() {
        let at = "@";
        for line in [
            format!("mail jane.doe{at}gmail.com now"),
            format!("card 4111 1111 1111 {}", 1111),
            format!("GB82WEST1234569876{}", 5432),
            format!("call +2126{} today", 12345678),
            format!("open /home/{}/notes", "jane"),
        ] {
            assert!(personal(&line, "").is_some(), "{line}");
        }
    }

    #[test]
    fn s3_lets_ordinary_text_pass() {
        let own = format!("me{}corp.io", "@");
        for line in [
            "a@example.com",
            "1+x@users.noreply.github.com",
            "git@github.com:a/b.git",
            "react@18.2.0 and pkg@latest",
            "@media (min-width: 10px)",
            "sha 3d3c42e5aac5ba805825da76410c181273ba90b1",
            "1234567890123456 not a card",
            "2026-12-28 22:14:42 +0100",
            "x + 1234567890",
            "/home/runner/work",
            own.as_str(),
        ] {
            assert_eq!(personal(line, &own), None, "{line}");
        }
    }

    #[test]
    fn s4_sorts_files() {
        for path in [
            ".env",
            "a/.env.production",
            "certs/x.pem",
            "id_ed25519",
            "x.sqlite3",
            ".npmrc",
        ] {
            assert!(risky_file(path).is_some(), "{path}");
        }
        for path in [
            ".env.example",
            "a/.env.sample",
            "src/env.rs",
            "monkey.rs",
            "keys.md",
        ] {
            assert_eq!(risky_file(path), None, "{path}");
        }
        assert!(junk_file("web/node_modules/a/b.js").is_some());
        assert!(junk_file("node_modules/").is_some());
        assert!(junk_file("a/.DS_Store").is_some());
        assert_eq!(junk_file("src/node_modules.rs"), None);
        assert_eq!(junk_file("docs/log.md"), None);
    }

    #[test]
    fn s3_lets_lookalikes_pass() {
        let at = "@";
        for line in [
            format!("noreply{at}anthropic.com"),
            format!("cursoragent{at}cursor.com, aider{at}aider.chat"),
            format!("maps-noreply{at}google.com"),
            format!("1+x{at}users.noreply.gitlab.com"),
            format!("url(logo{at}2x.png)"),
            format!("this{at}MainActivity.finish()"),
            format!("getty{at}tty1.service"),
            format!("jane{at}mail.example.com"),
            "const EULER: f64 = 0.4111111111111111;".into(),
            "476837158203125, 6290184345309700,".into(),
            "[4, 1] 41 11 11 11 11 11 11 11".into(),
            "https://site.io/home/dashboard".into(),
            "WORKDIR /home/vscode/app".into(),
        ] {
            assert_eq!(personal(&line, ""), None, "{line}");
        }
        for line in [
            "x = \"C:\\\\Users\\\\jane\\\\x\"",
            "amex 3782 822463 10005",
            "visa 4111-1111-1111-1111,",
        ] {
            assert!(personal(line, "").is_some(), "{line}");
        }
    }

    #[test]
    fn s7_an_ignore_line_covers_its_file() {
        assert_eq!(ignore_line("a/desktop.ini").as_deref(), Some("desktop.ini"));
    }
}
