//! Fills the pull request and issue templates of a repo.

use crate::{host::Templates, Repo};
use std::fs;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Section {
    /// The heading line. Empty for text before the first heading.
    heading: String,
    name: String,
    optional: bool,
    /// Only groups the deeper headings that follow it.
    group: bool,
}

/// Something the author said, and the headings it belongs under.
#[derive(Default)]
pub(crate) struct Answer {
    /// Heading to use when the template has no place for it. Empty for none.
    pub name: &'static str,
    pub words: &'static [&'static str],
    /// Headings that do as well, together with whatever is there already.
    pub or: &'static [&'static str],
    pub text: String,
}

pub(crate) struct Filled {
    pub body: String,
    /// Sections the author left out on purpose.
    pub left_out: Vec<String>,
}

/// Tracked files in the places the host reads templates from, relative to the root.
pub(crate) fn files(repo: &Repo, places: &Templates) -> Vec<String> {
    let glob = |folder: &str, what: &str| format!(":(top,icase,glob){folder}{what}");
    let mut globs: Vec<_> = places.folders.iter().map(|f| glob(f, "*")).collect();
    globs.push(glob(places.issues, "**"));
    let globs: Vec<_> = globs.iter().map(String::as_str).collect();
    let list = [
        &[
            "-c",
            "core.quotePath=false",
            "ls-files",
            "--full-name",
            "--",
        ][..],
        &globs,
    ];
    let list = repo.output(&list.concat()).unwrap_or_default();
    list.lines().map(String::from).collect()
}

pub(crate) fn read(repo: &Repo, path: &str) -> Result<String, String> {
    let path = repo.root()?.join(path);
    let text = fs::read_to_string(&path).map_err(|e| crate::git::at(&path, e))?;
    Ok(text.replace("\r\n", "\n"))
}

fn without_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        out.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, rest)| rest);
    }
    out + rest
}

fn level(line: &str) -> usize {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    let heading = (1..=6).contains(&hashes) && line[hashes..].starts_with(' ');
    if heading {
        hashes
    } else {
        0
    }
}

/// Sections of a Markdown template.
pub(crate) fn markdown(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut filled = false;
    let mut fenced = false;
    for line in without_comments(text).lines() {
        fenced ^= line.trim_start().starts_with("```");
        let deep = if fenced { 0 } else { level(line) };
        if deep > 0 {
            if let Some(last) = sections.last_mut() {
                let above = level(&last.heading);
                last.group = !filled && above > 0 && above < deep;
            }
            filled = false;
            sections.push(Section {
                heading: line.trim().into(),
                name: line.trim_matches(['#', ' ', ':']).into(),
                ..Section::default()
            });
        } else if !line.trim().is_empty() {
            filled = true;
            if sections.is_empty() {
                sections.push(Section {
                    name: "template".into(),
                    ..Section::default()
                });
            }
        }
    }
    sections
}

/// Sections of a GitHub issue form. It reads the few keys it needs, not all of YAML.
pub(crate) fn form(text: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut current: Option<(String, Section)> = None;
    let mut done = |field: Option<(String, Section)>| {
        sections.extend(
            field
                .filter(|(kind, s)| kind != "markdown" && !s.name.is_empty())
                .map(|(_, s)| s),
        );
    };
    for line in text
        .lines()
        .skip_while(|l| l.trim_end() != "body:")
        .map(str::trim)
    {
        if let Some(kind) = line.strip_prefix("- type:") {
            let section = Section {
                optional: true,
                ..Section::default()
            };
            done(current.replace((value(kind), section)));
        }
        let Some((_, section)) = &mut current else {
            continue;
        };
        if let Some(name) = line
            .strip_prefix("label:")
            .filter(|_| section.name.is_empty())
        {
            section.name = value(name);
            section.heading = format!("### {}", section.name);
        } else if line.starts_with("required:") && value(&line[9..]) == "true" {
            section.optional = false;
        }
    }
    done(current);
    sections
}

fn value(text: &str) -> String {
    text.trim().trim_matches(['"', '\'']).into()
}

/// A key at the top of a form, or in the front matter of a Markdown template.
pub(crate) fn setting(text: &str, key: &str) -> String {
    let mut lines = text.lines();
    let line = lines.find_map(|l| l.strip_prefix(key)?.strip_prefix(':'));
    let text = line.unwrap_or_default().trim();
    // Quotes keep a space at the end, as in `title: '[Bug] '`.
    text.trim_matches(['"', '\'']).into()
}

/// The template without its front matter.
pub(crate) fn content(text: &str) -> &str {
    let inside = text.trim_start().strip_prefix("---\n");
    let after = inside.and_then(|t| t.split_once("\n---"));
    after.map_or(text, |(_, rest)| {
        rest.split_once('\n').map_or("", |(_, r)| r)
    })
}

fn words(name: &str) -> Vec<String> {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|w| !w.is_empty()).map(str::to_lowercase);
    words.collect()
}

fn matches(name: &str, starts: &[&str]) -> bool {
    let words = words(name);
    // "Type of change" and "Breaking changes" ask for something else than what changed.
    let other = |w: &String| w == "type" || w.starts_with("breaking");
    !words.iter().any(other)
        && words
            .iter()
            .any(|w| starts.iter().any(|s| w.starts_with(s)))
}

/// Builds the body, or says which sections nothing fills.
pub(crate) fn fill(
    path: &str,
    sections: &[Section],
    answers: Vec<Answer>,
    extra: &[(String, String)],
) -> Result<Filled, String> {
    let given = |section: &Section| {
        let name = words(&section.name);
        extra.iter().position(|(n, _)| words(n) == name)
    };
    let mut used = vec![false; extra.len()];
    let mut texts: Vec<Vec<String>> = Vec::new();
    let mut left_out = Vec::new();
    let mut answers: Vec<_> = answers.into_iter().filter(|a| !a.text.is_empty()).collect();
    for section in sections {
        let mut text = Vec::new();
        if let Some(at) = given(section) {
            used[at] = true;
            text.push(extra[at].1.trim().to_string());
            if text[0].is_empty() {
                left_out.push(section.name.clone());
            }
        } else if let Some(at) = answers.iter().position(|a| matches(&section.name, a.words)) {
            text.push(answers.remove(at).text);
        }
        texts.push(text);
    }
    answers.retain(|answer| {
        let place = sections
            .iter()
            .position(|s| given(s).is_none() && matches(&s.name, answer.or));
        if let Some(at) = place {
            texts[at].insert(0, answer.text.clone());
        }
        place.is_none()
    });
    let mut parts = Vec::new();
    let mut missing = Vec::new();
    for (section, text) in sections.iter().zip(texts) {
        if text.is_empty() {
            if section.group {
                parts.push(section.heading.clone());
            } else if !section.optional {
                missing.push(format!("{:?}", section.name));
            }
        } else if text != [""] {
            let text = text.join("\n\n");
            parts.push(match section.heading.is_empty() {
                true => text,
                false => format!("{}\n\n{text}", section.heading),
            });
        }
    }
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Err(format!(
            "{path} asks for: {missing}. Read it, then add for each: --section \"<heading>=<text>\", or \"<heading>=\" to leave it out"
        ));
    }
    let mark = sections.iter().map(|s| level(&s.heading)).find(|&l| l > 0);
    let mark = "#".repeat(mark.unwrap_or(2));
    for ((name, text), _) in extra.iter().zip(used).filter(|(_, used)| !used) {
        if text.trim().is_empty() {
            return Err(format!("there is no section {name:?} to leave out"));
        }
        // Before the answers, whose last one may be the closing issue lines.
        parts.push(format!("{mark} {}\n\n{}", name.trim(), text.trim()));
    }
    for answer in answers {
        parts.push(match answer.name {
            "" => answer.text,
            name => format!("{mark} {name}\n\n{}", answer.text),
        });
    }
    Ok(Filled {
        body: parts.join("\n\n"),
        left_out,
    })
}

/// Whether a required fact is absent, or a copied placeholder stands in for it.
pub(crate) fn is_missing(text: &Option<String>) -> bool {
    let text = text.as_deref().unwrap_or_default().trim();
    let bare = text.trim_end_matches('.').to_lowercase();
    ["", "todo", "tbd", "n/a", "na", "none"].contains(&bare.as_str())
        || (text.starts_with('<') && text.ends_with('>') && !text.contains('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(sections: &[Section]) -> Vec<(&str, bool)> {
        sections
            .iter()
            .map(|s| (s.name.as_str(), !s.optional && !s.group))
            .collect()
    }

    #[test]
    fn p3_reads_markdown_templates() {
        let text = "<!--\n# not a heading\n-->\n# PR\n\n## Summary\n<!-- why -->\n\n```sh\n# no\n```\n### Tests\n";
        assert_eq!(
            names(&markdown(text)),
            [("PR", false), ("Summary", true), ("Tests", true)]
        );
        assert_eq!(names(&markdown("Fixes #(issue)\n")), [("template", true)]);
        assert!(markdown("<!-- only a comment -->\n").is_empty());
    }

    #[test]
    fn n2_reads_issue_forms_and_front_matter() {
        let text = "name: Bug\ntitle: '[bug] '\nbody:\n  - type: markdown\n    attributes:\n      value: |\n        label: no\n  - type: textarea\n    id: x\n    attributes:\n      label: Describe the bug\n    validations:\n      required: true\n  - type: checkboxes\n    attributes:\n      label: \"Extra\"\n      options:\n        - label: other\n";
        assert_eq!(
            names(&form(text)),
            [("Describe the bug", true), ("Extra", false)]
        );
        assert_eq!(setting(text, "title"), "[bug] ");
        assert_eq!(content("---\nname: x\n---\n\n## A\n"), "\n## A\n");
        assert_eq!(content("## A\n"), "## A\n");
    }

    #[test]
    fn p3_matches_whole_words_only() {
        assert!(matches("How did you test this change?", &["test"]));
        assert!(!matches("Latest version", &["test"]));
        assert!(!matches("Type of change", &["change"]));
    }

    #[test]
    fn p4_placeholders_are_not_facts() {
        for text in ["", " ", "TODO", "n/a", "None.", "<command and result>"] {
            assert!(is_missing(&Some(text.into())), "{text}");
        }
        assert!(!is_missing(&Some(
            "Not tested, needs a Windows machine".into()
        )));
    }
}
