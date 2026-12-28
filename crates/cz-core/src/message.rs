use crate::config::{Config, Level};
use crate::metrics::Rule;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub subject: String,
    /// Everything after the header, footers included.
    pub body: String,
    /// Worded by git, or written for a merge: it has no type and no rule applies.
    pub plain: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub rule: Rule,
    pub text: String,
}

/// A broken rule, with the `cz-rs commit` option that corrects it.
pub(crate) struct Flaw {
    pub finding: Finding,
    pub fix: String,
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
            plain: false,
        })
    }

    /// Takes any text as it is, first line and rest.
    pub(crate) fn plain(text: &str) -> Self {
        let (header, body) = text.trim().split_once('\n').unwrap_or((text.trim(), ""));
        Self {
            subject: header.trim().into(),
            body: body.trim().into(),
            plain: true,
            ..Self::default()
        }
    }

    /// Reads a whole message. One without a type comes back as the same words with a type.
    pub(crate) fn read(text: &str, config: &Config) -> Result<Self, Vec<Flaw>> {
        if is_generated(text) {
            return Ok(Self::plain(text));
        }
        Self::parse(text).map_err(|_| {
            let mut better = Self {
                plain: false,
                ..Self::plain(text)
            };
            let shape = "header is not `type(scope): subject`";
            let known = config.type_names();
            better.kind = guess(&better.subject, config).unwrap_or_default();
            let (advice, fix) = if better.kind.is_empty() || better.subject.is_empty() {
                (format!("Use one of: {known}"), "--type <type>".into())
            } else {
                let header = better.header();
                let advice = format!("Try: {header} (the type is a guess, use one of: {known})");
                (advice, format!("--type {}", better.kind))
            };
            let mut flaws = vec![Flaw {
                finding: Finding {
                    level: Level::Block,
                    rule: Rule::MessageForm,
                    text: format!("{shape}. {advice}"),
                },
                fix,
            }];
            if config.types.contains_key(&better.kind) {
                flaws.extend(better.flaws(config));
            }
            flaws
        })
    }

    /// The command that commits this message with its flaws corrected, within the budget of a
    /// refusal.
    pub(crate) fn corrected(&self, flaws: &[Flaw]) -> String {
        let blocking = flaws.iter().filter(|f| f.finding.level == Level::Block);
        let mut options: Vec<&str> = Vec::new();
        for fix in blocking.map(|f| f.fix.as_str()) {
            let name = fix.split(' ').next().unwrap_or_default();
            if !options.iter().any(|o| o.starts_with(name)) {
                options.push(fix);
            }
        }
        let fixed = |name: &str| options.iter().any(|o| o.contains(name));
        let mut line = String::from("cz-rs commit");
        if !fixed("--type") {
            line += &format!(" --type {}", self.kind);
        }
        if let Some(scope) = self.scope.as_ref().filter(|_| !fixed("--scope")) {
            line += &format!(" --scope {scope}");
        }
        for option in &options {
            line += &format!(" {option}");
        }
        if !fixed("--subject") {
            let plain = !self.subject.contains(['"', '$', '`', '\\', '!']);
            let subject = match plain && line.len() + self.subject.len() <= 100 {
                true => self.subject.as_str(),
                false => "<same subject>",
            };
            line += &format!(" --subject \"{subject}\"");
        }
        if self.breaking {
            line += " --breaking \"<what>\"";
        } else if !self.body.is_empty() {
            line += " --body \"<why>\"";
        }
        line
    }

    /// Whether this text has neither a type nor the wording of git, whatever the rules are.
    /// Then it is the command that commits the same words, with the type left open.
    pub(crate) fn without_type(text: &str) -> Option<String> {
        if is_generated(text) || Self::parse(text).is_ok() {
            return None;
        }
        let words = Self {
            kind: "<type>".into(),
            plain: false,
            ..Self::plain(text)
        };
        let mut flaws = Vec::new();
        if words.subject.chars().count() > 60 || is_vague(&words.subject) {
            flaws.push(Flaw {
                finding: Finding {
                    level: Level::Block,
                    rule: Rule::VagueSubject,
                    text: String::new(),
                },
                fix: "--subject \"<what changed>\"".into(),
            });
        }
        Some(words.corrected(&flaws))
    }

    /// The same message with a type that exists. An unknown one is often a scope: `ui: ...`.
    fn with_known_type(&self, config: &Config) -> Option<Self> {
        const NAMES: &[(&str, &str)] = &[
            ("feature", "feat"),
            ("bug", "fix"),
            ("bugfix", "fix"),
            ("hotfix", "fix"),
            ("doc", "docs"),
            ("tests", "test"),
        ];
        let kind = self.kind.to_lowercase();
        let known = NAMES.iter().find(|(other, _)| *other == kind);
        let known = known.map_or(kind.as_str(), |(_, name)| name);
        if config.types.contains_key(known) {
            return Some(Self {
                kind: known.into(),
                ..self.clone()
            });
        }
        let allowed = config.scopes.is_empty() || config.scopes.contains(&self.kind);
        if self.scope.is_some() || !allowed || is_vague(&self.kind) {
            return None;
        }
        let kind = match kind.as_str() {
            "release" | "version" => Some("chore".into()),
            "deps" => Some("build".into()),
            _ => guess(&self.subject, config),
        };
        Some(Self {
            kind: kind.filter(|k| config.types.contains_key(k))?,
            scope: Some(self.kind.clone()),
            ..self.clone()
        })
    }

    pub fn header(&self) -> String {
        if self.plain {
            return self.subject.clone();
        }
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
        let flaws = self.flaws(config);
        flaws.into_iter().map(|flaw| flaw.finding).collect()
    }

    pub(crate) fn flaws(&self, config: &Config) -> Vec<Flaw> {
        let mut found = Vec::new();
        if self.plain {
            return found;
        }
        let mut add = |level: Level, rule: Rule, text: String, fix: String| {
            let level = config.effective(level);
            if level != Level::Off {
                let finding = Finding { level, rule, text };
                found.push(Flaw { finding, fix });
            }
        };
        let rules = &config.rules;
        let say_what = || "--subject \"<what changed>\"".to_string();
        if self.subject.is_empty() {
            add(
                Level::Block,
                Rule::EmptySubject,
                "subject is empty".into(),
                say_what(),
            );
        } else if is_vague(&self.subject) {
            add(
                rules.vague_subject,
                Rule::VagueSubject,
                format!("subject {:?} does not say what changed", self.subject),
                say_what(),
            );
        }
        let mut header = self.header();
        if !config.types.contains_key(&self.kind) {
            let known = config.type_names();
            let better = self.with_known_type(config);
            let (advice, fix) = match &better {
                Some(better) => {
                    if config.effective(rules.unknown_type) == Level::Block {
                        header = better.header();
                    }
                    let scope = better.scope.as_ref().filter(|_| self.scope.is_none());
                    let scope = scope.map(|s| format!(" --scope {s}")).unwrap_or_default();
                    (
                        format!(
                            ". Try: {} (the type is a guess, use one of: {known})",
                            better.header()
                        ),
                        format!("--type {}{scope}", better.kind),
                    )
                }
                None => (format!(", use one of: {known}"), "--type <type>".into()),
            };
            let text = format!("unknown type {:?}{advice}", self.kind);
            add(rules.unknown_type, Rule::UnknownType, text, fix);
        }
        if let Some(scope) = &self.scope {
            if !config.scopes.is_empty() && !config.scopes.contains(scope) {
                add(
                    rules.unknown_scope,
                    Rule::UnknownScope,
                    format!(
                        "unknown scope {scope:?}, use one of: {}",
                        config.scopes.join(" ")
                    ),
                    "--scope <scope>".into(),
                );
            }
        }
        let length = header.chars().count();
        if length > config.max_header {
            let over = length - config.max_header;
            let mut part: String = header.chars().skip(config.max_header).take(80).collect();
            if over > 80 {
                part.push_str("...");
            }
            let prefix = length - self.subject.chars().count();
            add(
                rules.header_length,
                Rule::HeaderLength,
                format!(
                    "header is {length} characters, limit is {}. Cut {over}, the part from here: {part:?}",
                    config.max_header
                ),
                format!(
                    "--subject \"<at most {} characters>\"",
                    config.max_header.saturating_sub(prefix)
                ),
            );
        }
        if self.subject.ends_with('.') {
            add(
                rules.trailing_period,
                Rule::TrailingPeriod,
                "subject ends with a period".into(),
                say_what(),
            );
        }
        found
    }
}

/// Whether git worded this text. A revert or merge described in other words needs a type.
fn is_generated(text: &str) -> bool {
    const STARTS: &[&str] = &[
        "Squashed commit of the following:",
        "fixup! ",
        "squash! ",
        "amend! ",
        "Revert \"",
        "Reapply \"",
    ];
    const MERGED: &[&str] = &[
        "branch",
        "branches",
        "commit",
        "commits",
        "tag",
        "tags",
        "remote-tracking",
        "pull",
    ];
    let header = text.trim_start().lines().next().unwrap_or_default();
    let merge = header.strip_prefix("Merge ").is_some_and(|rest| {
        let what = rest.split(' ').next().unwrap_or_default();
        MERGED.contains(&what) || rest.contains(" into ")
    });
    merge || STARTS.iter().any(|s| header.starts_with(s))
}

/// The likely type of a change, from its first word. Only a proposal: the reader decides.
fn guess(subject: &str, config: &Config) -> Option<String> {
    const NEW: &[&str] = &[
        "add",
        "added",
        "adds",
        "allow",
        "create",
        "implement",
        "introduce",
        "show",
        "support",
    ];
    let first = subject.split_whitespace().next()?.to_lowercase();
    let kind = match NEW.contains(&first.as_str()) {
        true => "feat",
        false => "fix",
    };
    config.types.contains_key(kind).then(|| kind.into())
}

/// Breaks prose over 100 characters at 72. Lines with a layout of their own stay as they are, and
/// so do lines up to 100, because someone wrapped those already.
pub(crate) fn wrap(body: &str) -> String {
    const LONG: usize = 100;
    let last = body.trim_end().rfind("\n\n").map_or(0, |at| at + 2);
    let mut fence: Option<&str> = None;
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    for line in body.split('\n') {
        if at > 0 {
            out.push('\n');
        }
        let mark = ["```", "~~~"].into_iter().find(|m| {
            let start = line.trim_start();
            start.starts_with(m)
        });
        let in_code = fence.is_some() || mark.is_some();
        match (fence, mark) {
            (None, Some(_)) => fence = mark,
            (Some(open), Some(m)) if open == m => fence = None,
            _ => {}
        }
        let is_prose = !in_code && !has_layout(line) && !(at >= last && is_trailer(line));
        if is_prose && line.chars().count() > LONG {
            wrap_line(line, &mut out);
        } else {
            out.push_str(line);
        }
        at += line.len() + 1;
    }
    out
}

/// Code, lists, tables, quotes, headings and link targets.
fn has_layout(line: &str) -> bool {
    line.starts_with(|c: char| c.is_whitespace() || "-*+>|#<=".contains(c))
        || line.contains(" | ")
        || is_number(line.split(' ').next().unwrap_or_default())
        || (line.starts_with('[') && line.contains("]: "))
}

/// The start of a numbered list item: `1.` or `1)`.
fn is_number(word: &str) -> bool {
    let digits = word.strip_suffix(['.', ')']).unwrap_or_default();
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

fn is_trailer(line: &str) -> bool {
    let key = line.split([':', ' ']).next().unwrap_or_default();
    let rest = &line[key.len()..];
    let is_key = key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    line.starts_with("BREAKING CHANGE")
        || (is_key && !key.is_empty() && (rest.starts_with(": ") || rest.starts_with(" #")))
}

fn wrap_line(line: &str, out: &mut String) {
    const WIDTH: usize = 72;
    // A new line must not turn a word into a list, a comment, a trailer or a closing keyword.
    let may_start = |word: &str, next: Option<&&str>| {
        word.starts_with(|c: char| c.is_alphanumeric() || "\"'(`".contains(c))
            && !word.ends_with(':')
            && !is_number(word)
            && word != "BREAKING"
            && !next.is_some_and(|n| n.starts_with('#'))
    };
    let mut words = line.split(' ').peekable();
    let mut units: Vec<String> = Vec::new();
    let mut in_code = false;
    while let Some(word) = words.next() {
        match units.last_mut() {
            Some(unit) if in_code || !may_start(word, words.peek()) => {
                unit.push(' ');
                unit.push_str(word);
            }
            _ => units.push(word.into()),
        }
        in_code ^= word.matches('`').count() % 2 == 1;
    }
    let mut width = 0;
    for unit in units {
        let length = unit.chars().count();
        if width > 0 {
            let fits = width + 1 + length <= WIDTH;
            out.push(if fits { ' ' } else { '\n' });
            width = if fits { width + 1 } else { 0 };
        }
        out.push_str(&unit);
        width += length;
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

    fn refused(text: &str, config: &str) -> (String, String) {
        let config = from_layers(&[("test".into(), config.into())]).unwrap();
        let flaws = match Message::read(text, &config) {
            Ok(message) => message.flaws(&config),
            Err(flaws) => flaws,
        };
        let texts: Vec<_> = flaws.iter().map(|f| f.finding.text.as_str()).collect();
        let fixes: Vec<_> = flaws.iter().map(|f| f.fix.as_str()).collect();
        (texts.join("\n"), fixes.join(" "))
    }

    #[test]
    fn a_long_header_shows_the_part_to_cut() {
        let text = format!("fix(api): {} tail", "a".repeat(62));
        let (text, fix) = refused(&text, "");
        assert!(text.ends_with("limit is 72. Cut 5, the part from here: \" tail\""));
        assert_eq!(fix, "--subject \"<at most 62 characters>\"");
        assert!(refused(&format!("fix: {}", "é".repeat(67)), "")
            .0
            .is_empty());
        let (text, _) = refused(&format!("fix: {}", "a".repeat(9_000)), "");
        assert!(text.len() < 200 && text.contains("Cut 8933"), "{text}");
    }

    #[test]
    fn an_unknown_type_comes_back_corrected() {
        for (text, config, header, fix) in [
            (
                "ui: align it",
                "",
                "fix(ui): align it",
                "--type fix --scope ui",
            ),
            (
                "ui!: add tabs",
                "",
                "feat(ui)!: add tabs",
                "--type feat --scope ui",
            ),
            ("feature(ui): add x", "", "feat(ui): add x", "--type feat"),
            ("Fix: align it", "", "fix: align it", "--type fix"),
            (
                "release: v1.2.0",
                "",
                "chore(release): v1.2.0",
                "--type chore --scope release",
            ),
            (
                "deps: bump clap",
                "",
                "build(deps): bump clap",
                "--type build --scope deps",
            ),
            (
                "ui: align it",
                "scopes = ['api', 'ui']",
                "fix(ui): align it",
                "--type fix --scope ui",
            ),
        ] {
            let (why, option) = refused(text, config);
            assert!(
                why.contains(&format!("Try: {header} (the type is a guess")),
                "{why}"
            );
            assert_eq!(option, fix, "{text}");
        }
        // Nothing to guess from, or the guess would be refused too.
        for (text, config) in [
            ("wip: align it", ""),
            ("ui(button): align it", ""),
            ("ui: align it", "scopes = ['api']"),
            ("ui: align it", "[types]\nops = 'Operations'"),
        ] {
            let (why, option) = refused(text, config);
            assert!(
                !why.contains("Try") && why.contains("use one of: "),
                "{why}"
            );
            assert_eq!(option, "--type <type>", "{text}");
        }
        // The length is that of the corrected header.
        let (why, option) = refused(&format!("ui: {}", "a".repeat(65)), "");
        assert!(why.contains("Cut 2,"), "{why}");
        assert_eq!(
            option,
            "--type fix --scope ui --subject \"<at most 63 characters>\""
        );
    }

    #[test]
    fn a_message_without_a_type_comes_back_with_one() {
        let (why, fix) = refused("Add the login page\n\nWhy.", "");
        assert!(
            why.starts_with(
                "header is not `type(scope): subject`. Try: feat: Add the login page ("
            ),
            "{why}"
        );
        assert_eq!(fix, "--type feat");
        assert!(refused("fixed stuff", "")
            .0
            .contains("does not say what changed"));
        assert!(!refused("", "").0.contains("Try"));
        assert!(!refused("x y", "[types]\nops = 'Operations'")
            .0
            .contains("Try"));
    }

    #[test]
    fn only_the_wording_of_git_needs_no_type() {
        for text in [
            "Merge branch 'a' into b",
            "Merge remote-tracking branch 'origin/main'",
            "Merge pull request #3 from a/b",
            "Merge main into feat/x",
            "Revert \"feat: add x\"\n\nThis reverts commit 1.",
            "Reapply \"feat: add x\"",
            "fixup! feat: add x",
            "squash! feat: add x",
        ] {
            assert!(refused(text, "").0.is_empty(), "{text}");
        }
        for text in [
            "Merge the two parsers",
            "Revert the login change",
            "fixup the parser",
        ] {
            assert!(refused(text, "").0.contains("is not `type"), "{text}");
        }
    }

    #[test]
    fn wraps_long_prose_and_changes_only_line_breaks() {
        let prose = format!(
            "{} see `cargo test --all` in #12 now",
            "word ".repeat(30).trim()
        );
        let wrapped = wrap(&prose);
        assert!(
            wrapped.lines().all(|l| l.chars().count() <= 72),
            "{wrapped}"
        );
        assert!(wrapped.lines().count() > 2);
        assert_eq!(wrapped.replace('\n', " "), prose);
        assert_eq!(wrap(&wrapped), wrapped);
    }

    #[test]
    fn a_wrapped_line_never_changes_its_meaning() {
        let filler = "a".repeat(66);
        for next in [
            "#12 is it",
            "- not a list",
            "1. not a list",
            "Note: not a trailer",
            "BREAKING CHANGE: no",
            "Closes #12 later",
            "> no quote",
        ] {
            let text = format!("{filler} b {next} {}", "c ".repeat(30).trim_end());
            let start = next.split(' ').next().unwrap();
            let wrapped = wrap(&text);
            assert!(wrapped.contains('\n'), "{wrapped}");
            assert!(!wrapped.lines().any(|l| l.starts_with(start)), "{wrapped}");
        }
        let code = format!("{filler} run `cargo test --workspace --locked` {filler}");
        assert!(wrap(&code).contains("`cargo test --workspace --locked`"));
    }

    #[test]
    fn leaves_everything_with_its_own_layout() {
        let long = "word ".repeat(40);
        let long = long.trim();
        let url = format!("https://example.com/{}", "a/".repeat(80));
        for text in [
            format!("```\n{long}\n```\n\nx"),
            format!("~~~\n```\n{long}\n~~~"),
            format!("    {long}"),
            format!("- {long}\n  {long}"),
            format!("12. {long}"),
            format!("| {long} | b |"),
            format!("{long} | b"),
            format!("> {long}"),
            format!("[1]: {long}"),
            format!("Why.\n\nReviewed-by: {long}\nBREAKING CHANGE: {long}\nCloses #12 {long}"),
            url.clone(),
            "a ".repeat(50).trim().to_string(),
        ] {
            assert_eq!(wrap(&text), text);
        }
        let mixed = wrap(&format!("```\n{long}\n```\n{long} {url}"));
        assert!(mixed.contains(&format!("```\n{long}\n```\nword")));
        assert!(mixed.lines().any(|l| l == url), "{mixed}");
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
