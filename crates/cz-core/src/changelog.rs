//! `CHANGELOG.md` in the Keep a Changelog 1.1.0 format. Text that exists is never rewritten.

use crate::{versions::Version, Message, Repo};
use std::{collections::HashSet, ops::Range};

pub const FILE: &str = "CHANGELOG.md";
const HEADER: &str = "# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]
";
const SECTIONS: [&str; 6] = [
    "Added",
    "Changed",
    "Deprecated",
    "Removed",
    "Fixed",
    "Security",
];
const MARK: &str = "<!-- cz-rs: drafted up to ";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bump {
    Patch,
    Minor,
    Major,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub section: &'static str,
    pub text: String,
}

/// What a range of commits means for users.
#[derive(Debug, Default)]
pub struct History {
    pub bump: Option<Bump>,
    pub entries: Vec<Entry>,
    /// Commits whose message is not a Conventional Commit.
    pub unclear: usize,
}

/// Reads the commits of `git log <range>`.
pub fn history(repo: &Repo, range: &[&str]) -> Result<History, String> {
    let log = [&["log", "--no-merges", "-z", "--format=%H%n%B"], range].concat();
    let log = repo.output(&log)?;
    let commits = log.split('\0').filter_map(|c| c.trim().split_once('\n'));
    Ok(read(commits))
}

/// Takes commits newest first, as pairs of hash and message.
fn read<'a>(commits: impl Iterator<Item = (&'a str, &'a str)>) -> History {
    let commits: Vec<_> = commits.collect();
    let here: HashSet<&str> = commits.iter().map(|(hash, _)| *hash).collect();
    let mut history = History::default();
    let mut reverted = HashSet::new();
    for (hash, text) in commits {
        if reverted.contains(hash) {
            continue;
        }
        let undone = text.split_once("This reverts commit ").map(|(_, rest)| {
            let end = rest.find(|c: char| !c.is_ascii_hexdigit());
            &rest[..end.unwrap_or(rest.len())]
        });
        match undone.filter(|h| h.len() == 40) {
            Some(target) if here.contains(target) => {
                reverted.insert(target);
            }
            Some(_) => {
                let title = text.lines().next().unwrap_or_default();
                let title = title.trim_start_matches("Revert \"").trim_end_matches('"');
                let text = format!("Reverted an earlier change: {title}");
                history.entries.push(Entry {
                    section: "Changed",
                    text,
                });
                history.bump = history.bump.max(Some(Bump::Patch));
            }
            None => history.add(text),
        }
    }
    history.entries.reverse();
    history
}

impl History {
    fn add(&mut self, text: &str) {
        let Ok(message) = Message::parse(text) else {
            self.unclear += 1;
            return;
        };
        let footer = message.body.lines().find_map(|line| {
            let marks = ["BREAKING CHANGE: ", "BREAKING-CHANGE: "];
            marks.iter().find_map(|m| line.strip_prefix(m))
        });
        let breaking = message.breaking || footer.is_some();
        let (section, bump) = match message.kind.as_str() {
            "feat" => ("Added", Bump::Minor),
            "fix" => ("Fixed", Bump::Patch),
            "perf" => ("Changed", Bump::Patch),
            _ if breaking => ("Changed", Bump::Patch),
            _ => return,
        };
        let bump = if breaking { Bump::Major } else { bump };
        self.bump = self.bump.max(Some(bump));
        let mut first = message.subject.chars();
        let capital = first.next().map(|c| c.to_uppercase().to_string());
        let mut text = capital.unwrap_or_default() + first.as_str();
        if let Some(scope) = &message.scope {
            text = format!("{scope}: {}", message.subject);
        }
        if breaking {
            text = format!("**Breaking:** {text}");
        }
        if let Some(what) = footer {
            text += &format!(". {what}");
        }
        self.entries.push(Entry { section, text });
    }
}

/// The version after `last`. Before 1.0 the numbers move one place to the right.
pub fn next(last: &Version, bump: Bump) -> Version {
    let (major, minor, patch) = match (bump, last.major) {
        (Bump::Major, 0) => (0, last.minor + 1, 0),
        (Bump::Major, _) => (last.major + 1, 0, 0),
        (Bump::Minor, 1..) => (last.major, last.minor + 1, 0),
        _ => (last.major, last.minor, last.patch + 1),
    };
    let pre = String::new();
    Version {
        major,
        minor,
        patch,
        pre,
    }
}

/// The entries as a changelog section, without its heading.
pub fn render(entries: &[Entry]) -> String {
    let mut parts = Vec::new();
    for section in SECTIONS {
        let lines = entries.iter().filter(|e| e.section == section);
        let lines: Vec<_> = lines.map(|e| format!("- {}", e.text)).collect();
        if !lines.is_empty() {
            parts.push(format!("### {section}\n\n{}", lines.join("\n")));
        }
    }
    parts.join("\n\n")
}

/// A `## ` section. Ranges are bytes in the file.
struct Section {
    heading: Range<usize>,
    /// Up to the next section, or to the link list at the end of the file.
    body: Range<usize>,
}

fn is_link(line: &str) -> bool {
    line.starts_with('[') && line.contains("]: ")
}

/// Finds headings of one level outside code blocks.
fn headings(text: &str, mark: &str) -> Vec<Range<usize>> {
    let (mut found, mut at, mut code) = (Vec::new(), 0, false);
    for line in text.split_inclusive('\n') {
        code ^= line.trim_start().starts_with("```");
        if !code && line.starts_with(mark) {
            found.push(at..at + line.trim_end().len());
        }
        at += line.len();
    }
    found
}

fn sections(text: &str) -> Vec<Section> {
    let headings = headings(text, "## ");
    let ends = headings.iter().skip(1).map(|h| h.start);
    let ends: Vec<_> = ends.chain([text.len()]).collect();
    let pairs = headings.into_iter().zip(ends);
    let section = |(heading, mut end): (Range<usize>, usize)| {
        for line in text[heading.end..end].lines().rev() {
            if !line.is_empty() && !is_link(line) {
                break;
            }
            end = heading.end + (line.as_ptr() as usize - text[heading.end..].as_ptr() as usize);
        }
        let body = heading.end..end.max(heading.end);
        Section { heading, body }
    };
    pairs.map(section).collect()
}

/// `1.2.0` from `## [1.2.0] - 2026-01-31`.
fn title<'a>(text: &'a str, section: &Section) -> &'a str {
    let line = text[section.heading.clone()][3..].trim();
    let name = line.trim_start_matches('[');
    name.split([']', ' ']).next().unwrap_or(name)
}

fn is_unreleased(text: &str, section: &Section) -> bool {
    title(text, section).eq_ignore_ascii_case("unreleased")
}

fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Makes sure there is an `Unreleased` section and returns the text.
fn with_unreleased(text: &str) -> String {
    if text.trim().is_empty() {
        return HEADER.into();
    }
    let all = sections(text);
    if all.iter().any(|s| is_unreleased(text, s)) {
        return text.into();
    }
    let nl = newline(text);
    let at = all.first().map_or(text.len(), |s| s.heading.start);
    let gap = if text[..at].ends_with('\n') { "" } else { nl };
    let after = if at == text.len() { "" } else { nl };
    format!(
        "{}{gap}## [Unreleased]{nl}{after}{}",
        &text[..at],
        &text[at..]
    )
}

fn unreleased(text: &str) -> Option<Section> {
    sections(text).into_iter().find(|s| is_unreleased(text, s))
}

fn is_mark(line: &str) -> bool {
    line.starts_with(MARK)
}

/// The text of the `Unreleased` section, without the comment `cz-rs` keeps in it.
pub fn unreleased_notes(text: &str) -> String {
    let Some(section) = unreleased(text) else {
        return String::new();
    };
    let lines = text[section.body].lines().filter(|l| !is_mark(l));
    lines.collect::<Vec<_>>().join("\n").trim().into()
}

/// The commit up to which entries were drafted.
pub fn drafted_up_to(text: &str) -> Option<&str> {
    let line = text.lines().find(|l| is_mark(l))?;
    line.strip_prefix(MARK)?.split(' ').next()
}

/// Adds entries to the `Unreleased` section and records `head` as the last drafted commit.
pub fn add(text: &str, entries: &[Entry], head: &str) -> String {
    let mut text = with_unreleased(text);
    let nl = newline(&text);
    for section in SECTIONS {
        let place = unreleased(&text).expect("it was just added").body;
        let have: Vec<&str> = text[place.clone()].lines().map(str::trim).collect();
        let new = entries.iter().filter(|e| e.section == section);
        let new = new.map(|e| format!("- {}", e.text));
        let new: Vec<_> = new.filter(|l| !have.contains(&l.as_str())).collect();
        if new.is_empty() {
            continue;
        }
        let new = new.join(nl);
        let body = &text[place.clone()];
        let groups = headings(body, "### ");
        let name = |h: &Range<usize>| body[h.clone()][4..].trim().to_string();
        let same = groups.iter().position(|h| name(h) == section);
        let order = |name: &str| SECTIONS.iter().position(|s| *s == name);
        let later = |h: &&Range<usize>| order(&name(h)) > order(section);
        let (at, insert) = if let Some(same) = same {
            let end = groups.get(same + 1).map_or(body.len(), |h| h.start);
            let used = body[..end].trim_end();
            let empty = used.len() == groups[same].end;
            let gap = if empty { nl } else { "" };
            (used.len(), format!("{nl}{gap}{new}"))
        } else if let Some(next) = groups.iter().find(later) {
            (next.start, format!("### {section}{nl}{nl}{new}{nl}{nl}"))
        } else {
            let used = body.trim_end().len();
            (used, format!("{nl}{nl}### {section}{nl}{nl}{new}"))
        };
        text.insert_str(place.start + at, &insert);
    }
    let mark = format!("{MARK}{head} -->");
    let old = text.lines().find(|l| is_mark(l)).map(String::from);
    match old {
        Some(old) => text.replacen(&old, &mark, 1),
        None => {
            let end = unreleased(&text).expect("it was just added").heading.end;
            text.insert_str(end, &format!("{nl}{nl}{mark}"));
            tidy(text)
        }
    }
}

fn tidy(mut text: String) -> String {
    if !text.ends_with('\n') {
        text.push_str(newline(&text));
    }
    text
}

/// Moves the `Unreleased` text into a dated version. `notes` stands in when there is none.
pub fn release(
    text: &str,
    version: &str,
    tag: &str,
    last: Option<&str>,
    date: &str,
    notes: &str,
) -> String {
    let text = with_unreleased(text);
    let nl = newline(&text);
    let place = unreleased(&text).expect("it was just added").body;
    let kept = unreleased_notes(&text);
    let body = match kept.is_empty() {
        true => notes.replace('\n', nl),
        // Cut from the file, so not a byte of what people wrote changes.
        false => {
            let lines = text[place.clone()].split_inclusive('\n');
            let lines: String = lines.filter(|l| !is_mark(l)).collect();
            lines.trim().into()
        }
    };
    let rest = &text[place.end..];
    let gap = if rest.trim().is_empty() { "" } else { nl };
    let section = format!("{nl}{nl}## [{version}] - {date}{nl}{nl}{body}{nl}{gap}");
    let done = format!("{}{section}{}", &text[..place.start], rest.trim_start());
    links(&done, version, tag, last)
}

/// Extends the comparison links at the end, in the style that is already there.
fn links(text: &str, version: &str, tag: &str, last: Option<&str>) -> String {
    let is_ours = |l: &&str| l.to_lowercase().starts_with("[unreleased]: ");
    let Some(line) = text.lines().rfind(is_ours) else {
        return text.into();
    };
    let url = line.split_once(": ").map_or("", |(_, url)| url);
    let (Some((site, _)), Some(last)) = (url.split_once("/compare/"), last) else {
        return text.into();
    };
    let nl = newline(text);
    let label = &line[..line.len() - url.len()];
    let new =
        format!("{label}{site}/compare/{tag}...HEAD{nl}[{version}]: {site}/compare/{last}...{tag}");
    text.replacen(line, &new, 1)
}

/// The newest version section: its version, its heading line and its text.
pub fn newest(text: &str) -> Option<(Version, String, String)> {
    let section = sections(text)
        .into_iter()
        .find(|s| !is_unreleased(text, s))?;
    let version = Version::parse(title(text, &section).trim_start_matches('v'))?;
    let heading = text[section.heading.clone()].to_string();
    Some((version, heading, text[section.body].trim().into()))
}

/// Today in UTC as `2026-01-31`.
pub fn date(seconds: u64) -> String {
    // Years start in March here, so the leap day comes last.
    let days = seconds / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = era * 400 + year + u64::from(month < 3);
    format!("{year}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn l1_the_next_version_follows_the_commits() {
        for (last, bump, wanted) in [
            ("1.2.3", Bump::Major, "2.0.0"),
            ("1.2.3", Bump::Minor, "1.3.0"),
            ("1.2.3", Bump::Patch, "1.2.4"),
            ("0.2.3", Bump::Major, "0.3.0"),
            ("0.2.3", Bump::Minor, "0.2.4"),
            ("0.2.3", Bump::Patch, "0.2.4"),
        ] {
            assert_eq!(next(&v(last), bump).to_string(), wanted, "{last} {bump:?}");
        }
    }

    #[test]
    fn l1_l2_commits_become_entries() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let revert = |h: &str| format!("Revert \"feat: x\"\n\nThis reverts commit {h}.");
        let (undo_a, undo_c) = (revert(&a), revert(&"c".repeat(40)));
        let log = [
            ("1", "feat(api): add login"),
            ("2", "chore: tidy up"),
            ("3", "perf: read less"),
            ("4", "fix!: drop v1\n\nWhy.\n\nBREAKING CHANGE: v1 is gone"),
            ("5", "did things"),
            (b.as_str(), undo_a.as_str()),
            (a.as_str(), "feat: never released"),
            ("6", undo_c.as_str()),
            ("7", "docs: explain"),
        ];
        let history = read(log.into_iter());
        assert_eq!(history.bump, Some(Bump::Major));
        assert_eq!(history.unclear, 1);
        assert_eq!(
            render(&history.entries),
            "### Added\n\n- api: add login\n\n### Changed\n\n- Reverted an earlier change: feat: x\n- Read less\n\n### Fixed\n\n- **Breaking:** Drop v1. v1 is gone"
        );
        assert_eq!(read([("1", "docs: x y")].into_iter()).bump, None);
    }

    const OLD: &str = "# Changelog\n\nIntro.\n\n## [Unreleased]\n\n### Fixed\n\n- By hand\n\n## [0.1.0] - 2026-01-01\n\n- First\n\n[Unreleased]: https://x.example/compare/v0.1.0...HEAD\n[0.1.0]: https://x.example/releases/tag/v0.1.0\n";

    fn entry(section: &'static str, text: &str) -> Entry {
        let text = text.into();
        Entry { section, text }
    }

    #[test]
    fn l2a_drafts_join_what_people_wrote() {
        let entries = [entry("Fixed", "Two"), entry("Added", "One")];
        let once = add(OLD, &entries, "abc");
        let wanted = OLD.replace(
            "## [Unreleased]\n\n### Fixed\n\n- By hand\n",
            "## [Unreleased]\n\n<!-- cz-rs: drafted up to abc -->\n\n### Added\n\n- One\n\n### Fixed\n\n- By hand\n- Two\n",
        );
        assert_eq!(once, wanted);
        assert_eq!(add(&once, &entries, "abc"), once);
        assert_eq!(drafted_up_to(&once), Some("abc"));
        let windows = add(&OLD.replace('\n', "\r\n"), &entries, "abc");
        assert_eq!(windows, wanted.replace('\n', "\r\n"));
    }

    #[test]
    fn l2_a_release_moves_the_text_and_extends_the_links() {
        let drafted = add(OLD, &[entry("Fixed", "Two")], "abc");
        let done = release(
            &drafted,
            "0.2.0",
            "v0.2.0",
            Some("v0.1.0"),
            "2026-02-03",
            "unused",
        );
        let wanted = "# Changelog\n\nIntro.\n\n## [Unreleased]\n\n## [0.2.0] - 2026-02-03\n\n### Fixed\n\n- By hand\n- Two\n\n## [0.1.0] - 2026-01-01\n\n- First\n\n[Unreleased]: https://x.example/compare/v0.2.0...HEAD\n[0.2.0]: https://x.example/compare/v0.1.0...v0.2.0\n[0.1.0]: https://x.example/releases/tag/v0.1.0\n";
        assert_eq!(done, wanted);
        let (version, heading, notes) = newest(&done).unwrap();
        assert_eq!(version, v("0.2.0"));
        assert_eq!(heading, "## [0.2.0] - 2026-02-03");
        assert_eq!(notes, "### Fixed\n\n- By hand\n- Two");
    }

    #[test]
    fn l2_a_first_changelog_is_complete() {
        let done = release(
            "",
            "0.1.0",
            "v0.1.0",
            None,
            "2026-02-03",
            "### Added\n\n- One",
        );
        let wanted = format!("{HEADER}\n## [0.1.0] - 2026-02-03\n\n### Added\n\n- One\n");
        assert_eq!(done, wanted);
        let bare = add(
            "# Changelog\n\n## 0.1.0\n\n- First\n",
            &[entry("Added", "One")],
            "abc",
        );
        assert_eq!(bare, "# Changelog\n\n## [Unreleased]\n\n<!-- cz-rs: drafted up to abc -->\n\n### Added\n\n- One\n\n## 0.1.0\n\n- First\n");
    }

    #[test]
    fn headings_in_code_are_text() {
        let text = "## [Unreleased]\n\n```\n## not a heading\n```\n- Kept\n";
        assert_eq!(unreleased_notes(text), "```\n## not a heading\n```\n- Kept");
    }

    #[test]
    fn dates_are_right() {
        for (seconds, wanted) in [
            (0, "1970-01-01"),
            (951_782_400, "2000-02-29"),
            (1_798_416_000, "2026-12-28"),
            (4_107_542_400, "2100-03-01"),
        ] {
            assert_eq!(date(seconds), wanted);
        }
    }
}
