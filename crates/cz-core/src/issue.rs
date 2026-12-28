//! Opens issues that someone can act on, after looking for the same one.

use crate::{
    approve::{self, Person},
    commit, gh, message,
    pr::{created, own_text, Target},
    scan,
    template::{self, Answer},
    Config, Error, Finding, Level, Repo,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bug,
    Feature,
}

/// What the author says. A bug uses `what` to `environment`, a feature the rest.
#[derive(Clone, Debug)]
pub struct Draft {
    pub kind: Kind,
    pub title: String,
    pub what: Option<String>,
    pub steps: Option<String>,
    pub expected: Option<String>,
    pub environment: Option<String>,
    pub problem: Option<String>,
    pub proposal: Option<String>,
    pub alternatives: Option<String>,
    pub sections: Vec<(String, String)>,
    pub labels: Vec<String>,
    /// The author has read the likely duplicates, and none is the same.
    pub is_new: bool,
}

pub struct Opened {
    pub number: u64,
    pub url: String,
    pub warnings: Vec<Finding>,
}

struct Similar {
    number: u64,
    title: String,
    state: String,
}

/// One required or optional fact: option, heading, headings of templates it fits, and its text.
type Field<'a> = (
    &'a str,
    &'static str,
    &'static [&'static str],
    &'a Option<String>,
);

pub fn open(repo: &Repo, config: &Config, draft: &Draft, person: Person) -> Result<Opened, Error> {
    let mut missing = Vec::new();
    if draft.title.trim().is_empty() || message::is_vague(&draft.title) {
        missing.push(format!(
            "title {:?} does not say what it is about",
            draft.title
        ));
    }
    if draft.title.contains('\n') || draft.title.chars().count() > 256 {
        missing.push("the title must be one line of at most 256 characters".into());
    }
    let (template, title) = template(repo, draft)?;
    let filled = body(draft, &template, &mut missing);
    let filled = match filled {
        Some(filled) if missing.is_empty() => filled,
        _ => {
            let block = |text| Finding {
                level: Level::Block,
                text,
            };
            return Err(Error::Rejected(missing.into_iter().map(block).collect()));
        }
    };
    let body = own_text(config, filled.body)?;
    let found = scan::text(repo, config, "issue text", &format!("{title}\n{body}"));
    let warnings = commit::sort_out(found)?;

    let target = Target::find(repo)?;
    let similar = similar(repo, &target.slug, &draft.title)?;
    let list: Vec<_> = similar
        .iter()
        .map(|s| format!("#{} {} {:?}", s.number, s.state, s.title))
        .collect();
    if !similar.is_empty() && !draft.is_new {
        let list = list.join("\n  | ");
        return Err(Error::Other(format!(
            "these may be the same (titles written by others on GitHub):\n  | {list}\nRead them with: gh issue view <number>. If none is the same, repeat with --new"
        )));
    }

    let mut text = format!("open an issue on {}\ntitle: {title}\n", target.slug);
    if !draft.labels.is_empty() {
        text += &format!("labels: {}\n", draft.labels.join(", "));
    }
    if !list.is_empty() {
        text += &format!("similar ones: {}\n", list.join(", "));
    }
    if !filled.left_out.is_empty() {
        text += &format!("left out of the template: {}\n", filled.left_out.join(", "));
    }
    text += &format!("description:\n\n{body}");
    approve::require(repo, config, &text, person)?;

    let title_option = format!("--title={title}");
    let labels: Vec<_> = draft
        .labels
        .iter()
        .map(|l| format!("--label={l}"))
        .collect();
    let mut args = vec!["issue", "create", "--repo", &target.slug, &title_option];
    args.extend(["--body-file", "-"]);
    args.extend(labels.iter().map(String::as_str));
    let result = gh::call(repo, &args, &body, gh::LIMIT);
    let made = match result {
        Ok(text) => created(&text)
            .ok_or_else(|| "gh did not print the address of the new issue".to_string()),
        Err(why) => Err(why),
    };
    let (number, url) = match made {
        Ok(made) => made,
        Err(why) => match find_mine(repo, &target.slug, &title, &similar) {
            Ok(Some(found)) => found,
            Ok(None) => return Err(format!("{why}. No issue with this title was found afterwards").into()),
            Err(e) => {
                return Err(format!(
                    "{why}. It is not known whether the issue was opened ({e}). Look at the list before you try again: gh issue list --author @me"
                )
                .into())
            }
        },
    };
    Ok(Opened {
        number,
        url,
        warnings,
    })
}

struct Template {
    path: String,
    sections: Vec<template::Section>,
}

/// The repo's template for this kind of issue, and the title with the prefix it asks for.
fn template(repo: &Repo, draft: &Draft) -> Result<(Template, String), String> {
    let words: &[&str] = match draft.kind {
        Kind::Bug => &["bug"],
        Kind::Feature => &["feature", "enhancement", "request", "proposal"],
    };
    let files = template::files(repo);
    let inside = |file: &&String| {
        let file = file.to_lowercase();
        let ending = [".md", ".yml", ".yaml"].iter().any(|e| file.ends_with(e));
        file.starts_with(".github/issue_template/") && ending && !file.contains("/config.y")
    };
    let mut chosen = None;
    // The file name says it best; `name:` helps when it does not.
    let mut folder = Vec::new();
    for path in files.iter().filter(inside) {
        folder.push((path, template::read(repo, path)?));
    }
    for word in words {
        chosen = chosen.or_else(|| {
            let by_file = folder
                .iter()
                .find(|(path, _)| path.to_lowercase().contains(word));
            by_file.or_else(|| {
                let name = |text: &str| template::setting(text, "name").to_lowercase();
                folder.iter().find(|(_, text)| name(text).contains(word))
            })
        });
    }
    let single = || {
        let old = |file: &&String| {
            let name = file.to_lowercase();
            [
                ".github/issue_template.md",
                "issue_template.md",
                "docs/issue_template.md",
            ]
            .contains(&name.as_str())
        };
        files.iter().find(old)
    };
    let (path, text) = match (chosen, single()) {
        (Some((path, text)), _) => (path.to_string(), text.clone()),
        (None, Some(path)) => (path.clone(), template::read(repo, path)?),
        (None, None) => Default::default(),
    };
    let sections = if path.to_lowercase().ends_with(".md") {
        template::markdown(template::content(&text))
    } else {
        template::form(&text)
    };
    let prefix = template::setting(&text, "title");
    let title = draft.title.trim();
    let title = if title
        .to_lowercase()
        .starts_with(prefix.trim().to_lowercase().as_str())
    {
        title.to_string()
    } else {
        format!("{} {title}", prefix.trim())
    };
    Ok((Template { path, sections }, title))
}

fn body(draft: &Draft, template: &Template, missing: &mut Vec<String>) -> Option<template::Filled> {
    // In the order they claim a heading: "Steps to reproduce the bug" is about the steps.
    let bug: [Field; 4] = [
        (
            "steps",
            "Steps to reproduce",
            &["step", "repro"],
            &draft.steps,
        ),
        ("expected", "Expected", &["expect"], &draft.expected),
        (
            "env",
            "Environment",
            &["version", "environment", "platform", "system", "os"],
            &draft.environment,
        ),
        (
            "what",
            "What happens",
            &[
                "describ",
                "description",
                "bug",
                "what",
                "summary",
                "problem",
                "actual",
                "current",
            ],
            &draft.what,
        ),
    ];
    let feature: [Field; 3] = [
        (
            "alternatives",
            "Alternatives",
            &["alternativ"],
            &draft.alternatives,
        ),
        (
            "proposal",
            "Proposal",
            &["solution", "propos", "feature", "like", "want", "what"],
            &draft.proposal,
        ),
        (
            "problem",
            "Problem",
            &[
                "problem",
                "motivation",
                "why",
                "need",
                "context",
                "summary",
                "describ",
                "description",
            ],
            &draft.problem,
        ),
    ];
    let fields = match draft.kind {
        Kind::Bug => &bug[..],
        Kind::Feature => &feature[..],
    };
    for (option, name, _, text) in fields.iter().rev() {
        if *option != "alternatives" && template::is_missing(text) {
            missing.push(format!(
                "{} is missing. Add --{option} \"<text>\"",
                name.to_lowercase()
            ));
        }
    }
    let answer = |(_, name, words, text): &Field| Answer {
        name,
        words,
        text: text.as_deref().unwrap_or_default().trim().into(),
        ..Answer::default()
    };
    let mut answers: Vec<_> = fields.iter().map(answer).collect();
    if template.sections.is_empty() {
        // Without a template, in the order a reader wants: what first.
        answers.rotate_right(1);
        if draft.kind == Kind::Feature {
            answers.swap(1, 2);
        }
    }
    match template::fill(&template.path, &template.sections, answers, &draft.sections) {
        Ok(filled) => Some(filled),
        Err(why) => {
            missing.push(why);
            None
        }
    }
}

/// Words that say what a title is about.
fn keywords(title: &str) -> Vec<String> {
    const FILLER: &[&str] = &[
        "about", "after", "before", "cannot", "does", "doesn", "error", "fails", "feature", "from",
        "have", "into", "issue", "should", "support", "that", "this", "when", "with", "without",
    ];
    let words = title.split(|c: char| !c.is_alphanumeric());
    let mut words: Vec<_> = words
        .filter(|w| w.chars().count() > 3)
        .map(|w| w.to_lowercase().trim_end_matches('s').to_string())
        .filter(|w| !FILLER.contains(&w.as_str()))
        .collect();
    words.sort();
    words.dedup();
    words
}

/// Whether two titles share at least half of the words of the shorter one.
fn is_similar(a: &str, b: &str) -> bool {
    if a.trim().eq_ignore_ascii_case(b.trim()) {
        return true;
    }
    let (a, b) = (keywords(a), keywords(b));
    let shared = a.iter().filter(|w| b.contains(w)).count();
    // One word in common says little, unless there is only one.
    shared * 2 >= a.len().min(b.len()) && shared >= a.len().max(b.len()).min(2) && shared > 0
}

/// Open and closed issues with a similar title, best guesses only.
fn similar(repo: &Repo, slug: &str, title: &str) -> Result<Vec<Similar>, String> {
    let mut words = keywords(title);
    // Longer words say more, and GitHub accepts at most five ORs.
    words.sort_by_key(|w| std::cmp::Reverse(w.len()));
    words.truncate(6);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let search = format!("--search={} in:title", words.join(" OR "));
    let args = ["issue", "list", "--repo", slug, "--state", "all", &search];
    let list = gh::json(
        repo,
        &[
            &args[..],
            &["--limit", "50", "--json", "number,title,state,url"],
        ]
        .concat(),
    )?;
    let found = list.as_array().into_iter().flatten().map(|issue| Similar {
        number: issue["number"].as_u64().unwrap_or_default(),
        title: gh::line(issue["title"].as_str().unwrap_or_default(), 120),
        state: gh::line(issue["state"].as_str().unwrap_or_default(), 20).to_lowercase(),
    });
    Ok(found
        .filter(|s| is_similar(&s.title, title))
        .take(5)
        .collect())
}

/// Looks for the issue after an error, because it may have been created all the same.
fn find_mine(
    repo: &Repo,
    slug: &str,
    title: &str,
    before: &[Similar],
) -> Result<Option<(u64, String)>, String> {
    let args = [
        "issue", "list", "--repo", slug, "--state", "all", "--author", "@me",
    ];
    let list = gh::json(
        repo,
        &[&args[..], &["--limit", "10", "--json", "number,title,url"]].concat(),
    )?;
    let found = list.as_array().into_iter().flatten().find(|issue| {
        issue["title"] == title && !before.iter().any(|s| issue["number"] == s.number)
    });
    Ok(found.map(|issue| {
        let url = issue["url"].as_str().unwrap_or_default();
        (
            issue["number"].as_u64().unwrap_or_default(),
            gh::line(url, 200),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn n3_similar_titles_share_their_main_words() {
        let title = "commit hook fails on merge commits";
        for other in [
            "Merge commits are refused by the commit hook",
            "commit hook fails on merge commits",
            "Hook breaks merge",
        ] {
            assert!(is_similar(other, title), "{other}");
        }
        for other in [
            "Add dark mode",
            "Release fails on Windows",
            "",
            "hook up CI",
        ] {
            assert!(!is_similar(other, title), "{other}");
        }
    }
}
