//! The decisions a repo already wrote down for gitleaks. What needs a regular expression engine
//! is not guessed: it is listed in `unread`, and gitleaks itself can run for it.

use super::secret::Secret;
use crate::{git::at, Repo};
use std::{collections::HashSet, fs, process::Command};
use toml::{Table, Value};

/// The files that gitleaks reads at the top of a repo.
pub(super) const FILES: [&str; 2] = [".gitleaks.toml", ".gitleaksignore"];

#[derive(Default)]
pub(super) struct Gitleaks {
    config: Option<String>,
    ignore: Option<String>,
    paths: Vec<Pattern>,
    commits: HashSet<String>,
    words: Vec<String>,
    off: Vec<String>,
    /// `[commit:]path:line`, and the rule that found it.
    ignored: Vec<(String, String)>,
    /// Rules of the repo's own, which need gitleaks.
    pub rules: Vec<String>,
    /// Allow list entries that only gitleaks can apply.
    pub unread: Vec<String>,
}

/// `None` in a repo that has neither file. Like `cz-rs.toml`, they count once they are committed.
pub(super) fn load(repo: &Repo) -> Result<Option<Gitleaks>, String> {
    let list = [
        &["ls-tree", "--full-tree", "--name-only", "HEAD"],
        &FILES[..],
    ]
    .concat();
    let names = repo.output(&list);
    let read = |name: &str| match &names {
        Ok(names) if names.lines().any(|n| n == name) => {
            repo.output(&["show", &format!("HEAD:{name}")]).map(Some)
        }
        Ok(_) => Ok(None),
        Err(_) => Ok(fs::read_to_string(repo.root()?.join(name)).ok()),
    };
    let [config, ignore] = FILES.map(read);
    let (config, ignore) = (config?, ignore?);
    if config.is_none() && ignore.is_none() {
        return Ok(None);
    }
    let mut found = Gitleaks::default();
    for line in ignore.iter().flat_map(|t| t.lines()).map(str::trim) {
        let parts: Vec<_> = line.split(':').collect();
        match parts[..] {
            _ if line.starts_with('#') => {}
            [path, rule, line] => {
                let place = format!("{}:{line}", path.replace('\\', "/"));
                found.ignored.push((place, rule.into()));
            }
            [commit, path, rule, line] => {
                let place = format!("{commit}:{}:{line}", path.replace('\\', "/"));
                found.ignored.push((place, rule.into()));
            }
            _ => {}
        }
    }
    if let Some(text) = &config {
        let table = text.parse::<Table>();
        let table = table.map_err(|e| format!(".gitleaks.toml: {}", e.message()))?;
        found.read(&table);
    }
    (found.config, found.ignore) = (config, ignore);
    Ok(Some(found))
}

/// gitleaks does not look at upper and lower case in names.
fn get<'a>(table: &'a Table, name: &str) -> Option<&'a Value> {
    let mut entries = table.iter();
    entries.find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value))
}

fn texts(table: &Table, name: &str) -> Vec<String> {
    let list = get(table, name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    list.filter_map(Value::as_str).map(String::from).collect()
}

/// One table, or a list of tables.
fn tables<'a>(table: &'a Table, name: &str) -> Vec<&'a Table> {
    match get(table, name) {
        Some(Value::Table(one)) => vec![one],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_table).collect(),
        _ => Vec::new(),
    }
}

fn lists(table: &Table) -> Vec<&Table> {
    [tables(table, "allowlist"), tables(table, "allowlists")].concat()
}

impl Gitleaks {
    fn read(&mut self, table: &Table) {
        if let Some(extend) = get(table, "extend").and_then(Value::as_table) {
            self.off = texts(extend, "disabledRules");
            for name in ["path", "url"] {
                let other = get(extend, name).and_then(Value::as_str);
                let other = other.filter(|o| !o.is_empty());
                self.unread.extend(other.map(|o| format!("extend {o}")));
            }
        }
        for rule in tables(table, "rules") {
            let id = get(rule, "id").and_then(Value::as_str).unwrap_or("?");
            if get(rule, "regex").is_some() || get(rule, "path").is_some() {
                self.rules.push(id.into());
            } else if !lists(rule).is_empty() {
                self.unread.push(format!("the allowlist of rule {id}"));
            }
        }
        for list in lists(table) {
            let (paths, commits) = (texts(list, "paths"), texts(list, "commits"));
            let (words, regexes) = (texts(list, "stopwords"), texts(list, "regexes"));
            let parts = [&paths, &commits, &words, &regexes];
            let parts = parts.iter().filter(|p| !p.is_empty()).count();
            let all = get(list, "condition").and_then(Value::as_str);
            let all = all.is_some_and(|c| c.eq_ignore_ascii_case("and") || c == "&&");
            if !texts(list, "targetRules").is_empty() || (all && parts > 1) {
                self.unread
                    .push("an allowlist with targetRules or condition".into());
                continue;
            }
            for path in paths {
                match Pattern::parse(&path) {
                    Some(pattern) => self.paths.push(pattern),
                    None => self.unread.push(format!("path '{path}'")),
                }
            }
            self.commits
                .extend(commits.iter().map(|c| c.to_lowercase()));
            let words = words.iter().filter(|w| !w.is_empty());
            self.words.extend(words.map(|w| w.to_lowercase()));
            self.unread
                .extend(regexes.iter().map(|r| format!("regex '{r}'")));
        }
    }

    /// Leaves only the rules, for a user who does not let a repo accept anything.
    pub fn accept_nothing(&mut self) {
        self.paths.clear();
        self.commits.clear();
        self.words.clear();
        self.off.clear();
        self.ignored.clear();
    }

    pub fn allows_path(&self, path: &str) -> bool {
        self.paths.iter().any(|p| p.fits(path))
    }

    /// `place` is `path:line`.
    pub fn accepts(&self, secret: &Secret, commit: Option<&str>, place: &str) -> bool {
        let value = secret.value.to_lowercase();
        let ignored = |(at, rule): &(String, String)| {
            let same = at == place || commit.is_some_and(|c| *at == format!("{c}:{place}"));
            // The same line can hold another secret by now. The two tools do not always choose
            // the same name, so only two known formats that differ count as another one.
            let generic = |r: &str| r == "generic-api-key" || !super::secret::is_rule(r);
            same && (rule == secret.rule || generic(rule) || generic(secret.rule))
        };
        commit.is_some_and(|c| self.commits.contains(c))
            || self.off.iter().any(|r| r == secret.rule)
            || self.words.iter().any(|w| value.contains(w))
            || self.ignored.iter().any(ignored)
    }
}

/// What `run` reads: `path`, line, rule, commit.
pub(super) type Hit = (String, usize, String, Option<String>);

/// Runs gitleaks with the committed files. `None` when it is not installed.
pub(super) fn run(repo: &Repo, own: &Gitleaks, args: &[&str]) -> Result<Option<Vec<Hit>>, String> {
    let default = "[extend]\nuseDefault = true\n";
    let files = [
        (
            "CZ_GITLEAKS_CONFIG",
            own.config.as_deref().unwrap_or(default),
        ),
        (
            "CZ_GITLEAKS_IGNORE",
            own.ignore.as_deref().unwrap_or_default(),
        ),
    ];
    let mut paths = Vec::new();
    for (name, text) in files {
        let path = repo.git_path(&format!("{name}.{}", std::process::id()))?;
        fs::write(&path, text).map_err(|e| at(&path, e))?;
        paths.push(path);
    }
    let out = Command::new("gitleaks")
        .args(args)
        .args(["--no-banner", "--redact", "--exit-code=0"])
        .args([
            "--report-format=json",
            "--report-path=-",
            "--log-level=error",
        ])
        .arg("--config")
        .arg(&paths[0])
        .arg("--gitleaks-ignore-path")
        .arg(&paths[1])
        .current_dir(repo.root()?)
        .output();
    for path in paths {
        let _ = fs::remove_file(path);
    }
    let out = match out {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        out => out.map_err(|e| format!("cannot run gitleaks: {e}"))?,
    };
    let found = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout);
    let (true, Ok(found)) = (out.status.success(), found) else {
        let why = String::from_utf8_lossy(&out.stderr);
        let why = why.lines().next().unwrap_or("it printed no report");
        return Err(format!("gitleaks failed: {why}"));
    };
    let hit = |f: &serde_json::Value| {
        let text = |key: &str| f[key].as_str().unwrap_or_default().to_string();
        let line = f["StartLine"].as_u64().unwrap_or_default() as usize;
        let commit = Some(text("Commit")).filter(|c| !c.is_empty());
        (text("File"), line, text("RuleID"), commit)
    };
    Ok(Some(found.iter().map(hit).collect()))
}

/// The regular expressions that say no more than "starts with", "ends with" or "contains".
struct Pattern {
    /// `None` stands for any character.
    text: Vec<Option<char>>,
    start: Start,
    end: bool,
}

#[derive(PartialEq)]
enum Start {
    Anywhere,
    Beginning,
    /// At the beginning, or after a `/`.
    Name,
}

impl Pattern {
    /// `None` for an expression that says more.
    fn parse(regex: &str) -> Option<Self> {
        let (mut start, mut rest) = (Start::Anywhere, regex);
        for (sign, kind) in [
            ("(^|/)", Start::Name),
            ("(?:^|/)", Start::Name),
            ("^", Start::Beginning),
        ] {
            if let Some(after) = regex.strip_prefix(sign) {
                (start, rest) = (kind, after);
                break;
            }
        }
        for any in ["(.*?)", "(.*)", ".*?", ".*"] {
            if let Some(after) = rest.strip_prefix(any) {
                (start, rest) = (Start::Anywhere, after);
                break;
            }
        }
        let escaped = |text: &str| text.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1;
        let ending = |sign: &str| rest.strip_suffix(sign).filter(|t| !escaped(t));
        let any = [".*$", "(.*)$", ".*", "(.*)"]
            .iter()
            .find_map(|s| ending(s));
        let end = any.is_none().then(|| ending("$")).flatten();
        let (rest, end) = (any.or(end).unwrap_or(rest), end.is_some());
        let mut text = Vec::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            text.push(match c {
                '.' => None,
                '\\' => Some(chars.next().filter(|c| !c.is_alphanumeric())?),
                c if "^$*+?()[]{}|".contains(c) => return None,
                c => Some(c),
            });
        }
        Some(Self { text, start, end })
    }

    fn fits(&self, path: &str) -> bool {
        let path: Vec<char> = path.chars().collect();
        let Some(last) = path.len().checked_sub(self.text.len()) else {
            return false;
        };
        (0..=last).any(|at| {
            let starts = match self.start {
                Start::Anywhere => true,
                Start::Beginning => at == 0,
                Start::Name => at == 0 || path[at - 1] == '/',
            };
            let same = |(c, want): (&char, &Option<char>)| want.is_none_or(|w| w == *c);
            starts && (!self.end || at == last) && path[at..].iter().zip(&self.text).all(same)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l7_applies_a_path_only_when_it_means_the_same() {
        for (regex, path, fits) in [
            (r"gitleaks\.toml", "a/gitleaks.toml", true),
            ("gitleaks.toml", "a/gitleaks-toml", true),
            (r"^docs/", "docs/a.md", true),
            (r"^docs/", "x/docs/a.md", false),
            (r"^docs/.*$", "docs/a.md", true),
            (r"(^|/)testdata/", "testdata/a", true),
            (r"(?:^|/)testdata/", "x/testdata/a", true),
            (r"(^|/)testdata/", "mytestdata/a", false),
            (r"(.*?)_test\.go$", "a/b_test.go", true),
            (r"(.*?)_test\.go$", "a/b_test.go.txt", false),
            (r"^a\.b$", "a.b", true),
            (r"^a\.b$", "a.bc", false),
            (r"price\$", "price$", true),
        ] {
            let pattern = Pattern::parse(regex).unwrap_or_else(|| panic!("{regex}"));
            assert_eq!(pattern.fits(path), fits, "{regex} {path}");
        }
        for regex in [
            r"(a|b)$", "a+", r"\d", "[ab]", "a?", "(?i)a", r"a\.*", "a|b", "x{2}",
        ] {
            assert!(Pattern::parse(regex).is_none(), "{regex}");
        }
    }
}
