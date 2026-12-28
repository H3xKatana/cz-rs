//! Reads a CODEOWNERS file and says who owns a path. The rules are GitHub's. A host with others
//! names no places in `Templates::owners`, so its file is never misread.

use crate::{
    git::at,
    host::{self, count, line as clean_line, Host},
    Error, Repo,
};
use std::{collections::BTreeMap, fmt::Write, fs};

/// GitHub ignores a file of this size or more.
const MAX_SIZE: usize = 3 * 1024 * 1024;
const MAX_SHOWN: usize = 10;

pub struct Owners {
    /// Path of the file these rules came from.
    pub place: &'static str,
    rules: Vec<Rule>,
    /// Lines GitHub skips, and why.
    pub invalid: Vec<(usize, String)>,
}

struct Rule {
    /// The plain text that every match begins with. Rules out most rules in one comparison.
    start: String,
    pattern: Vec<String>,
    /// Whether it also covers what is inside a folder that matches.
    below: bool,
    owners: Vec<String>,
}

impl Owners {
    pub fn parse(place: &'static str, text: &str) -> Self {
        let mut found = Self {
            place,
            rules: Vec::new(),
            invalid: Vec::new(),
        };
        if text.len() >= MAX_SIZE {
            let why = "the file is 3 MB or larger, so GitHub ignores all of it";
            found.invalid.push((1, why.into()));
            return found;
        }
        for (at, line) in text.lines().enumerate() {
            match rule(line) {
                Ok(rule) => found.rules.extend(rule),
                Err(why) => found.invalid.push((at + 1, why)),
            }
        }
        found
    }

    /// The owners of a file. The last matching line decides, and it may name nobody.
    pub fn of(&self, path: &str) -> &[String] {
        let parts: Vec<_> = path.split('/').collect();
        let hit = |r: &&Rule| path.starts_with(&r.start) && matches(&r.pattern, &parts, r.below);
        let rule = self.rules.iter().rev().find(hit);
        rule.map_or(&[], |r| &r.owners)
    }

    /// The file as it is in a commit.
    pub(crate) fn at(repo: &Repo, host: &dyn Host, commit: &str) -> Option<Self> {
        host.templates().owners.iter().find_map(|place| {
            let text = repo.output(&["show", &format!("{commit}:{place}")]).ok()?;
            Some(Self::parse(place, &text))
        })
    }

    fn in_folder(repo: &Repo, places: &[&'static str]) -> Result<Option<Self>, String> {
        let root = repo.root()?;
        for place in places {
            let path = root.join(place);
            if path.is_file() {
                let text = fs::read(&path).map_err(|e| at(&path, e))?;
                return Ok(Some(Self::parse(place, &String::from_utf8_lossy(&text))));
            }
        }
        Ok(None)
    }

    /// Whether a line names this person and nobody else.
    pub(crate) fn has_only(&self, me: &str) -> bool {
        let me = format!("@{me}");
        let only = |r: &Rule| r.owners.len() == 1 && r.owners[0].eq_ignore_ascii_case(&me);
        self.rules.iter().any(only)
    }
}

fn rule(line: &str) -> Result<Option<Rule>, String> {
    let words = words(line);
    let Some((pattern, owners)) = words.split_first() else {
        return Ok(None);
    };
    if line.trim_start().starts_with("\\#") {
        return Err("a pattern cannot start with #".into());
    }
    if pattern.starts_with('!') {
        return Err("a pattern cannot start with !".into());
    }
    if pattern.contains(['[', ']']) {
        return Err("a pattern cannot use [ ]".into());
    }
    if let Some(bad) = owners.iter().find(|o| !is_owner(o)) {
        let bad = clean_line(bad, 60);
        return Err(format!(
            "{bad:?} is not an owner. Write @user, @org/team or an email address"
        ));
    }
    let folder = pattern.ends_with('/');
    let path = pattern.trim_end_matches('/');
    let mut segments: Vec<String> = Vec::new();
    // Without a slash before its end, a pattern applies in every folder.
    if !path.contains('/') {
        segments.push("**".into());
    }
    let anywhere = !segments.is_empty();
    let path = path.strip_prefix('/').unwrap_or(path);
    let plain = path.find(['*', '?']).unwrap_or(path.len());
    let start = if anywhere { "" } else { &path[..plain] };
    segments.extend(path.split('/').map(String::from));
    if folder {
        segments.push("**".into());
    }
    // `docs/*` means the files directly in docs, unlike in .gitignore.
    let below = segments.last().is_some_and(|s| s != "*");
    Ok(Some(Rule {
        start: start.into(),
        pattern: segments,
        below,
        owners: owners.to_vec(),
    }))
}

/// Splits a line at spaces. A backslash keeps the next character, and a word that starts with #
/// begins a comment.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '#' if word.is_empty() => break,
            '\\' => word.extend(chars.next()),
            c if c.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn is_owner(text: &str) -> bool {
    let name = |t: &str| {
        let ok = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        !t.is_empty() && t.chars().all(ok)
    };
    match text.strip_prefix('@') {
        Some(login) => match login.split_once('/') {
            Some((org, team)) => name(org) && name(team),
            None => name(login),
        },
        None => text
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && name(host) && host.contains('.')),
    }
}

/// Whether a path fits a pattern, both split at `/`. `**` stands for any number of folders, and at
/// the end for everything inside. Needs no memory, and at most pattern length times path length
/// steps: after a mismatch only the last `**` can take more.
pub(crate) fn matches(pattern: &[impl AsRef<str>], path: &[&str], below: bool) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut folders = None;
    loop {
        match pattern.get(p).map(AsRef::as_ref) {
            Some("**") if p + 1 == pattern.len() => return t < path.len(),
            Some("**") => {
                folders = Some((p, t));
                p += 1;
                continue;
            }
            None if below || t == path.len() => return true,
            Some(part) if path.get(t).is_some_and(|text| fits(part, text)) => {
                (p, t) = (p + 1, t + 1);
                continue;
            }
            _ => {}
        }
        match folders {
            Some((at, from)) if from < path.len() => {
                folders = Some((at, from + 1));
                (p, t) = (at + 1, from + 1);
            }
            _ => return false,
        }
    }
}

/// `*` and `?` inside one segment.
fn fits(pattern: &str, text: &str) -> bool {
    // Most parts differ in their first byte, and this is the cheapest way to see it.
    let first = pattern.bytes().next();
    if first != text.bytes().next() && !matches!(first, Some(b'*' | b'?')) {
        return false;
    }
    let Some(plain) = pattern.find(['*', '?']) else {
        return pattern == text;
    };
    if !text.starts_with(&pattern[..plain]) {
        return false;
    }
    let (mut pattern, mut text) = (pattern[plain..].chars(), text[plain..].chars());
    let mut star = None;
    loop {
        let mut next = pattern.clone();
        match (next.next(), text.clone().next()) {
            (Some('*'), _) => {
                star = Some((next.clone(), text.clone()));
                pattern = next;
                continue;
            }
            (None, None) => return true,
            (Some(p), Some(t)) if p == '?' || p == t => {
                pattern = next;
                text.next();
                continue;
            }
            // The text is used up, so no star can take more.
            (_, None) => return false,
            _ => {}
        }
        let Some((after, from)) = &mut star else {
            return false;
        };
        from.next();
        (pattern, text) = (after.clone(), from.clone());
    }
}

pub(crate) fn changed(repo: &Repo, diff: &[&str]) -> Result<Vec<String>, String> {
    // Without rename detection a moved file counts at its old and its new place.
    let args = ["diff", "--name-only", "--no-renames", "-z"];
    let list = repo.output(&[&args[..], diff, &["--"]].concat())?;
    let names = list.split('\0').filter(|p| !p.is_empty());
    Ok(names.map(String::from).collect())
}

/// A file in a push that belongs to other people.
pub(crate) struct Foreign {
    pub file: String,
    pub owners: Vec<String>,
    /// Why the answer may be wrong about you.
    pub unsure: Option<&'static str>,
}

/// The first file changed between two commits that has owners, none of them you. Uses the
/// CODEOWNERS file of the older commit, so a push cannot change who owns what for itself.
pub(crate) fn foreign(repo: &Repo, old: &str, new: &str) -> Result<Option<Foreign>, String> {
    let host = host::of(repo)?.host;
    if host.templates().owners.is_empty() {
        return Err(host.unsupported("check code owners"));
    }
    let Some(owners) = Owners::at(repo, host, old) else {
        return Ok(None);
    };
    let mut me = Me::new(repo, host);
    for file in changed(repo, &[old, new])? {
        let names = owners.of(&file);
        let answers: Vec<_> = names.iter().map(|name| me.is(name)).collect();
        if names.is_empty() || answers.contains(&Mine::Yes) {
            continue;
        }
        let unsure = answers.iter().find_map(|a| match a {
            Mine::Unsure(why) => Some(*why),
            _ => None,
        });
        return Ok(Some(Foreign {
            owners: names.to_vec(),
            file,
            unsure,
        }));
    }
    Ok(None)
}

#[derive(Clone, Copy, PartialEq)]
enum Mine {
    Yes,
    No,
    Unsure(&'static str),
}

/// Who is pushing: the account the host names, and the email git commits with.
struct Me<'a> {
    repo: &'a Repo,
    host: &'a dyn Host,
    email: String,
    login: Option<Option<String>>,
    known: BTreeMap<String, Mine>,
}

impl<'a> Me<'a> {
    fn new(repo: &'a Repo, host: &'a dyn Host) -> Self {
        Self {
            repo,
            host,
            email: repo.output(&["config", "user.email"]).unwrap_or_default(),
            login: None,
            known: BTreeMap::new(),
        }
    }

    fn is(&mut self, owner: &str) -> Mine {
        let sure = |mine| if mine { Mine::Yes } else { Mine::No };
        let Some(name) = owner.strip_prefix('@') else {
            return sure(owner.eq_ignore_ascii_case(&self.email));
        };
        if let Some(known) = self.known.get(name) {
            return *known;
        }
        let login = self.login.get_or_insert_with(|| self.host.me(self.repo));
        let mine = match (login, name.split_once('/')) {
            (None, _) => Mine::Unsure("you are unknown, run: cz-rs doctor"),
            (Some(login), None) => sure(login.eq_ignore_ascii_case(name)),
            (Some(login), Some((org, team))) => {
                match self.host.in_team(self.repo, org, team, login) {
                    Some(member) => sure(member),
                    None => Mine::Unsure("nobody confirms that you are in that team"),
                }
            }
        };
        self.known.insert(name.into(), mine);
        mine
    }
}

/// The owners of changed files, ready to print, and the lines GitHub skips.
pub struct Report {
    pub text: String,
    pub invalid: Vec<String>,
}

/// Without `since`: what this branch changed since it left the default branch, with uncommitted
/// and new files.
pub fn report(repo: &Repo, since: Option<&str>) -> Result<Report, Error> {
    let host = host::of(repo)?.host;
    let places = host.templates().owners;
    if places.is_empty() {
        return Err(host.unsupported("read code owners").into());
    }
    let Some(owners) = Owners::in_folder(repo, places)? else {
        let text = format!(
            "ok no CODEOWNERS file. {} reads {}\n",
            host.name(),
            places.join(", ")
        );
        return Ok(Report {
            text,
            invalid: Vec::new(),
        });
    };
    let mut files = match since {
        Some(rev) if rev.starts_with('-') => {
            return Err(Error::Other(format!("{rev:?} is not a commit or a range")))
        }
        Some(rev) => changed(repo, &[rev])?,
        None => {
            let base = repo.output(&["merge-base", "HEAD", "refs/remotes/origin/HEAD"]);
            let mut files = changed(repo, &[base.as_deref().unwrap_or("HEAD")])?;
            let list = ["ls-files", "--others", "--exclude-standard", "--full-name"];
            let new = repo.output(&[&list[..], &["-z", ":/"]].concat())?;
            files.extend(new.split('\0').filter(|p| !p.is_empty()).map(String::from));
            files
        }
    };
    files.sort();
    files.dedup();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in &files {
        let names = owners.of(file).join(" ");
        groups.entry(names).or_default().push(clean_line(file, 200));
    }
    let mut text = String::new();
    let nobody = groups.remove("");
    let groups = groups.into_iter();
    for (names, files) in groups.chain(nobody.map(|files| ("no owner".into(), files))) {
        let _ = writeln!(
            text,
            "{}: {}",
            clean_line(&names, 300),
            some(&files, MAX_SHOWN)
        );
    }
    let _ = writeln!(
        text,
        "ok {} by {}",
        count(files.len(), "changed file"),
        owners.place
    );
    let skipped = |(line, why): &(usize, String)| {
        format!("{} line {line} is skipped by GitHub: {why}", owners.place)
    };
    Ok(Report {
        text,
        invalid: owners.invalid.iter().map(skipped).collect(),
    })
}

/// The first few, and how many more there are.
pub(crate) fn some(all: &[String], max: usize) -> String {
    let mut text = all[..all.len().min(max)].join(", ");
    if all.len() > max {
        let _ = write!(text, " and {} more", all.len() - max);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners(text: &str) -> Owners {
        Owners::parse("CODEOWNERS", text)
    }

    /// The example file from GitHub's documentation, one pattern at a time.
    #[test]
    fn o1_patterns_mean_what_github_documents() {
        for (pattern, yes, no) in [
            ("*", &["a", "a/b/c"][..], &[][..]),
            ("*.js", &["a.js", "x/y/a.js"], &["a.jsx", "js"]),
            (
                "/build/logs/",
                &["build/logs/a", "build/logs/x/a"],
                &["x/build/logs/a", "build/logs"],
            ),
            (
                "docs/*",
                &["docs/a.md"],
                &["docs/build-app/a.md", "x/docs/a.md"],
            ),
            ("apps/", &["apps/a", "x/apps/y/a"], &["apps", "myapps/a"]),
            (
                "**/logs",
                &["build/logs/a", "deeply/nested/logs/x/a", "logs"],
                &["blogs/a"],
            ),
            (
                "/apps/github",
                &["apps/github", "apps/github/a"],
                &["apps/githubs/a", "apps/a"],
            ),
            ("/*", &["a"], &["a/b"]),
            ("a/**/z", &["a/z", "a/b/c/z"], &["a/b"]),
            ("src/**", &["src/a", "src/a/b"], &["src", "x/src/a"]),
            ("a?c", &["abc", "x/aéc"], &["ac", "Abc"]),
            ("*-x-*", &["1-x-2-x-3"], &["1-x"]),
            ("with\\ space", &["with space"], &["with"]),
        ] {
            let file = owners(&format!("{pattern} @me"));
            assert!(file.invalid.is_empty(), "{pattern}");
            for path in yes {
                assert_eq!(file.of(path), ["@me"], "{pattern} {path}");
            }
            for path in no {
                assert!(file.of(path).is_empty(), "{pattern} {path}");
            }
        }
    }

    #[test]
    fn o2_the_last_match_wins_and_may_name_nobody() {
        let file = owners("# c\n* @a @o/t\n\n/apps/ @b #why\n/apps/github\n*.go x@example.com\n");
        assert_eq!(file.of("x"), ["@a", "@o/t"]);
        assert_eq!(file.of("apps/x"), ["@b"]);
        assert!(file.of("apps/github/x").is_empty());
        assert_eq!(file.of("apps/github/x.go"), ["x@example.com"]);
    }

    #[test]
    fn o3_invalid_lines_are_skipped_and_named() {
        let file = owners("* @a\n!x @b\n*.[ch] @b\n\\#x @b\nx bob\ny @b/\n");
        let lines: Vec<_> = file.invalid.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [2, 3, 4, 5, 6]);
        assert_eq!(file.of("x"), ["@a"]);
        assert_eq!(owners(&"a".repeat(MAX_SIZE)).invalid.len(), 1);
    }

    /// Compares with a slow matcher that tries everything, on all short patterns and paths.
    #[test]
    fn o1_matching_agrees_with_trying_everything() {
        fn slow(pattern: &[&str], path: &[&str], below: bool) -> bool {
            match (pattern, path) {
                (["**"], _) => !path.is_empty(),
                (["**", rest @ ..], _) => (0..=path.len()).any(|n| slow(rest, &path[n..], below)),
                ([], _) => below || path.is_empty(),
                ([p, rest @ ..], [t, more @ ..]) => {
                    let (p, t): (Vec<_>, Vec<_>) = (p.chars().collect(), t.chars().collect());
                    slow_part(&p, &t) && slow(rest, more, below)
                }
                _ => false,
            }
        }
        fn slow_part(pattern: &[char], text: &[char]) -> bool {
            match (pattern, text) {
                (['*', rest @ ..], _) => (0..=text.len()).any(|n| slow_part(rest, &text[n..])),
                ([p, rest @ ..], [t, more @ ..]) => (*p == '?' || p == t) && slow_part(rest, more),
                _ => pattern.is_empty() && text.is_empty(),
            }
        }
        fn all<'a>(parts: &[&'a str], max: usize) -> Vec<Vec<&'a str>> {
            let mut lists: Vec<Vec<&str>> = vec![Vec::new()];
            let mut from = 0;
            for _ in 0..max {
                let to = lists.len();
                for at in from..to {
                    for part in parts {
                        lists.push([&lists[at][..], &[*part]].concat());
                    }
                }
                from = to;
            }
            lists
        }
        let paths = all(&["a", "ab", "aéa", "b"], 4);
        for pattern in all(&["**", "*", "a", "a*", "*a", "a?a", "*a*b"], 4) {
            for path in &paths {
                for below in [true, false] {
                    let (fast, slow) =
                        (matches(&pattern, path, below), slow(&pattern, path, below));
                    assert_eq!(fast, slow, "{pattern:?} {path:?} {below}");
                }
            }
        }
    }

    #[test]
    fn o1_matching_stays_cheap() {
        let pattern = format!("{}x @a", "**/*a*a*a*/".repeat(200));
        let path = format!("{}y", "aaaaaaaaaaaaaaaa/".repeat(200));
        let file = owners(&format!("{pattern}\n").repeat(20));
        let start = std::time::Instant::now();
        assert!(file.of(&path).is_empty());
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}
