//! Runs the repo's own linters, formatters and tests at git hooks, by hand and in CI.
//!
//! Two rules keep it safe. A job runs only after a person accepted its exact text. And the
//! user's unstaged work is never moved: when it is in the way, jobs run in a copy of what is
//! being committed, so there is nothing to restore after a crash.

use crate::{git::at, lefthook, setup::common_dir, Config, Error, Repo};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{self, Child, Command, Stdio},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_LOG: u64 = 10 << 20;
const SHOWN_LINES: usize = 20;
/// Bytes of file names for one call. Windows allows 32 KB for a whole command line, macOS 1 MB.
const MAX_ARGS: usize = if cfg!(windows) { 24_000 } else { 128_000 };
const AT_ONCE: usize = 4;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Hook {
    #[default]
    PreCommit,
    CommitMsg,
    PrePush,
}

impl Hook {
    pub const ALL: [Self; 3] = [Self::PreCommit, Self::CommitMsg, Self::PrePush];

    pub fn name(self) -> &'static str {
        match self {
            Self::PreCommit => "pre-commit",
            Self::CommitMsg => "commit-msg",
            Self::PrePush => "pre-push",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Skip {
    Always,
    Merge,
    Rebase,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// A line for `sh`. `{files}` becomes the files, `{message}` the commit message file.
    pub run: String,
    #[serde(default)]
    pub on: Hook,
    /// Git patterns. Empty means every file.
    #[serde(default)]
    pub files: Vec<String>,
    /// Stage what it changes in the files being committed.
    #[serde(default)]
    pub fix: bool,
    #[serde(default)]
    pub skip: Vec<Skip>,
    /// In seconds.
    #[serde(default = "five_minutes")]
    pub timeout: u64,
}

fn five_minutes() -> u64 {
    300
}

pub type Jobs = BTreeMap<String, Job>;

/// Refuses what would silently never run, or run on the wrong thing.
pub(crate) fn validate(jobs: &Jobs) -> Result<(), String> {
    for (name, job) in jobs {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        let has = |mark| job.run.contains(mark);
        let quoted;
        let why = if name.is_empty() || !name.chars().all(plain) {
            "a job name has only letters, digits, - and _"
        } else if Hook::ALL.iter().any(|h| h.name() == name) {
            "a job cannot have the name of a hook"
        } else if job.run.trim().is_empty() {
            "`run` is empty"
        } else if job.on == Hook::CommitMsg && (has("{files}") || !job.files.is_empty()) {
            "a commit-msg job gets {message}, not files"
        } else if job.on != Hook::CommitMsg && has("{message}") {
            "only a commit-msg job gets {message}"
        } else if job.on != Hook::PreCommit && job.fix {
            "`fix` works only on pre-commit"
        } else if job.files.iter().any(|p| p.contains('{')) {
            "git patterns have no braces, list them: files = [\"*.js\", \"*.ts\"]"
        } else if let Some(mark) = MARKS.into_iter().find(|mark| is_quoted(&job.run, mark)) {
            quoted = format!("{mark} is inside quotes, so the names do not arrive. Hand them on: sh -c '... \"$@\"' sh {mark}");
            &quoted
        } else {
            continue;
        };
        return Err(format!("jobs.{name}: {why}"));
    }
    Ok(())
}

const MARKS: [&str; 2] = ["{files}", "{message}"];

/// Whether `mark` stands inside a quoted text. It becomes `"$@"`, which there is lost, empty or
/// split into words. In quotes of its own, and in `"$(...)"`, it is fine.
fn is_quoted(run: &str, mark: &str) -> bool {
    // What is open: a quote, a bracket or a backtick, and where it starts.
    let mut open: Vec<(u8, usize)> = Vec::new();
    let text = run.as_bytes();
    let mut at = 0;
    while at < text.len() {
        let (top, start) = open.last().copied().unwrap_or((b'(', 0));
        let in_quotes = matches!(top, b'\'' | b'"');
        if run[at..].starts_with(mark) {
            let (before, after) = (
                at.checked_sub(1).map(|i| text[i]),
                text.get(at + mark.len()),
            );
            let has_own = matches!(before, Some(b'\'' | b'"')) && before.as_ref() == after;
            if in_quotes != has_own || (in_quotes && start + 1 != at) {
                return true;
            }
            at += mark.len();
            continue;
        }
        let word_starts = at == 0 || b" \t\n;&|(".contains(&text[at - 1]);
        match text[at] {
            c if c == top && c != b'(' => drop(open.pop()),
            _ if top == b'\'' => {}
            b'\\' => at += 1,
            b'(' if in_quotes && text[at - 1] != b'$' => {}
            c @ (b'`' | b'(') => open.push((c, at)),
            _ if in_quotes => {}
            c @ (b'\'' | b'"') => open.push((c, at)),
            b')' => drop(open.pop()),
            b'#' if word_starts => {
                at += text[at..]
                    .iter()
                    .position(|c| *c == b'\n')
                    .unwrap_or(text.len());
            }
            _ => {}
        }
        at += 1;
        // Stay on whole characters.
        while !run.is_char_boundary(at.min(text.len())) {
            at += 1;
        }
    }
    false
}

// Trust

fn trust_path(repo: &Repo) -> Result<PathBuf, String> {
    Ok(common_dir(repo)?.join("CZ_JOBS_TRUST"))
}

/// Everything that decides what runs, in one line without control characters.
fn terms(name: &str, job: &Job) -> String {
    let mut text = format!("{name} on {}: {:?}", job.on.name(), job.run);
    if !job.files.is_empty() {
        text += &format!(" for {:?}", job.files);
    }
    if job.fix {
        text += ", stages its fixes";
    }
    if !job.skip.is_empty() {
        text += &format!(", skip {:?}", job.skip);
    }
    text + &format!(", up to {} seconds", job.timeout)
}

/// The jobs a person has not accepted yet, or not in this form. Their own need no question.
pub fn waiting(repo: &Repo, config: &Config) -> Result<Vec<String>, String> {
    let foreign = |(name, job): &(&String, &Job)| config.own_jobs.get(*name) != Some(*job);
    let list = config.jobs.iter().filter(foreign);
    let mut list: Vec<_> = list.map(|(name, job)| terms(name, job)).collect();
    list.extend(lefthook::terms(repo)?);
    if list.is_empty() {
        return Ok(list);
    }
    let known = accepted(repo)?;
    list.retain(|terms| !known.contains(terms));
    Ok(list)
}

pub(crate) fn accepted(repo: &Repo) -> Result<HashSet<String>, String> {
    let text = fs::read_to_string(trust_path(repo)?).unwrap_or_default();
    Ok(text.lines().map(String::from).collect())
}

/// Records what a person accepted. It holds in every worktree, until a job changes.
pub fn accept(repo: &Repo, terms: &[String]) -> Result<(), String> {
    let path = trust_path(repo)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| at(&path, e))?;
    let text: String = terms.iter().map(|t| format!("{t}\n")).collect();
    file.write_all(text.as_bytes()).map_err(|e| at(&path, e))
}

pub fn ensure_accepted(repo: &Repo, config: &Config) -> Result<(), Error> {
    if waiting(repo, config)?.is_empty() {
        return Ok(());
    }
    let why = "this repo has new or changed jobs, and a person has to accept them once. Ask the user to run `cz-rs approve` in a terminal here, then repeat this command";
    Err(Error::NeedsApproval(why.into()))
}

// Running

/// What the jobs look at.
pub enum Scope {
    /// What the next commit holds.
    Staged,
    /// The file with the commit message.
    Message(PathBuf),
    /// The commits a push would publish, by their last one.
    Push(Vec<String>),
    /// Every tracked file, as it is on disk.
    All,
    /// Files changed between this revision and `HEAD`, as they are on disk.
    Since(String),
}

pub enum State {
    Passed,
    /// The files it changed, now staged, and how many of them kept their old text on disk.
    Fixed(Vec<String>, usize),
    Skipped(&'static str),
    /// Why, and the end of its output.
    Failed(String),
}

pub struct Outcome {
    pub name: String,
    pub took: Duration,
    pub state: State,
}

type Named<'a> = (&'a str, &'a Job);

/// Runs jobs and hands over each outcome as soon as it is known. True when none failed.
/// Jobs that fix files run first, one by one. The others only look, so they run side by side.
pub fn run(
    repo: &Repo,
    jobs: &[(&String, &Job)],
    scope: &Scope,
    done: &mut dyn FnMut(Outcome),
) -> Result<bool, Error> {
    let real = Tree::of(repo)?;
    let mut passed = true;
    let mut done = |outcome: Outcome| {
        passed &= !matches!(outcome.state, State::Failed(_));
        done(outcome);
    };
    let mut list: Vec<Named> = Vec::new();
    for (name, job) in jobs {
        let on = |skip: &Skip| match skip {
            Skip::Always => Some("turned off"),
            Skip::Merge if real.git_dir.join("MERGE_HEAD").exists() => Some("merge"),
            Skip::Rebase if real.rebasing() => Some("rebase"),
            _ => None,
        };
        match job.skip.iter().find_map(on) {
            Some(why) => done(Outcome::new(name, State::Skipped(why))),
            None => list.push((name.as_str(), *job)),
        }
    }
    if list.is_empty() {
        return Ok(passed);
    }
    match scope {
        Scope::Staged => staged(&real, &list, &mut done)?,
        Scope::Message(file) => {
            let files = vec![file.clone().into_os_string()];
            let list = list.iter().map(|&(n, j)| (n, j, files.clone())).collect();
            real.at_once(list, &mut done);
        }
        Scope::Push(tips) => {
            for tip in tips {
                push(&real, tip, &list, &mut done)?;
            }
        }
        Scope::All => {
            let find = |job: &Job| real.names(&["ls-files", "-z", "--"], &job.files);
            on_disk(&real, &list, find, &mut done)?;
        }
        Scope::Since(from) => {
            let range = format!("{from}...HEAD");
            let find = |job: &Job| real.names(&[&DIFF[..], &[&range, "--"]].concat(), &job.files);
            on_disk(&real, &list, find, &mut done)?;
        }
    }
    Ok(passed)
}

const DIFF: [&str; 5] = [
    "diff",
    "--name-only",
    "-z",
    "--no-renames",
    "--ignore-submodules=all",
];

/// Pairs each job with its files. Reports those that have none.
fn with_files<'a>(
    dir: &Path,
    jobs: &[Named<'a>],
    find: impl Fn(&Job) -> Result<Vec<OsString>, String>,
    done: &mut dyn FnMut(Outcome),
) -> Result<Vec<Work<'a>>, String> {
    let mut list = Vec::new();
    for &(name, job) in jobs {
        let mut files = find(job)?;
        let any = !files.is_empty();
        // Links, submodules and deleted files have no content of their own to check.
        files.retain(|f| fs::symlink_metadata(dir.join(f)).is_ok_and(|m| m.is_file()));
        match if job.takes_files() {
            !files.is_empty()
        } else {
            any
        } {
            true => list.push((name, job, files)),
            false => done(Outcome::new(name, State::Skipped("no matching files"))),
        }
    }
    Ok(list)
}

type Work<'a> = (&'a str, &'a Job, Vec<OsString>);

fn staged(real: &Tree, jobs: &[Named], done: &mut dyn FnMut(Outcome)) -> Result<(), String> {
    let find = |job: &Job| real.names(&[&DIFF[..], &["--cached", "--"]].concat(), &job.files);
    let all: HashSet<OsString> = find_any(jobs, find)?;
    // What is on disk but not staged would make a job judge the wrong thing.
    let edited = real.edited("--")?;
    let index = real.text(&["write-tree"])?;
    let copy = match needs_copy(real, jobs, &edited, find)? {
        true => Some(Copy::new(real, &index, &real.head())?),
        false => None,
    };
    let tree = copy.as_ref().map_or(real, |c| &c.tree);
    let (fixers, checks): (Vec<_>, Vec<_>) = with_files(&tree.dir, jobs, find, done)?
        .into_iter()
        .partition(|(_, job, _)| job.fix);
    for (name, job, files) in fixers {
        let began = Instant::now();
        let before = tree.edited("--")?;
        let state = match tree.execute(name, job, &files) {
            Err(why) => State::Failed(why),
            Ok(()) => {
                let mut fixed: Vec<_> = tree.edited("--")?.into_iter().collect();
                fixed.retain(|f| !before.contains(f) && files.contains(f));
                fixed.sort();
                match fixed.is_empty() {
                    true => State::Passed,
                    false => {
                        let kept = stage(real, tree, &fixed)?;
                        State::Fixed(shown(&fixed), kept)
                    }
                }
            }
        };
        let name = name.to_string();
        let took = began.elapsed();
        done(Outcome { name, took, state });
    }
    if real.text(&["write-tree"])? != index && real.nothing_staged() {
        let why = "the fixes undo every staged change, so nothing is left to commit";
        done(Outcome::new("fixes", State::Failed(why.into())));
        return Ok(());
    }
    let before = tree.edited("--")?;
    let names: Vec<_> = checks.iter().map(|(name, _, _)| *name).collect();
    let names = names.join(", ");
    tree.at_once(checks, done);
    let mut changed: Vec<_> = tree.edited("--")?.into_iter().collect();
    changed.retain(|f| !before.contains(f) && all.contains(f));
    if !changed.is_empty() {
        let files = shown(&changed).join(" ");
        let why = format!("changes {files}, so what passed is not what would be committed. Run it by hand and stage the result, or set `fix = true`");
        done(Outcome::new(&names, State::Failed(why)));
    }
    Ok(())
}

/// The files of all jobs together.
fn find_any(
    jobs: &[Named],
    find: impl Fn(&Job) -> Result<Vec<OsString>, String>,
) -> Result<HashSet<OsString>, String> {
    let lists: Result<Vec<_>, _> = jobs.iter().map(|(_, job)| find(job)).collect();
    Ok(lists?.into_iter().flatten().collect())
}

/// A job that names its files needs a copy when one of them was edited since. Any other job may
/// read the whole tree, so any difference counts, also a file that git does not know yet.
fn needs_copy(
    real: &Tree,
    jobs: &[Named],
    edited: &HashSet<OsString>,
    find: impl Fn(&Job) -> Result<Vec<OsString>, String>,
) -> Result<bool, String> {
    let (narrow, wide): (Vec<_>, Vec<_>) = jobs.iter().partition(|(_, job)| job.takes_files());
    let untracked = ["ls-files", "--others", "--exclude-standard", "-z", "--"];
    Ok(!find_any(&narrow, &find)?.is_disjoint(edited)
        || (!find_any(&wide, &find)?.is_empty()
            && (!edited.is_empty() || !real.names(&untracked, &[])?.is_empty())))
}

/// Puts the fixed text in the next commit, and on disk where the user has no newer text.
/// Returns how many files have one.
fn stage(real: &Tree, tree: &Tree, files: &[OsString]) -> Result<usize, String> {
    let names = join(files);
    let update = ["update-index", "--add", "--remove", "-z", "--stdin"];
    let from = Tree {
        dir: tree.dir.clone(),
        ..real.clone()
    };
    let edited = real.edited("--")?;
    from.feed(&update, &names)?;
    // For `git commit <paths>` git keeps the index of the next commit apart from the user's.
    let lock = real.git_dir.join("index.lock");
    if real.index != real.git_dir.join("index") && real.index != lock && lock.exists() {
        let index = lock;
        Tree { index, ..from }.feed(&update, &names)?;
    }
    if tree.dir == real.dir {
        return Ok(0);
    }
    tree.feed(&update, &names)?;
    let (kept, clean): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|f| edited.contains(f));
    real.feed(
        &["checkout-index", "--force", "-z", "--stdin"],
        &join(&clean),
    )?;
    Ok(kept.len())
}

fn push(
    real: &Tree,
    tip: &str,
    jobs: &[Named],
    done: &mut dyn FnMut(Outcome),
) -> Result<(), String> {
    let log = [
        "log",
        "--format=",
        "--name-only",
        "-z",
        "--no-renames",
        tip,
        "--not",
        "--remotes",
        "--",
    ];
    // Without a merge's own list: what it brings in was checked where it was written.
    let find = |job: &Job| {
        let mut files = real.names(&log, &job.files)?;
        files.sort();
        files.dedup();
        Ok(files)
    };
    let edited = real.edited("HEAD")?;
    let copy = match tip != real.head() || needs_copy(real, jobs, &edited, find)? {
        true => Some(Copy::new(real, tip, tip)?),
        false => None,
    };
    let tree = copy.as_ref().map_or(real, |c| &c.tree);
    let list = with_files(&tree.dir, jobs, find, done)?;
    tree.at_once(list, done);
    Ok(())
}

/// For CI and by hand: nothing is staged, so a job that changes files failed.
fn on_disk(
    real: &Tree,
    jobs: &[Named],
    find: impl Fn(&Job) -> Result<Vec<OsString>, String>,
    done: &mut dyn FnMut(Outcome),
) -> Result<(), String> {
    let (fixers, checks): (Vec<_>, Vec<_>) = with_files(&real.dir, jobs, find, done)?
        .into_iter()
        .partition(|(_, job, _)| job.fix);
    for (name, job, files) in fixers {
        let began = Instant::now();
        let before = real.edited("--")?;
        let result = real.execute(name, job, &files);
        let mut changed: Vec<_> = real.edited("--")?.into_iter().collect();
        changed.retain(|f| !before.contains(f));
        changed.sort();
        let state = match result {
            Err(why) => State::Failed(why),
            Ok(()) if changed.is_empty() => State::Passed,
            Ok(()) => State::Failed(format!("changed {}", shown(&changed).join(" "))),
        };
        let name = name.to_string();
        let took = began.elapsed();
        done(Outcome { name, took, state });
    }
    real.at_once(checks, done);
    Ok(())
}

impl Outcome {
    fn new(name: &str, state: State) -> Self {
        let name = name.into();
        let took = Duration::ZERO;
        Self { name, took, state }
    }
}

impl Job {
    fn takes_files(&self) -> bool {
        self.run.contains("{files}")
    }

    /// The line for `sh`. Names arrive as arguments, so no character in them can be read as code.
    fn script(&self) -> String {
        let mut script = self.run.clone();
        for mark in MARKS {
            for quoted in [format!("\"{mark}\""), format!("'{mark}'"), mark.into()] {
                script = script.replace(&quoted, "\"$@\"");
            }
        }
        script
    }
}

fn join(files: &[OsString]) -> Vec<u8> {
    let mut all = Vec::new();
    for file in files {
        all.extend_from_slice(file.as_encoded_bytes());
        all.push(0);
    }
    all
}

/// At most ten names, safe to print.
fn shown(files: &[OsString]) -> Vec<String> {
    let safe = |f: &OsString| {
        let name = f.to_string_lossy();
        match name.contains(|c: char| c.is_control()) {
            true => format!("{name:?}"),
            false => name.into_owned(),
        }
    };
    let mut names: Vec<_> = files.iter().take(10).map(safe).collect();
    if files.len() > 10 {
        names.push(format!("and {} more", files.len() - 10));
    }
    names
}

#[cfg(unix)]
fn file_name(bytes: &[u8]) -> OsString {
    <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes).to_os_string()
}

#[cfg(not(unix))]
fn file_name(bytes: &[u8]) -> OsString {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// A folder with files, and the git state it belongs to.
#[derive(Clone)]
struct Tree {
    dir: PathBuf,
    git_dir: PathBuf,
    index: PathBuf,
}

impl Tree {
    fn of(repo: &Repo) -> Result<Self, String> {
        let dir = repo.root()?;
        let git_dir = PathBuf::from(repo.output(&["rev-parse", "--absolute-git-dir"])?);
        // `git commit -a` and `git commit <paths>` give their hooks another index.
        let index = match env::var_os("GIT_INDEX_FILE") {
            Some(index) => dir.join(index),
            None => git_dir.join("index"),
        };
        Ok(Self {
            dir,
            git_dir,
            index,
        })
    }

    fn git(&self, args: &[&str]) -> Command {
        let mut git = Command::new("git");
        // The file watcher knows the user's folder only, and would call a changed copy unchanged.
        git.args(["-c", "core.fsmonitor=false"])
            .args(args)
            .current_dir(&self.dir)
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.dir)
            .env("GIT_INDEX_FILE", &self.index)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env_remove("GIT_PREFIX");
        git
    }

    /// Runs git and returns what it printed, whatever the bytes.
    fn feed(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
        let cannot = |e: std::io::Error| format!("cannot run git: {e}");
        let mut child = self
            .git(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(cannot)?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        // If git stops reading, its own error is the useful one. The commands that read input
        // print nothing until it ends.
        let _ = stdin.write_all(input);
        drop(stdin);
        let out = child.wait_with_output().map_err(cannot)?;
        match out.status.success() {
            true => Ok(out.stdout),
            false => Err(String::from_utf8_lossy(&out.stderr).trim().into()),
        }
    }

    fn text(&self, args: &[&str]) -> Result<String, String> {
        let bytes = self.feed(args, b"")?;
        Ok(String::from_utf8_lossy(&bytes).trim().into())
    }

    /// For commands that end their names with NUL.
    fn names(&self, args: &[&str], patterns: &[String]) -> Result<Vec<OsString>, String> {
        let patterns: Vec<_> = patterns.iter().map(String::as_str).collect();
        let bytes = self.feed(&[args, &patterns].concat(), b"")?;
        let names = bytes.split(|b| *b == 0).filter(|n| !n.is_empty());
        Ok(names.map(file_name).collect())
    }

    /// Tracked files whose text on disk is not the staged one (`--`), or not that of a commit.
    fn edited(&self, than: &str) -> Result<HashSet<OsString>, String> {
        let list = self.names(&[&DIFF[..], &[than]].concat(), &[])?;
        Ok(list.into_iter().collect())
    }

    fn head(&self) -> String {
        self.text(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .unwrap_or_default()
    }

    fn rebasing(&self) -> bool {
        let mut dirs = ["rebase-merge", "rebase-apply"].iter();
        dirs.any(|d| self.git_dir.join(d).exists())
    }

    fn nothing_staged(&self) -> bool {
        !self.git_dir.join("MERGE_HEAD").exists()
            && self.text(&["diff", "--cached", "--quiet"]).is_ok()
    }

    fn at_once(&self, list: Vec<Work>, done: &mut dyn FnMut(Outcome)) {
        let workers = thread::available_parallelism().map_or(1, |n| n.get());
        let workers = workers.min(AT_ONCE).min(list.len());
        let queue = Mutex::new(list.into_iter());
        let (send, receive) = mpsc::channel();
        thread::scope(|scope| {
            for _ in 0..workers {
                let (send, queue) = (send.clone(), &queue);
                scope.spawn(move || loop {
                    let next = queue.lock().expect("no worker panics").next();
                    let Some((name, job, files)) = next else {
                        break;
                    };
                    let began = Instant::now();
                    let state = match self.execute(name, job, &files) {
                        Ok(()) => State::Passed,
                        Err(why) => State::Failed(why),
                    };
                    let name = name.to_string();
                    let took = began.elapsed();
                    let _ = send.send(Outcome { name, took, state });
                });
            }
            drop(send);
            receive.iter().for_each(done);
        });
    }

    /// Fails with what went wrong and the end of the output.
    fn execute(&self, name: &str, job: &Job, files: &[OsString]) -> Result<(), String> {
        let logs = self.git_dir.join("cz-rs-jobs");
        fs::create_dir_all(&logs).map_err(|e| at(&logs, e))?;
        let log = logs.join(format!("{name}.log"));
        let end = Instant::now() + Duration::from_secs(job.timeout);
        let takes = job.takes_files() || job.on == Hook::CommitMsg;
        let mut rest = if takes { files } else { &[] };
        loop {
            let mut size = 0;
            let fits = |f: &&OsString| {
                size += f.len() + 10;
                size <= MAX_ARGS
            };
            let count = rest.iter().take_while(fits).count().max(1).min(rest.len());
            let (batch, after) = rest.split_at(count);
            rest = after;
            if let Err(why) = self.call(name, job, batch, &log, end) {
                return Err(format!("{why}{}", excerpt(&log)));
            }
            if rest.is_empty() {
                let _ = fs::remove_file(&log);
                return Ok(());
            }
        }
    }

    fn call(
        &self,
        name: &str,
        job: &Job,
        files: &[OsString],
        log: &Path,
        end: Instant,
    ) -> Result<(), String> {
        let file = File::create(log).map_err(|e| at(log, e))?;
        let file_too = file.try_clone().map_err(|e| at(log, e))?;
        let mut command = Command::new("sh");
        command
            .args(["-e", "-c", &job.script(), name])
            // A file name must not read as an option.
            .args(files.iter().map(|f| {
                let dash = f.as_encoded_bytes().starts_with(b"-");
                let mut name = OsString::from(if dash { "./" } else { "" });
                name.push(f);
                name
            }))
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(file)
            .stderr(file_too);
        // A test that makes its own repositories must not write to this one.
        for name in ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_PREFIX"] {
            command.env_remove(name);
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().map_err(|e| format!("cannot run sh: {e}"))?;
        let group = child.id().to_string();
        let _watch = Watch::new("kill -9 -\"$1\"", OsStr::new(&group));
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return match status.code() {
                    Some(0) => Ok(()),
                    Some(code) => Err(format!("exit {code}")),
                    None => Err(status.to_string()),
                };
            }
            if fs::metadata(log).is_ok_and(|m| m.len() > MAX_LOG) {
                stop(&mut child);
                return Err("stopped after 10 MB of output".into());
            }
            if Instant::now() > end {
                stop(&mut child);
                return Err(format!("stopped after {} seconds", job.timeout));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Runs a shell line if this program dies before the value is dropped, even by `kill -9`.
/// Jobs have their own process group, so Ctrl-C does not reach them otherwise.
struct Watch(Option<Child>);

impl Watch {
    fn new(line: &str, about: &OsStr) -> Self {
        if !cfg!(unix) {
            return Self(None);
        }
        let mut command = Command::new("sh");
        command
            .args(["-c", &format!("read -r _ || {{ {line}; }}"), "watch"])
            .arg(about)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        Self(command.spawn().ok())
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.stdin.take().map(|mut pipe| pipe.write_all(b"\n"));
            let _ = child.wait();
        }
    }
}

/// Stops the program and everything it started.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let script = format!("kill -9 -{}", child.id());
        let mut kill = Command::new("sh");
        let _ = kill.args(["-c", &script]).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn excerpt(log: &Path) -> String {
    let text = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut shown = String::new();
    for (at, line) in lines.iter().enumerate() {
        let hidden = lines.len().saturating_sub(SHOWN_LINES);
        if hidden > 0 && at == SHOWN_LINES / 2 {
            shown += &format!("\n  ... {hidden} more lines in {}", log.display());
        }
        if hidden == 0 || at < SHOWN_LINES / 2 || at >= lines.len() - SHOWN_LINES / 2 {
            let line = line.chars().filter(|c| !c.is_control() || *c == '\t');
            shown += "\n  ";
            shown.extend(line.take(200));
        }
    }
    shown
}

/// One tree of the repo in a private folder. It is a worktree that the repo does not know about,
/// so git commands of a job work there and cannot touch the user's index or branch.
struct Copy {
    tree: Tree,
    base: PathBuf,
    _watch: Watch,
}

impl Copy {
    fn new(real: &Tree, id: &str, head: &str) -> Result<Self, String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let unique = now.map_or(0, |d| d.as_nanos());
        let temp = env::temp_dir();
        let temp = fs::canonicalize(&temp).map_err(|e| at(&temp, e))?;
        let base = temp.join(format!("cz-rs-jobs-{}-{unique}", process::id()));
        private_dir(&base).map_err(|e| at(&base, e))?;
        let copy = Self {
            tree: Tree {
                dir: base.join("tree"),
                git_dir: base.join("git"),
                index: base.join("git/index"),
            },
            // A second, so that the jobs are stopped by then.
            _watch: Watch::new("sleep 1; rm -rf \"$1\"", base.as_os_str()),
            base,
        };
        copy.fill(real, id, head)?;
        Ok(copy)
    }

    fn fill(&self, real: &Tree, id: &str, head: &str) -> Result<(), String> {
        let common = real.text(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let git_dir = &self.tree.git_dir;
        fs::create_dir(&self.tree.dir).map_err(|e| at(&self.tree.dir, e))?;
        fs::create_dir(git_dir).map_err(|e| at(git_dir, e))?;
        let write = |path: PathBuf, text: &str| {
            fs::write(&path, format!("{text}\n")).map_err(|e| at(&path, e))
        };
        write(git_dir.join("commondir"), &common)?;
        // Before the first commit there is nothing to point at.
        let head = if head.is_empty() {
            "ref: refs/heads/main"
        } else {
            head
        };
        write(git_dir.join("HEAD"), head)?;
        let link = format!("gitdir: {}", git_dir.display());
        write(self.tree.dir.join(".git"), &link)?;
        self.tree.text(&["read-tree", id])?;
        self.tree
            .text(&["checkout-index", "--all", "--index", "--quiet"])?;
        // Installed packages and build results are not part of a commit, but jobs need them.
        let mut links = real.names(
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ],
            &[],
        )?;
        let submodules = self.tree.names(&["ls-files", "--stage", "-z"], &[])?;
        links.extend(submodules.iter().filter_map(|entry| {
            let entry = entry.as_encoded_bytes();
            let at = entry.iter().position(|b| *b == b'\t')?;
            entry
                .starts_with(b"160000 ")
                .then(|| file_name(&entry[at + 1..]))
        }));
        for name in links {
            // Without the final slash of a folder, or the link would be made inside it.
            let name: PathBuf = Path::new(&name).components().collect();
            let place = self.tree.dir.join(&name);
            let _ = fs::remove_dir(&place);
            let _ = place.parent().map(fs::create_dir_all);
            let _ = link_to(&real.dir.join(&name), &place);
        }
        Ok(())
    }
}

#[cfg(unix)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(path)
}

/// Windows keeps the temporary folder of each user private.
#[cfg(not(unix))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir(path)
}

#[cfg(unix)]
fn link_to(original: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

/// Only works where the user may create links. Elsewhere jobs do without the ignored files.
#[cfg(not(unix))]
fn link_to(original: &Path, link: &Path) -> std::io::Result<()> {
    match original.is_dir() {
        true => std::os::windows::fs::symlink_dir(original, link),
        false => std::os::windows::fs::symlink_file(original, link),
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}
