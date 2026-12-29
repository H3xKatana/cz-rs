//! One approval, by a person, for one exact command at one commit.

use crate::{git::at, scan, Config, Error, Finding, Level, Repo};
use serde::{Deserialize, Serialize};
use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIFETIME: u64 = 10 * 60;
/// Actions one answer can cover. More would be approved unread.
const MOST: usize = 5;

/// An action an agent wants to take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub command: String,
    head: String,
    branch: String,
    /// The folder the agent is in, relative to the root: `npm publish` depends on it.
    pub dir: String,
    approved_at: Option<u64>,
    /// The git blobs that the yes is about, when it is about files. Other content needs another.
    #[serde(default)]
    blobs: Vec<String>,
    /// What else the yes is about, shown to the person. A change of it needs another yes.
    #[serde(default)]
    pub about: Vec<String>,
    #[serde(default)]
    asked_at: u64,
    /// Set only in the file, where the newest request holds the ones asked before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    earlier: Vec<Request>,
}

impl Request {
    /// A new wording of the same action takes the place of the old one.
    fn replaces(&self, other: &Self) -> bool {
        // An issue names its title on the second line, and two titles are two issues.
        let action = |r: &Self| {
            let mut lines = r.command.lines().map(String::from);
            let title = |l: &String| l.starts_with("title: ");
            (lines.next(), lines.next().filter(title))
        };
        self.dir == other.dir && action(self) == action(other)
    }

    fn is_here(&self, head: &str, branch: &str) -> bool {
        self.head == head && self.branch == branch
    }
}

fn path(repo: &Repo) -> Result<PathBuf, String> {
    repo.own_file("CZ_APPROVAL")
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn branch(repo: &Repo) -> String {
    let name = repo.output(&["symbolic-ref", "--quiet", "HEAD"]);
    name.unwrap_or_default()
}

fn dir(repo: &Repo) -> String {
    let dir = repo.output(&["rev-parse", "--show-prefix"]);
    dir.unwrap_or_default()
}

/// Reads the requests, oldest first, and writes back what `change` leaves of them. Agents can run
/// at once, so all of this happens under a lock, which ends with the process at the latest.
fn update<T>(repo: &Repo, change: impl FnOnce(&mut Vec<Request>) -> T) -> Result<T, Error> {
    let path = path(repo)?;
    let lock = path.with_extension("lock");
    let _held = File::create(&lock)
        .and_then(|file| file.lock().map(|()| file))
        .map_err(|e| at(&lock, e))?;
    let mut all = load(&path);
    let before = all.clone();
    let done = change(&mut all);
    if all != before {
        save(&path, all).map_err(|e| at(&path, e))?;
    }
    Ok(done)
}

fn load(path: &Path) -> Vec<Request> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let Ok(mut newest) = serde_json::from_str::<Request>(&text) else {
        return Vec::new();
    };
    let mut all = std::mem::take(&mut newest.earlier);
    all.push(newest);
    all
}

fn save(path: &Path, mut all: Vec<Request>) -> std::io::Result<()> {
    let Some(mut newest) = all.pop() else {
        return fs::remove_file(path);
    };
    newest.earlier = all;
    let json = serde_json::to_string(&newest).expect("strings serialise");
    fs::write(path, json)
}

/// The requests waiting for a decision, oldest first.
pub fn pending(repo: &Repo) -> Result<Vec<Request>, Error> {
    let mut all = update(repo, |all| all.clone())?;
    all.retain(|r| r.approved_at.is_none());
    Ok(all)
}

/// Records what the agent asked for, so the person can see it. Requests made at the same commit
/// within ten minutes wait together. An answer closes that set: what is left of it ends here.
pub fn ask(repo: &Repo, command: &str) -> Result<(), Error> {
    ask_about(repo, command, &[], &[])
}

/// What a command depends on besides the commit and its own text: where the remotes lead, what is
/// in the files it names, the refs it pushes besides `HEAD`, and the commit in each folder when it
/// enters several.
pub(crate) fn subject(
    base: &Repo,
    places: &[Repo],
    pushes: bool,
    tags: bool,
    sent: &[(String, String)],
    files: &[PathBuf],
) -> Vec<String> {
    let mut about = Vec::new();
    for place in places {
        let of = match places.len() {
            0 | 1 => String::new(),
            _ => {
                let name = place.dir().strip_prefix(base.dir()).unwrap_or(place.dir());
                let name = name.display();
                about.push(format!(
                    "folder ./{name} at {}, {}",
                    place.head(),
                    branch(place)
                ));
                format!(" of ./{name}")
            }
        };
        let remotes = pushes.then(|| place.output(&["remote", "-v"]).unwrap_or_default());
        for line in remotes.iter().flat_map(|r| r.lines()) {
            if let Some((name, url)) = line
                .split_once('\t')
                .and_then(|(name, rest)| Some((name, rest.split_once(" (push)")?.0)))
            {
                about.push(format!("remote {name}{of}: {}", without_login(url)));
            }
        }
    }
    for (name, commit) in sent {
        about.push(format!("{PUSHES}{commit} as {name}"));
    }
    for place in places.iter().filter(|_| tags) {
        let list = [
            "for-each-ref",
            "--format=%(objectname) %(refname:short)",
            "refs/tags",
        ];
        let list = place.output(&list).unwrap_or_default();
        // More would not be read.
        about.extend(list.lines().take(20).map(|tag| format!("tag {tag}")));
        let mut state = DefaultHasher::new();
        list.hash(&mut state);
        about.push(format!(
            "all {} tags, state {:x}",
            list.lines().count(),
            state.finish()
        ));
    }
    for file in files {
        if let Some(state) = base.path_to(file).and_then(|path| state(base, &path)) {
            about.push(format!("file {}: {state}", file.display()));
        }
    }
    about
}

/// What tells one content of a file from another. `None` without such a file.
fn state(repo: &Repo, path: &Path) -> Option<String> {
    let known = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    // Reading a large file would make the agent wait.
    if known.len() > 10 << 20 {
        let changed = known.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        return Some(format!(
            "{} bytes, changed at {}",
            known.len(),
            changed.as_nanos()
        ));
    }
    let hash = repo.output(&["hash-object", "--no-filters", "--", path.to_str()?]);
    Some(format!("content {}", hash.ok()?.get(..12)?))
}

pub(crate) fn without_login(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.into();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit('@').next().unwrap_or(host);
    format!("{scheme}://{host}{path}")
}

/// `ask`, for the content of these git blobs and for this `subject` only.
pub(crate) fn ask_about(
    repo: &Repo,
    command: &str,
    blobs: &[String],
    about: &[String],
) -> Result<(), Error> {
    let request = Request {
        command: command.into(),
        head: repo.head(),
        branch: branch(repo),
        dir: dir(repo),
        approved_at: None,
        blobs: blobs.into(),
        about: about.into(),
        asked_at: now(),
        earlier: Vec::new(),
    };
    update(repo, |all| {
        all.retain(|r| {
            let age = request.asked_at.checked_sub(r.asked_at);
            // A yes about exact content stays: a commit can need one for its files and one for
            // its message, and asks for them one after the other.
            (r.approved_at.is_none() || !r.blobs.is_empty())
                && age.is_some_and(|a| a <= LIFETIME)
                && r.is_here(&request.head, &request.branch)
                && !request.replaces(r)
        });
        if all.len() >= MOST {
            all.remove(0);
        }
        all.push(request);
    })
}

/// Whether a person approved this for these blobs at the current commit. It is not used up: a
/// commit is checked again by its hook, and the approval ends when `HEAD` moves.
pub(crate) fn agreed(repo: &Repo, text: &str, blobs: &[String]) -> Result<bool, Error> {
    let (head, branch) = (repo.head(), branch(repo));
    let applies = |request: &Request| {
        let age = request.approved_at.and_then(|t| now().checked_sub(t));
        age.is_some_and(|a| a <= LIFETIME)
            && request.command == text
            && request.blobs == blobs
            && request.is_here(&head, &branch)
    };
    update(repo, |all| all.iter().any(applies))
}

/// Uses up the approval for this command. False when there is none, or it no longer applies.
pub fn take(repo: &Repo, command: &str) -> Result<bool, Error> {
    take_about(repo, command, Vec::new)
}

/// `take`, when the `subject` is still what the person saw. It is only looked up when needed.
pub(crate) fn take_about(
    repo: &Repo,
    command: &str,
    about: impl Fn() -> Vec<String>,
) -> Result<bool, Error> {
    let (head, branch, dir) = (repo.head(), branch(repo), dir(repo));
    let applies = |request: &Request| {
        // An approval from the future means the clock was set back, so its age is unknown.
        let age = request.approved_at.and_then(|t| now().checked_sub(t));
        age.is_some_and(|a| a <= LIFETIME)
            && request.command == command
            && request.is_here(&head, &branch)
            && request.dir == dir
            && request.about == about()
    };
    update(repo, |all| {
        let found = all.iter().position(applies);
        found.map(|at| all.remove(at)).is_some()
    })
}

/// Shows a text to the person at the terminal and returns their answer. `None` without one.
pub type Person<'a> = Option<&'a dyn Fn(&str) -> bool>;

/// Lets an action of `cz-rs` itself go on only when a person agrees to this exact text.
pub fn require(repo: &Repo, config: &Config, text: &str, person: Person) -> Result<(), Error> {
    if config.rules.approval == Level::Off || take(repo, text)? {
        return Ok(());
    }
    if let Some(agrees) = person {
        let refused = || Error::Other("not approved, nothing was done".into());
        return agrees(text).then_some(()).ok_or_else(refused);
    }
    ask(repo, text)?;
    let next = "nothing was done yet, this needs the user. Ask them to run `cz-rs approve` in a terminal here, then repeat this exact command";
    Err(Error::NeedsApproval(next.into()))
}

/// Drops the requests a person was shown and said no to.
pub fn refuse(repo: &Repo, shown: &[Request]) -> Result<(), Error> {
    update(repo, |all| all.retain(|r| !shown.contains(r)))
}

/// Approves exactly the requests a person was shown, each for one use.
pub fn grant(repo: &Repo, shown: &[Request]) -> Result<(), Error> {
    let (head, branch) = (repo.head(), branch(repo));
    if !shown.iter().all(|r| r.is_here(&head, &branch)) {
        refuse(repo, shown)?;
        let why = "HEAD has moved since the agent asked. Let it ask again";
        return Err(Error::Other(why.into()));
    }
    let at = now();
    update(repo, |all| {
        for request in all.iter_mut().filter(|r| shown.contains(r)) {
            request.approved_at = Some(at);
        }
    })
}

/// Starts the line about a pushed commit that is not checked out.
const PUSHES: &str = "pushes ";

/// What the person should look at before deciding.
pub struct Context {
    pub branch: String,
    /// Commits the remote does not have yet, newest first.
    pub commits: Vec<String>,
    pub findings: Vec<Finding>,
}

pub fn context(repo: &Repo, config: &Config, shown: &[Request]) -> Result<Context, Error> {
    let about = shown.iter().flat_map(|r| &r.about);
    let mut tips = vec!["HEAD"];
    for commit in about.filter_map(|line| line.strip_prefix(PUSHES)?.split(' ').next()) {
        if !tips.contains(&commit) {
            tips.push(commit);
        }
    }
    let list = ["log", "--format=%h %an: %s", "-n", "21"];
    let list = [&list[..], &tips, &["--not", "--remotes"]].concat();
    let log = repo.output(&list).unwrap_or_default();
    let mut findings = Vec::new();
    for tip in tips {
        for found in scan::unpushed_from(repo, config, tip)? {
            if !findings.contains(&found) {
                findings.push(found);
            }
        }
    }
    let commits = log.lines().map(String::from).collect();
    Ok(Context {
        branch: repo.output(&["branch", "--show-current"])?,
        commits,
        findings,
    })
}
