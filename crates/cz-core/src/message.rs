use crate::config::{Config, Level};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub subject: String,
    /// Everything after the header, footers included.
    pub body: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub text: String,
}

impl Message {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (header, body) = text.trim().split_once('\n').unwrap_or((text.trim(), ""));
        let bad = || format!("header {header:?} is not `type(scope): subject`");
        let (prefix, subject) = header.split_once(':').ok_or_else(bad)?;
        let (prefix, breaking) = match prefix.strip_suffix('!') {
            Some(p) => (p, true),
            None => (prefix, false),
        };
        let (kind, scope) = match prefix.split_once('(') {
            Some((k, rest)) => (k, Some(rest.strip_suffix(')').ok_or_else(bad)?.to_string())),
            None => (prefix, None),
        };
        if kind.is_empty() || !kind.chars().all(|c| c.is_alphanumeric() || c == '-') {
            return Err(bad());
        }
        Ok(Self {
            kind: kind.into(),
            scope: scope.filter(|s| !s.is_empty()),
            breaking,
            subject: subject.trim().into(),
            body: body.trim().into(),
        })
    }

    pub fn header(&self) -> String {
        let scope = self
            .scope
            .as_ref()
            .map(|s| format!("({s})"))
            .unwrap_or_default();
        let bang = if self.breaking { "!" } else { "" };
        format!("{}{scope}{bang}: {}", self.kind, self.subject)
    }

    pub fn render(&self) -> String {
        if self.body.is_empty() {
            format!("{}\n", self.header())
        } else {
            format!("{}\n\n{}\n", self.header(), self.body)
        }
    }

    pub fn check(&self, config: &Config) -> Vec<Finding> {
        let mut found = Vec::new();
        let mut add = |level: Level, text: String| {
            let level = config.effective(level);
            if level != Level::Off {
                found.push(Finding { level, text });
            }
        };
        let rules = &config.rules;
        if self.subject.is_empty() {
            add(Level::Block, "subject is empty".into());
        } else if is_vague(&self.subject) {
            add(
                rules.vague_subject,
                format!("subject {:?} does not say what changed", self.subject),
            );
        }
        if !config.types.contains_key(&self.kind) {
            let known: Vec<_> = config.types.keys().map(String::as_str).collect();
            add(
                rules.unknown_type,
                format!(
                    "unknown type {:?}, use one of: {}",
                    self.kind,
                    known.join(" ")
                ),
            );
        }
        if let Some(scope) = &self.scope {
            if !config.scopes.is_empty() && !config.scopes.contains(scope) {
                add(
                    rules.unknown_scope,
                    format!(
                        "unknown scope {scope:?}, use one of: {}",
                        config.scopes.join(" ")
                    ),
                );
            }
        }
        let length = self.header().chars().count();
        if length > config.max_header {
            add(
                rules.header_length,
                format!(
                    "header is {length} characters, limit is {}",
                    config.max_header
                ),
            );
        }
        if self.subject.ends_with('.') {
            add(rules.trailing_period, "subject ends with a period".into());
        }
        found
    }
}

pub(crate) fn is_vague(subject: &str) -> bool {
    const FILLER: &[&str] = &[
        "a",
        "the",
        "some",
        "stuff",
        "things",
        "code",
        "file",
        "files",
        "it",
        "wip",
        "misc",
        "update",
        "updates",
        "updated",
        "change",
        "changes",
        "changed",
        "fix",
        "fixes",
        "fixed",
        "minor",
        "small",
        "various",
        "improve",
        "improvements",
        "more",
        "work",
        "commit",
    ];
    subject
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .all(|w| FILLER.contains(&w.to_lowercase().as_str()))
}

const EMAILS: &[&str] = &[
    "noreply@anthropic.com",
    "noreply@openai.com",
    "noreply@opencode.ai",
    "cursoragent@cursor.com",
    "aider@aider.chat",
    "noreply@aider.chat",
    "amp@ampcode.com",
    "crush@charm.land",
    "qwen-coder@alibabacloud.com",
    "copilot@users.noreply.github.com",
    "claude[bot]@users.noreply.github.com",
    "devin-ai-integration[bot]@users.noreply.github.com",
    "gemini-code-assist[bot]@users.noreply.github.com",
    "google-labs-jules[bot]@users.noreply.github.com",
];

pub(crate) fn is_agent_email(email: &str) -> bool {
    let email = email.to_lowercase();
    // GitHub addresses may carry a numeric prefix: 123+name@users.noreply.github.com
    let bare = email.split_once('+').map_or(email.as_str(), |(_, e)| e);
    EMAILS.contains(&email.as_str()) || EMAILS.contains(&bare)
}

/// Matches on addresses and full product names, because "Claude" is also a person's name.
fn is_ai_coauthor(who: &str) -> bool {
    const NAMES: &[&str] = &[
        "claude code",
        "claude opus",
        "claude sonnet",
        "claude haiku",
        "claude fable",
        "github copilot",
        "openai codex",
        "gemini cli",
        "opencode",
        "cursor agent",
    ];
    let (name, email) = who.split_once('<').unwrap_or((who, ""));
    let email = email.trim_end_matches('>');
    is_agent_email(email) || NAMES.iter().any(|n| name.trim().starts_with(n))
}

/// Matches only a line that is nothing but the credit, so prose about these tools stays.
fn is_ai_credit(line: &str) -> bool {
    const TOOLS: &[&str] = &[
        "claude code",
        "claude opus",
        "claude sonnet",
        "claude haiku",
        "claude fable",
        "claude",
        "github copilot",
        "openai codex",
        "codex",
        "gemini cli",
        "opencode",
        "cursor",
        "crush",
        "aider",
    ];
    let text = line.trim_start_matches(|c: char| !c.is_alphanumeric());
    [
        "generated with ",
        "generated by ",
        "created with ",
        "made with ",
        "made-with: ",
    ]
    .iter()
    .filter_map(|p| text.strip_prefix(p))
    .map(|rest| rest.trim_start_matches('['))
    .any(|rest| {
        TOOLS
            .iter()
            .filter_map(|t| rest.strip_prefix(t))
            .any(|after| {
                let after =
                    after.trim_start_matches(|c: char| c.is_ascii_digit() || " .".contains(c));
                ["", "]"].contains(&after)
                    || ["](", "(http", "http", "<"]
                        .iter()
                        .any(|p| after.starts_with(p))
            })
    })
}

fn is_ai_line(line: &str) -> bool {
    let line = line.trim().to_lowercase();
    match line.strip_prefix("co-authored-by:") {
        Some(who) => is_ai_coauthor(who),
        None => is_ai_credit(&line),
    }
}

/// Returns the text without AI lines, or `None` when it has none.
pub(crate) fn strip_ai_bytes(text: &[u8]) -> Option<Vec<u8>> {
    let is_ai = |line: &&[u8]| is_ai_line(&String::from_utf8_lossy(line));
    let lines = || text.split(|&b| b == b'\n');
    if !lines().any(|l| is_ai(&l)) {
        return None;
    }
    let kept: Vec<_> = lines().filter(|l| !is_ai(l)).collect();
    let mut out = kept.join(&b'\n');
    out.truncate(out.trim_ascii_end().len());
    out.push(b'\n');
    Some(out)
}

pub fn strip_ai(text: &str) -> String {
    match strip_ai_bytes(text.as_bytes()) {
        Some(out) => String::from_utf8(out).expect("whole lines of UTF-8"),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::from_layers;

    fn blocks(text: &str, config: &str) -> Vec<String> {
        let config = from_layers(&[("test".into(), config.into())]).unwrap();
        let found = Message::parse(text).unwrap().check(&config);
        found
            .into_iter()
            .filter(|f| f.level == Level::Block)
            .map(|f| f.text)
            .collect()
    }

    #[test]
    fn round_trips() {
        for text in [
            "feat: add login\n",
            "fix(api)!: drop v1\n\nBREAKING CHANGE: v1 is gone\n",
        ] {
            assert_eq!(Message::parse(text).unwrap().render(), text);
        }
    }

    #[test]
    fn rejects_text_without_a_type() {
        for text in ["fixed stuff", "", ": x", "two words: x", "feat(api: x"] {
            assert!(Message::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn each_rule_blocks() {
        assert!(blocks("feat:", "")[0].contains("empty"));
        assert!(blocks("fix: fixed some stuff", "")[0].contains("does not say"));
        assert!(blocks("feature: add login", "")[0].contains("unknown type"));
        assert!(blocks("feat(web): add login", "scopes = ['api']")[0].contains("unknown scope"));
        assert!(blocks("feat: add login page", "max_header = 10")[0].contains("limit is 10"));
        assert!(blocks("fix: update login redirect", "").is_empty());
    }

    #[test]
    fn rules_can_be_turned_off_or_down() {
        assert!(blocks("fix: wip", "[rules]\nvague-subject = 'off'").is_empty());
        let config = from_layers(&[]).unwrap();
        let found = Message::parse("feat: add login.").unwrap().check(&config);
        assert_eq!(found[0].level, Level::Warn);
    }

    #[test]
    fn strips_ai_lines_and_keeps_people() {
        let text = "feat: x\n\nWhy.\n\n🤖 Generated with [Claude Code](https://claude.com)\n\n\
            Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>\n\
            Co-authored-by: Claude Monet <claude@example.com>\n\
            Co-authored-by: Copilot <198982749+Copilot@users.noreply.github.com>\n";
        let out = strip_ai(text);
        assert!(out.contains("Claude Monet") && out.contains("Why."));
        assert!(
            !out.contains("anthropic") && !out.contains("Generated") && !out.contains("Copilot")
        );
        assert_eq!(
            strip_ai("feat: a\n\nGenerated by the build\n"),
            "feat: a\n\nGenerated by the build\n"
        );
    }

    #[test]
    fn keeps_prose_that_mentions_tools() {
        for line in [
            "created with Claude Code defaults, so setup must merge it.",
            "generated by opencode are ignored by the scanner.",
            "Generated with Cursor in mind",
            "created with cursor (keyset) pagination, so the",
            "made with codex] and more",
        ] {
            let text = format!("fix: x\n\n{line}\n");
            assert_eq!(strip_ai(&text), text);
        }
    }

    #[test]
    fn strips_other_tools() {
        for line in [
            "🤖 Generated with Claude",
            "Generated with [Codex](https://openai.com/codex)",
            "💘 Generated with Crush",
            "Generated by Claude Opus 5.6",
            "Made-with: Cursor",
            "Co-authored-by: claude[bot] <209825114+claude[bot]@users.noreply.github.com>",
            "Co-authored-by: aider (gpt-x) <aider@aider.chat>",
            "Co-authored-by: gemini-code-assist[bot] <1+gemini-code-assist[bot]@users.noreply.github.com>",
        ] {
            assert_eq!(strip_ai(&format!("fix: x\n\n{line}\n")), "fix: x\n", "{line}");
        }
    }
}
