//! The server that repos are published to, such as GitHub. Everything one of them does its own way
//! is behind `Host`; the rules, approvals, text checks and output know only this file.
//! `docs/adr/0032-remote-hosts.md` says how to add one.

use crate::{config, gh, identity, pr::Merge, protect::Rules, Repo};
use serde::Deserialize;
use std::{collections::BTreeSet, thread, time::Duration};

#[cfg(test)]
mod fake;

/// A supported host, as named in `[hosts]` of the configuration.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Github,
    #[cfg(test)]
    Fake,
}

impl Kind {
    /// Knows the public servers. Others are named in the configuration.
    fn of_server(name: &str) -> Option<Self> {
        let github = ["github.com", "ssh.github.com"].contains(&name)
            || name.ends_with(".ghe.com")
            // A common SSH alias, one for each key.
            || name.starts_with("github.com-");
        github.then_some(Self::Github)
    }

    fn host(self) -> &'static dyn Host {
        match self {
            Self::Github => &gh::Github,
            #[cfg(test)]
            Self::Fake => &fake::Fake,
        }
    }
}

/// What one host can do. `slug` is the full name of a repo there, such as `owner/name`.
///
/// Reads repeat themselves with `retry`. Writes run once, the caller decides whether to repeat.
/// Texts are returned as they came: the caller makes them safe to print.
///
/// Something that not every host has gets a default body that returns `unsupported`.
pub(crate) trait Host: Sync {
    /// "GitHub".
    fn name(&self) -> &'static str;
    /// The longest description accepted, in characters.
    fn max_text(&self) -> usize;
    fn templates(&self) -> &'static Templates;
    /// The command a reader can type next.
    fn command(&self, to: To) -> String;
    /// Owner and name of a repo from its URL. The owner can have several parts.
    fn parse_url(&self, url: &str) -> Option<(String, String)> {
        identity::parse_remote(url)
    }
    /// Asked before a person approves the merge.
    fn can_merge(&self, _how: Merge) -> bool {
        true
    }

    /// The repo that receives pull requests and issues from here.
    fn place(&self, repo: &Repo) -> Result<Place, String>;

    /// Open pull requests from branches of this name, in any fork.
    fn open_changes(&self, repo: &Repo, slug: &str, branch: &str) -> Result<Vec<Open>, String>;
    /// Returns number and address.
    fn create_change(&self, repo: &Repo, slug: &str, new: &New) -> Result<(u64, String), String>;
    /// Changes what is given.
    fn edit_change(&self, repo: &Repo, slug: &str, number: u64, edit: &Edit) -> Result<(), String>;
    /// The commit at its head.
    fn head_of(&self, repo: &Repo, slug: &str, number: u64) -> Result<String, String>;
    fn is_merged(&self, repo: &Repo, slug: &str, number: u64) -> Result<bool, String>;
    /// Merges, or queues the merge, only while `sha` is the head.
    fn merge_change(
        &self,
        repo: &Repo,
        slug: &str,
        number: u64,
        sha: &str,
        how: Merge,
    ) -> Result<(), String>;

    /// Checks of a commit, and the state of its pull request if `number` is given. One try.
    fn look(
        &self,
        repo: &Repo,
        slug: &str,
        sha: &str,
        number: Option<u64>,
        limit: Duration,
    ) -> Result<Look, String>;
    /// What a failed job printed, without the host's own marks and cleanup.
    fn job_log(&self, _repo: &Repo, _slug: &str, _job: u64) -> Result<String, String> {
        Err(self.unsupported("show job logs"))
    }

    /// Open and closed issues whose title has one of the words.
    fn search_issues(
        &self,
        repo: &Repo,
        slug: &str,
        words: &[String],
    ) -> Result<Vec<Issue>, String>;
    /// The last issues of the user.
    fn my_issues(&self, repo: &Repo, slug: &str) -> Result<Vec<Issue>, String>;
    fn create_issue(
        &self,
        repo: &Repo,
        slug: &str,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<(u64, String), String>;

    /// The address of the release for this tag. `None` when there is none yet.
    fn release_page(
        &self,
        _repo: &Repo,
        _slug: &str,
        _tag: &str,
    ) -> Result<Option<String>, String> {
        Err(self.unsupported("find releases"))
    }

    /// Pull requests from branches of the repo itself, not of forks. For stacks.
    fn pulls(&self, _repo: &Repo, _wanted: &Pulls) -> Result<Vec<Pull>, String> {
        Err(self.unsupported("work with stacks"))
    }
    /// Merges only while `sha` is the head, and waits for the result. `method` is "squash",
    /// "merge" or "rebase".
    fn land(
        &self,
        _repo: &Repo,
        _number: u64,
        _sha: &str,
        _method: &str,
    ) -> Result<Landing, String> {
        Err(self.unsupported("land a stack"))
    }

    fn queue_state(&self, _repo: &Repo, _number: u64) -> Result<QueueState, String> {
        Err(self.unsupported("use a merge queue"))
    }
    /// How a branch gets a queue, for a sentence that ends in "for <branch>".
    fn queue_offer(&self) -> &'static str {
        "An admin turns it on"
    }
    /// What the host must be told before it queues these pull requests together, if anything.
    fn stack_to_link(&self, _repo: &Repo, _numbers: &[u64]) -> Result<Option<Link>, String> {
        Ok(None)
    }
    fn link_stack(&self, _repo: &Repo, _link: &Link) -> Result<(), String> {
        Err(self.unsupported("link a stack"))
    }
    /// Queues the pull request, with those below it in its stack, only while `sha` is the head.
    fn enqueue(&self, _repo: &Repo, _number: u64, _sha: &str) -> Result<(), String> {
        Err(self.unsupported("use a merge queue"))
    }
    /// Takes the `id` of `queue_state`.
    fn leave_queue(&self, _repo: &Repo, _id: &str) -> Result<(), String> {
        Err(self.unsupported("use a merge queue"))
    }

    /// The account that acts here, when the host tells.
    fn me(&self, _repo: &Repo) -> Option<String> {
        None
    }
    /// `None` when the host does not say, for example because the team is hidden.
    fn in_team(&self, _repo: &Repo, _org: &str, _team: &str, _login: &str) -> Option<bool> {
        None
    }

    /// The branch rules in force, and what decides whether they can be met.
    fn protection(&self, _repo: &Repo, _place: &Place) -> Result<Protection, String> {
        Err(self.unsupported("read branch rules"))
    }
    /// Creates the group `name` for one branch or pattern, or changes `current`. What `Rules` does
    /// not know stays as it is there.
    fn protect(
        &self,
        _repo: &Repo,
        _slug: &str,
        _name: &str,
        _branch: &str,
        _current: Option<&RuleSet>,
        _rules: &Rules,
    ) -> Result<(), String> {
        Err(self.unsupported("change branch rules"))
    }
    /// A second kind of protection that `protection` does not read, by its name, if it is on.
    fn other_protection(&self, _repo: &Repo, _slug: &str, _branch: &str) -> Option<&'static str> {
        None
    }
    /// How many people can push, counted up to 100. `None` when the host does not say.
    fn people(&self, _repo: &Repo, _slug: &str) -> Option<usize> {
        None
    }
    /// Names of the checks on the latest commit of a branch.
    fn recent_checks(&self, _repo: &Repo, _slug: &str, _branch: &str) -> Option<BTreeSet<String>> {
        None
    }

    /// What is missing on this machine to use `server`, with its fix. Without the network.
    fn missing(&self, server: &str) -> Option<String>;

    fn unsupported(&self, what: &str) -> String {
        format!("cz-rs cannot {what} on {}", self.name())
    }
}

/// Where templates are, in lower case and in the order the host looks.
pub(crate) struct Templates {
    /// Folders that end in `/`, or empty for the root.
    pub folders: &'static [&'static str],
    /// File names of the pull request template.
    pub change: &'static [&'static str],
    /// The folder with one template per kind of issue.
    pub issues: &'static str,
    /// The file names of a single issue template.
    pub issue: &'static [&'static str],
    /// Places of the CODEOWNERS file, as they are written. Empty when its patterns differ from
    /// those `owners.rs` reads.
    pub owners: &'static [&'static str],
}

pub(crate) struct Protection {
    /// Whether you may change the rules.
    pub admin: bool,
    /// Merge methods that the settings of the repo allow.
    pub methods: BTreeSet<String>,
    pub sets: Vec<RuleSet>,
}

/// A group of rules for some branches. Every group that covers a branch counts.
pub(crate) struct RuleSet {
    pub name: String,
    /// Repo or organization that defines it.
    pub source: String,
    /// Whether it belongs to the repo itself, and not to its organization.
    pub local: bool,
    pub active: bool,
    /// Whether some people may ignore it. `false` also when we may not see that.
    pub bypass: bool,
    /// Names and patterns as in `[protect]`. `**/*` is every branch.
    pub branches: Vec<String>,
    pub left_out: Vec<String>,
    pub rules: Rules,
    /// The host's own answer, which it needs to change the group.
    pub raw: serde_json::Value,
}

pub(crate) enum To {
    ReadIssue,
    ListMyIssues,
    MarkReady,
    ReadComments(u64),
}

pub(crate) struct Place {
    pub slug: String,
    pub default_branch: String,
}

/// An open pull request.
pub(crate) struct Open {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub base: String,
    pub draft: bool,
    /// Owner of the repo that its branch is in.
    pub owner: String,
}

pub(crate) struct New<'a> {
    pub branch: &'a str,
    /// Owner of the fork that has the branch.
    pub fork: Option<&'a str>,
    pub base: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub draft: bool,
}

pub(crate) struct Edit<'a> {
    pub title: Option<&'a str>,
    pub base: Option<&'a str>,
    pub body: Option<&'a str>,
}

pub(crate) struct Issue {
    pub number: u64,
    pub title: String,
    /// "open" or "closed", in any case.
    pub state: String,
    pub url: String,
}

/// How many checks a look lists at most.
pub(crate) const MAX_CHECKS: usize = 100;

#[derive(Default)]
pub(crate) struct Look {
    /// The latest run of each check.
    pub checks: Vec<Check>,
    /// The result of everything, when there are more than `MAX_CHECKS`.
    pub unlisted: Option<State>,
    pub change: Option<Change>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Check {
    pub name: String,
    pub state: State,
    /// For `job_log`, when there is one.
    pub job: Option<u64>,
    pub link: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum State {
    Passed,
    Pending,
    Failed,
    /// Waits for someone to press a button.
    Held,
}

/// The pull request that a look is about.
#[derive(Default)]
pub(crate) struct Change {
    /// "merged" or "closed".
    pub ended: Option<&'static str>,
    pub conflicts: bool,
    pub changes_requested: bool,
    /// The newest ones, without threads that are resolved.
    pub remarks: Vec<Remark>,
}

pub(crate) struct Remark {
    pub id: String,
    pub author: String,
    pub said: Said,
    pub body: String,
}

pub(crate) enum Said {
    Comment,
    ChangesRequested,
    Approved,
    Review,
    /// On a file, and a line of it.
    On(String, Option<u64>),
}

pub(crate) enum PullState {
    Open,
    Merged,
    Any,
}

/// What `pulls` returns: those of one branch, or of all.
pub(crate) struct Pulls<'a> {
    pub branch: Option<&'a str>,
    pub state: PullState,
    /// Checks cost more to read, so they are empty unless asked for.
    pub checks: bool,
}

pub(crate) struct Pull {
    pub number: u64,
    pub branch: String,
    pub base: String,
    /// The commit at its head.
    pub head: String,
    /// The commit on the base branch, once merged.
    pub merged_as: String,
    pub draft: bool,
    pub checks: Vec<Check>,
}

pub(crate) enum Landing {
    /// The commit on the base branch.
    Merged(String),
    Queued,
}

/// A pull request as the merge queue sees it. States and reasons are plain words.
pub(crate) struct QueueState {
    pub id: String,
    /// Its base branch has a queue.
    pub enabled: bool,
    /// "merged" or "closed".
    pub ended: Option<String>,
    pub entry: Option<QueueEntry>,
    /// The last time it left without being merged.
    pub left: Option<LeftQueue>,
}

pub(crate) struct QueueEntry {
    pub position: u64,
    pub state: String,
    pub seconds_left: Option<u64>,
}

pub(crate) struct LeftQueue {
    pub at: String,
    pub reason: String,
    /// Names of checks.
    pub failed: Vec<String>,
}

/// Pull requests that the host does not know as part of a stack yet.
pub(crate) struct Link {
    /// The stack that the others are in.
    pub stack: Option<u64>,
    pub numbers: Vec<u64>,
}

/// The server in a remote URL. `None` for a folder.
fn server(url: &str) -> Option<String> {
    let place = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split('/').next()?,
        // `user@server:path`, where a folder has a slash before any colon.
        None => url.split_once(':')?.0,
    };
    // The part before `@` can hold a password.
    let name = place.rsplit('@').next()?.split(':').next()?;
    (!name.is_empty() && !name.contains('/')).then(|| line(name, 100).to_lowercase())
}

/// What the remote URLs say.
pub(crate) struct Found {
    pub host: &'static dyn Host,
    pub server: Option<String>,
    /// False when nobody said what runs on `server`. It is treated as GitHub then, because `gh`
    /// knows SSH aliases and GitHub Enterprise.
    pub known: bool,
}

/// The host of this repo, without using the network.
pub(crate) fn of(repo: &Repo) -> Result<Found, String> {
    let list = repo.output(&["config", "--get-regexp", r"^remote\..*\.url$"]);
    let list = list.unwrap_or_default();
    let mut remotes: Vec<_> = list.lines().filter_map(|l| l.split_once(' ')).collect();
    remotes.sort_by_key(|(key, _)| match *key {
        "remote.upstream.url" => 0,
        "remote.origin.url" => 1,
        _ => 2,
    });
    let servers: Vec<_> = remotes.iter().filter_map(|(_, url)| server(url)).collect();
    let named = match servers.first() {
        Some(first) if Kind::of_server(first).is_none() => config::load(repo)?.hosts,
        _ => Default::default(),
    };
    let kind = |s: &String| Kind::of_server(s).or_else(|| named.get(s).copied());
    let known = servers.iter().find_map(|s| Some((kind(s)?, s)));
    Ok(Found {
        host: known.map_or(Kind::Github, |(kind, _)| kind).host(),
        server: known.map(|(_, s)| s).or(servers.first()).cloned(),
        known: known.is_some(),
    })
}

/// The host of this repo, and the repo there that receives pull requests and issues.
pub(crate) fn find(repo: &Repo) -> Result<(&'static dyn Host, Place), String> {
    let found = of(repo)?;
    let place = found.host.place(repo).map_err(|why| match found.server {
        Some(server) if !found.known => format!(
            "cz-rs works with GitHub only, and gh cannot use {server}. If GitHub Enterprise runs there: gh auth login --hostname {server} ({why})"
        ),
        _ => why,
    })?;
    Ok((found.host, place))
}

/// For one request.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);
const TRIES: u32 = 3;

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
    fn the_server_is_read_from_any_remote() {
        for (url, name) in [
            ("git@github.com:a/b.git", "github.com"),
            ("https://u:p@Git.Example.com:8443/a/b", "git.example.com"),
            ("ssh://git@host:22/a/b.git/", "host"),
            ("work:a/b", "work"),
        ] {
            assert_eq!(server(url).as_deref(), Some(name), "{url}");
        }
        for url in ["/srv/a/b.git", "../b", "./a:b/c", "file:///srv/a/b", ""] {
            assert_eq!(server(url), None, "{url}");
        }
        assert_eq!(Kind::of_server("github.com"), Some(Kind::Github));
        assert_eq!(Kind::of_server("github.com.example.org"), None);
    }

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
