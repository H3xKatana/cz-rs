//! Looks for secrets, personal data and files that should not be committed.
//! Findings name the place and the kind, never the value.

use crate::{guard::has_short, message::is_agent_email, Config, Finding, Repo};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read},
    path::Path,
};

/// Longer lines are minified or generated; only their start is read.
const MAX_LINE: u64 = 64 * 1024;
const MAX_FINDINGS: usize = 20;
const MAX_FILE: u64 = 5 * 1024 * 1024;

/// Scans what `git commit` with these options adds: the index, or with `--all` or paths what
/// is in the working tree.
pub fn changes(repo: &Repo, config: &Config, git_args: &[String]) -> Result<Vec<Finding>, String> {
    let split = git_args.iter().position(|a| a == "--");
    let (options, after) = git_args.split_at(split.unwrap_or(git_args.len()));
    let mut only: Vec<&str> = after.iter().skip(1).map(String::as_str).collect();
    if options.iter().any(|a| !a.starts_with('-')) {
        let prefix = repo.output(&["rev-parse", "--show-prefix"])?;
        let dir = repo.root()?.join(prefix);
        let exists = |a: &&String| !a.starts_with('-') && dir.join(a).symlink_metadata().is_ok();
        only.extend(options.iter().filter(exists).map(String::as_str));
    }
    let has = |long: &str, short| {
        options.iter().any(|a| a == long) || has_short("commit", options, short)
    };
    let include = has("--include", 'i');
    if include {
        only.clear();
    }
    let all = include || has("--all", 'a') || !only.is_empty();
    let base = match all.then(|| repo.has_ref("HEAD")) {
        None => "--cached".to_string(),
        Some(true) => "HEAD".to_string(),
        // The empty tree, which git knows in every repo.
        Some(false) => repo.output(&["hash-object", "-t", "tree", "--stdin"])?,
    };
    let against = [&[base.as_str(), "--"][..], &only].concat();
    let list = [
        "diff",
        "--name-only",
        "-z",
        "--no-relative",
        "--diff-filter=ACMRT",
    ];
    let names = repo.output(&[&list[..], &against].concat())?;
    let paths: Vec<&str> = names.split('\0').filter(|p| !p.is_empty()).collect();
    if paths.contains(&"cz.toml") {
        // Once committed, a file with a mistake would stop every later commit.
        let text = match all {
            true => fs::read_to_string(repo.root()?.join("cz.toml")).map_err(|e| e.to_string())?,
            false => repo.output(&["show", ":cz.toml"])?,
        };
        crate::config::from_layers(&[("cz.toml".into(), text)])?;
    }
    let mut report = Report::new(repo, config);
    if repo.has_ref("MERGE_HEAD") {
        // What the other side already committed is not new.
        let theirs: &[&str] = match all {
            true => &["MERGE_HEAD", "--"],
            false => &["--cached", "MERGE_HEAD", "--"],
        };
        let names = repo.output(&[&list[..], theirs].concat())?;
        report.new_here = Some(names.split('\0').map(String::from).collect());
    }
    report.files(&paths, all)?;
    let diff = [
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ][..],
        &["-U0", "--no-prefix", "--no-relative"],
        &["--diff-filter=ACMRT"],
        &against,
    ];
    report.lines(&diff.concat())?;
    Ok(report.done())
}

/// Scans text that is about to be published. `place` names it in the findings.
pub fn text(repo: &Repo, config: &Config, place: &str, text: &str) -> Vec<Finding> {
    let mut report = Report::new(repo, config);
    for (number, line) in text.lines().enumerate() {
        report.line(place, number + 1, line);
    }
    report.done()
}

/// Scans everything that commits not yet on any remote add.
pub fn unpushed(repo: &Repo, config: &Config) -> Result<Vec<Finding>, String> {
    unpushed_from(repo, config, "HEAD")
}

/// `unpushed`, for the commits that lead to `tip`.
pub fn unpushed_from(repo: &Repo, config: &Config, tip: &str) -> Result<Vec<Finding>, String> {
    let mut report = Report::new(repo, config);
    if repo.has_ref(tip) {
        let log = [
            "-c",
            "core.quotePath=false",
            "-c",
            "log.showRoot=true",
            "log",
            "--no-relative",
            "-p",
            "--format=",
            "--no-color",
            "--no-ext-diff",
        ];
        let range = [
            "--no-textconv",
            "-U0",
            "--no-prefix",
            "--diff-filter=ACMRT",
            tip,
            "--not",
            "--remotes",
        ];
        report.lines(&[&log[..], &range].concat())?;
        let names = [
            "-c",
            "log.showRoot=true",
            "log",
            "--no-relative",
            "--format=",
            "--name-only",
            "-z",
            "--diff-filter=ACMRT",
            tip,
            "--not",
            "--remotes",
        ];
        let names = repo.output(&names)?;
        let paths = names.split(['\0', '\n']).filter(|p| !p.is_empty());
        for path in paths {
            report.file(path);
        }
    }
    Ok(report.done())
}

/// Untracked files that `.gitignore` should cover, as lines to add to it.
pub fn missing_ignores(repo: &Repo) -> Result<Vec<String>, String> {
    // Streamed, because a forgotten node_modules can hold a million names.
    let list = ["ls-files", "--others", "--exclude-standard", "-z"];
    let mut child = Repo::at(repo.root()?).stream(&list)?;
    let names = BufReader::new(child.stdout.take().expect("stdout is piped"));
    let mut lines = std::collections::BTreeSet::new();
    for name in names.split(0) {
        let name = name.map_err(|e| e.to_string())?;
        lines.extend(ignore_line(&String::from_utf8_lossy(&name)));
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err("git could not list the new files".into());
    }
    Ok(lines.into_iter().collect())
}

struct Report<'a> {
    repo: &'a Repo,
    config: &'a Config,
    own_email: String,
    found: BTreeMap<(String, &'static str), Finding>,
    /// Findings beyond the limit: those that block, then the rest.
    more: [usize; 2],
    /// While merging, the files that differ from the other side.
    new_here: Option<HashSet<String>>,
}

impl<'a> Report<'a> {
    fn new(repo: &'a Repo, config: &'a Config) -> Self {
        let own_email = repo.setting("user.email").unwrap_or_default();
        Self {
            repo,
            config,
            own_email: own_email.to_lowercase(),
            found: BTreeMap::new(),
            more: [0; 2],
            new_here: None,
        }
    }

    fn allowed(&self, path: &str) -> bool {
        // A quoted path comes from the diff and is not in the set, so it is scanned.
        let old = |new: &HashSet<String>| !path.starts_with('"') && !new.contains(path);
        if self.new_here.as_ref().is_some_and(old) {
            return true;
        }
        let allow = &self.config.scan.allow_paths;
        allow
            .iter()
            .any(|a| path == a || (a.ends_with('/') && path.starts_with(a.as_str())))
    }

    fn add(&mut self, place: String, level: crate::Level, what: &'static str) {
        let level = self.config.effective(level);
        if level == crate::Level::Off {
            return;
        }
        // Counted per level, so that many warnings cannot push out what blocks.
        let same = self.found.values().filter(|f| f.level == level).count();
        if same == MAX_FINDINGS && !self.found.contains_key(&(place.clone(), what)) {
            self.more[usize::from(level != crate::Level::Block)] += 1;
            return;
        }
        let text = format!("{place}: {what}");
        self.found.insert((place, what), Finding { level, text });
    }

    fn file(&mut self, path: &str) {
        let rules = &self.config.rules;
        if self.allowed(path) {
        } else if let Some(what) = risky_file(path) {
            self.add(path.into(), rules.risky_file, what);
        } else if let Some((what, _)) = junk_file(path) {
            self.add(path.into(), rules.junk_file, what);
        }
    }

    fn files(&mut self, paths: &[&str], all: bool) -> Result<(), String> {
        let root = self.repo.root()?;
        let checked: Vec<_> = paths.iter().filter(|p| !self.allowed(p)).collect();
        let sizes = if all {
            let size = |p: &&&str| fs::symlink_metadata(root.join(p)).map(|m| m.len()).ok();
            checked.iter().map(size).collect()
        } else {
            let staged: Vec<_> = checked.iter().map(|p| format!(":{p}")).collect();
            self.repo.sizes(&staged)?
        };
        for (path, size) in checked.into_iter().copied().zip(sizes) {
            self.file(path);
            if size.is_some_and(|s| s > MAX_FILE) && !(all && self.in_lfs(&root, path)) {
                self.add(
                    path.into(),
                    self.config.rules.large_file,
                    "larger than 5 MB",
                );
            }
        }
        let mut list = vec!["--literal-pathspecs", "ls-files", "--cached", "--ignored"];
        list.extend(["--exclude-standard", "-z", "--"]);
        // Asks about these files only. Without names git checks the whole repo, which is needed
        // when they do not fit on a command line or are not UTF-8.
        let length: usize = paths.iter().map(|p| p.len() + 1).sum();
        if length < 8_000 && !paths.iter().any(|p| p.contains('\u{fffd}')) {
            list.extend(paths);
        }
        let ignored = Repo::at(root).output(&list)?;
        for path in ignored.split('\0').filter(|p| paths.contains(p)) {
            if !self.allowed(path) {
                self.add(
                    path.into(),
                    self.config.rules.ignored_file,
                    "listed in .gitignore",
                );
            }
        }
        Ok(())
    }

    /// Git LFS commits a short pointer instead of the file.
    fn in_lfs(&self, root: &Path, path: &str) -> bool {
        let filter = Repo::at(root).output(&["check-attr", "filter", "--", path]);
        filter.is_ok_and(|f| f.ends_with(": lfs"))
    }

    fn lines(&mut self, diff: &[&str]) -> Result<(), String> {
        let mut child = self.repo.stream(diff)?;
        let mut input = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let (mut path, mut skip, mut number) = (String::new(), true, 0usize);
        // Counts from the hunk header tell added text from headers that look like it.
        let mut added = 0usize;
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            let read = input.by_ref().take(MAX_LINE).read_until(b'\n', &mut buffer);
            if read.map_err(|e| e.to_string())? == 0 {
                break;
            }
            if buffer.last() != Some(&b'\n') {
                skip_line(&mut input)?;
            }
            let line = String::from_utf8_lossy(&buffer);
            let line = line.trim_end_matches(['\n', '\r']);
            if added > 0 {
                if let Some(text) = line.strip_prefix('+') {
                    if !skip {
                        self.line(&path, number, text);
                    }
                    number += 1;
                    added -= 1;
                } else if !line.starts_with(['-', '\\']) {
                    // Settings and the environment can add context lines despite `-U0`.
                    number += 1;
                    added -= 1;
                }
            } else if let Some(name) = line.strip_prefix("+++ ") {
                let name = name.trim_end_matches('\t');
                path = name.trim_matches('"').into();
                skip = self.allowed(if name.starts_with('"') { name } else { &path });
            } else if let Some((start, count)) = hunk(line) {
                (number, added) = (start, count);
            }
        }
        let _ = child.wait();
        Ok(())
    }

    fn line(&mut self, path: &str, number: usize, text: &str) {
        let rules = &self.config.rules;
        if let Some(what) = secret(path, text) {
            self.add(format!("{path}:{number}"), rules.secret, what);
        } else if let Some(what) = personal(text, &self.own_email) {
            self.add(format!("{path}:{number}"), rules.personal_data, what);
        }
    }

    fn done(self) -> Vec<Finding> {
        let mut found: Vec<_> = self.found.into_values().collect();
        let levels = [crate::Level::Block, crate::Level::Warn];
        for (more, level) in self.more.into_iter().zip(levels) {
            if more > 0 {
                let text = format!("and {more} more");
                found.push(Finding { level, text });
            }
        }
        found
    }
}

fn skip_line(input: &mut impl BufRead) -> Result<(), String> {
    loop {
        let buffer = input.fill_buf().map_err(|e| e.to_string())?;
        if buffer.is_empty() {
            return Ok(());
        }
        let end = buffer.iter().position(|&b| b == b'\n');
        let used = end.map_or(buffer.len(), |at| at + 1);
        input.consume(used);
        if end.is_some() {
            return Ok(());
        }
    }
}

/// Start line and count of the added side of `@@ -a,b +c,d @@`.
fn hunk(line: &str) -> Option<(usize, usize)> {
    let side = line.strip_prefix("@@ -")?.split_once(" +")?.1;
    let side = side.split_once(" @@")?.0;
    let (start, count) = side.split_once(',').unwrap_or((side, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn risky_file(path: &str) -> Option<&'static str> {
    let name = file_name(path).to_lowercase();
    let sample = ["example", "sample", "template", "dist", "defaults"];
    if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") {
        let is_sample = name.split('.').any(|part| sample.contains(&part));
        return (!is_sample).then_some("environment file, it usually holds secrets");
    }
    let keys = [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
        ".ppk",
    ];
    let key_names = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
    if keys.iter().any(|k| name.ends_with(k)) || key_names.contains(&name.as_str()) {
        return Some("key or certificate store");
    }
    let stores = [
        ".netrc",
        ".pypirc",
        ".npmrc",
        ".pgpass",
        ".htpasswd",
        ".git-credentials",
        "credentials.json",
        "auth.json",
        "service-account.json",
        "kubeconfig",
        "terraform.tfstate",
        "terraform.tfvars",
    ];
    if stores.contains(&name.as_str()) {
        return Some("credential store");
    }
    let data = [".sqlite", ".sqlite3", ".db", ".dump", ".rdb", ".bak"];
    let is_data = data.iter().any(|d| name.ends_with(d));
    is_data.then_some("database or backup, it may hold real data")
}

/// What is wrong with the file, and the `.gitignore` line that covers it.
fn junk_file(path: &str) -> Option<(&'static str, &'static str)> {
    let folders = [
        ("node_modules", "node_modules/"),
        ("__pycache__", "__pycache__/"),
        (".venv", ".venv/"),
        (".pytest_cache", ".pytest_cache/"),
        (".mypy_cache", ".mypy_cache/"),
        (".ruff_cache", ".ruff_cache/"),
        (".terraform", ".terraform/"),
        (".gradle", ".gradle/"),
        (".next", ".next/"),
    ];
    let mut parts: Vec<_> = path.trim_end_matches('/').split('/').collect();
    let name = if path.ends_with('/') {
        ""
    } else {
        parts.pop()?
    };
    if let Some((_, line)) = folders.iter().find(|(f, _)| parts.contains(f)) {
        return Some(("dependency or cache folder", line));
    }
    match name {
        ".DS_Store" => return Some(("system file", ".DS_Store")),
        "Thumbs.db" => return Some(("system file", "Thumbs.db")),
        "desktop.ini" => return Some(("system file", "desktop.ini")),
        _ => {}
    }
    let ends = [
        (".log", "*.log"),
        (".pyc", "*.pyc"),
        (".swp", "*.swp"),
        (".orig", "*.orig"),
    ];
    let (_, line) = ends.iter().find(|(end, _)| name.ends_with(end))?;
    Some(("generated or temporary file", line))
}

fn ignore_line(path: &str) -> Option<String> {
    if let Some((_, line)) = junk_file(path) {
        return Some(line.into());
    }
    risky_file(path)?;
    let name = file_name(path);
    Some(match name.starts_with(".env") {
        true => ".env*\n!.env.example".into(),
        false => name.into(),
    })
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_-".contains(c)
}

fn secret(path: &str, text: &str) -> Option<&'static str> {
    // One unbroken header, so code that only looks for the header is not a key.
    let header = text
        .split_once("-----BEGIN ")
        .and_then(|t| t.1.split_once("-----"));
    // Nothing but the header in quotes is code that looks for one.
    let is_key = |(kind, rest): (&str, &str)| {
        kind.contains("PRIVATE KEY") && !rest.starts_with(['"', '\'', '`'])
    };
    if header.is_some_and(is_key) {
        return Some("private key");
    }
    // Prefix, shortest length of what follows, and what it is.
    const TOKENS: &[(&str, usize, &str)] = &[
        ("github_pat_", 40, "GitHub token"),
        ("ghp_", 36, "GitHub token"),
        ("gho_", 36, "GitHub token"),
        ("ghs_", 36, "GitHub token"),
        ("ghu_", 36, "GitHub token"),
        ("ghr_", 36, "GitHub token"),
        ("glpat-", 20, "GitLab token"),
        ("sk-ant-", 40, "Anthropic key"),
        ("sk-proj-", 40, "OpenAI key"),
        ("sk-or-v1-", 40, "OpenRouter key"),
        ("sk_live_", 20, "Stripe key"),
        ("rk_live_", 20, "Stripe key"),
        ("xoxb-", 20, "Slack token"),
        ("xoxp-", 20, "Slack token"),
        ("npm_", 36, "npm token"),
        ("pypi-", 50, "PyPI token"),
        ("hf_", 30, "Hugging Face token"),
        ("AIza", 35, "Google key"),
        ("AKIA", 16, "AWS key"),
        ("ASIA", 16, "AWS key"),
    ];
    // Few lines have a word this long, and no token is shorter.
    let words = text.split(|c| !is_token_char(c)).filter(|w| w.len() >= 20);
    let words: Vec<_> = words.collect();
    for (prefix, least, what) in TOKENS {
        for rest in words.iter().filter_map(|w| w.strip_prefix(prefix)) {
            let aws = *what == "AWS key";
            // These hold no `_` or `-`, unlike names such as `npm_config_x` and `ASIA_PACIFIC`.
            let solid = aws || ["npm_", "hf_"].contains(prefix);
            let part = |c: char| c.is_ascii_alphanumeric() || (!solid && is_token_char(c));
            let token = &rest[..rest.find(|c| !part(c)).unwrap_or(rest.len())];
            let fits = token.len() >= *least && !(aws && token.len() > *least);
            if fits && !is_placeholder(token) {
                return Some(what);
            }
        }
    }
    if password_in_url(text) {
        return Some("password in a URL");
    }
    assigned_secret(path, text).then_some("value that looks like a secret")
}

fn is_placeholder(value: &str) -> bool {
    let lower = value.to_lowercase();
    let words = [
        "example",
        "placeholder",
        "changeme",
        "change-me",
        "change_me",
        "your",
        "xxxx",
        "dummy",
        "fake",
        "redacted",
        "todo",
        "****",
        "....",
        "test",
    ];
    let first = value.chars().next();
    words.iter().any(|w| lower.contains(w))
        || value.starts_with(['$', '<', '{', '%', '['])
        || value.chars().all(|c| Some(c) == first)
}

fn password_in_url(text: &str) -> bool {
    text.match_indices("://").any(|(at, _)| {
        let rest = &text[at + 3..];
        let end = rest.find(|c: char| c.is_whitespace() || "/\"'`<>?#".contains(c));
        let host = &rest[..end.unwrap_or(rest.len())];
        host.rsplit_once('@')
            .and_then(|(login, _)| login.split_once(':'))
            .is_some_and(|(user, p)| {
                // `root:root` and the like are local defaults.
                let common = ["password", "pass", "postgres", "secret"];
                p.len() >= 4 && p != user && !is_placeholder(p) && !common.contains(&p)
            })
    })
}

/// `api_key = "..."` anywhere, and the unquoted form in settings files.
fn assigned_secret(path: &str, text: &str) -> bool {
    // What `is_secret_value` asks of a value, for the whole word around it.
    let may_hold = |word: &str| {
        word.len() >= 12
            && word.bytes().any(|b| b.is_ascii_digit())
            && word.bytes().any(|b| b.is_ascii_alphabetic())
    };
    if !text.contains(['=', ':']) || !text.split_whitespace().any(may_hold) {
        return false;
    }
    let settings = [
        ".env",
        ".yml",
        ".yaml",
        ".ini",
        ".toml",
        ".conf",
        ".cfg",
        ".properties",
        ".tfvars",
    ];
    let settings = settings.iter().any(|s| file_name(path).contains(s));
    let mut start = 0;
    for part in text.split_inclusive([',', ';', '{', '(']) {
        let from = start;
        start += part.len();
        let Some(name_end) = secret_name(part) else {
            continue;
        };
        // More than one sign, because a type can stand in between: `KEY: &str = "..."`.
        let signs = part[name_end..].match_indices(['=', ':']).take(4);
        for (at, _) in signs {
            if is_secret_value(&text[from + name_end + at + 1..], settings) {
                return true;
            }
        }
    }
    false
}

/// Where a name such as `api_key` ends. Names of things around a secret, such as `token_url`
/// and `secretName`, don't count.
fn secret_name(text: &str) -> Option<usize> {
    let text = text.to_ascii_lowercase().replace('-', "_");
    let names = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "private_key",
        "access_key",
    ];
    let around = [
        "name", "url", "uri", "path", "endpoint", "arn", "type", "iz", "file", "header", "field",
        "ref", "count",
    ];
    let ends = |name: &&str| {
        let mut ends = text.match_indices(name).map(|(at, _)| at + name.len());
        ends.find(|&end| {
            let rest = &text[end..];
            let rest = rest.strip_prefix('s').unwrap_or(rest);
            let rest = rest.strip_prefix('_').unwrap_or(rest);
            !around.iter().any(|a| rest.starts_with(a))
        })
    };
    names.iter().filter_map(ends).min()
}

fn is_secret_value(text: &str, settings: bool) -> bool {
    let value = text.trim_start_matches(['=', ':', ' ', '\t']);
    let value = match value.chars().next() {
        Some(quote @ ('"' | '\'' | '`')) => value[1..].split(quote).next().unwrap_or_default(),
        _ if settings => {
            let bare = |c: char| c.is_ascii_alphanumeric() || "_-+/=.".contains(c);
            let end = value.find(|c| !bare(c)).unwrap_or(value.len());
            let closes = |c: char| c.is_whitespace() || ",;}".contains(c);
            match value[end..].chars().next().is_none_or(closes) {
                true => &value[..end],
                false => "",
            }
        }
        _ => return false,
    };
    value.len() >= 12
        && !value.contains(char::is_whitespace)
        && !value.contains("://")
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| c.is_ascii_alphabetic())
        && !is_placeholder(value)
        && !is_plain_name(value)
        && entropy(value) >= 3.0
}

/// Several ordinary words, such as `my-app-tls-v2` or `meta-llama/Llama-3.1-8B`. In random text
/// letters and digits alternate.
fn is_plain_name(value: &str) -> bool {
    let is_word = |word: &str| {
        let kinds: Vec<_> = word.bytes().map(|b| b.is_ascii_digit()).collect();
        let switches = kinds.windows(2).filter(|w| w[0] != w[1]).count();
        word.len() <= 4 || switches <= 1
    };
    let mut words = value.split(|c: char| !c.is_ascii_alphanumeric());
    value.contains(['-', '_', '.', '/', ':']) && words.all(is_word)
}

/// Bits per character. Words and repeated patterns score low, random text high.
fn entropy(text: &str) -> f64 {
    let mut counts = BTreeMap::new();
    for c in text.chars() {
        *counts.entry(c).or_insert(0u32) += 1;
    }
    let total = text.chars().count() as f64;
    counts
        .values()
        .map(|&n| f64::from(n) / total)
        .map(|p| -p * p.log2())
        .sum()
}

fn personal(text: &str, own_email: &str) -> Option<&'static str> {
    if text
        .match_indices('@')
        .any(|(at, _)| is_private_email(text, at, own_email))
    {
        return Some("email address");
    }
    let has_digit = text.bytes().any(|b| b.is_ascii_digit());
    let numbers = if has_digit { text } else { "" };
    let digits = |c: char| c.is_ascii_digit() || c == ' ' || c == '-';
    let mut start = 0;
    for run in numbers.split(|c| !digits(c)) {
        let (before, after) = (&text[..start], &text[start + run.len()..]);
        start += run.len() + after.chars().next().map_or(0, char::len_utf8);
        if run.len() < 15 {
            continue;
        }
        // Part of a longer value: a fraction such as 0.4111, or a hash.
        let digit = |c: char| c.is_ascii_digit();
        let joined = |c: char| c == '.' || c.is_ascii_alphanumeric();
        if (run.starts_with(digit) && before.ends_with(joined))
            || (run.ends_with(digit) && after.starts_with(|c: char| c.is_ascii_alphanumeric()))
        {
            continue;
        }
        let run = run.trim_matches([' ', '-']);
        let groups: Vec<_> = run.split([' ', '-']).map(str::len).collect();
        let grouped = matches!(groups[..], [15 | 16] | [4, 4, 4, 4] | [4, 6, 5]);
        let number: Vec<u32> = run.chars().filter_map(|c| c.to_digit(10)).collect();
        // American Express has 15 digits, the other issuers 16.
        let issued = match number[..] {
            [3, 4 | 7, ..] => number.len() == 15,
            [4, ..] | [5, 1..=5, ..] | [3, 5, ..] | [6, 0, 1, 1, ..] | [6, 4 | 5, ..] => {
                number.len() == 16
            }
            _ => false,
        };
        if grouped && issued && luhn(&number) {
            return Some("card number");
        }
    }
    if numbers
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(is_iban)
    {
        return Some("bank account number");
    }
    let is_phone = |(at, _): (usize, &str)| {
        let run = &text[at + 1..];
        let run = &run[..run.find(|c| !digits(c)).unwrap_or(run.len())];
        let count = run.chars().filter(char::is_ascii_digit).count();
        let free = !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || ")]".contains(c));
        free && (10..=15).contains(&count) && !run.starts_with([' ', '-', '0'])
    };
    if text.match_indices('+').any(is_phone) {
        return Some("phone number");
    }
    let is_home = |start: &str| {
        text.match_indices(start).any(|(at, _)| {
            let rest = &text[at + start.len()..];
            let name = &rest[..rest.find(|c| !is_token_char(c)).unwrap_or(rest.len())];
            let shared = [
                "user",
                "username",
                "you",
                "me",
                "runner",
                "ubuntu",
                "node",
                "app",
                "shared",
                "public",
                "default",
                "vscode",
                "coder",
                "circleci",
                "ec2-user",
                "appuser",
                "nonroot",
                "jovyan",
                "linuxbrew",
            ];
            // After a host or a folder it is a page or a route.
            let whole = !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
            whole && name.len() > 1 && !shared.contains(&name.to_lowercase().as_str())
        })
    };
    let home = is_home("/home/") || is_home("/Users/") || is_home("C:\\Users\\");
    let home = home || is_home("C:\\\\Users\\\\");
    home.then_some("home folder path, it shows a user name")
}

fn is_private_email(text: &str, at: usize, own_email: &str) -> bool {
    let is_part = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let start = text[..at].rfind(|c| !is_part(c)).map_or(0, |i| {
        i + text[i..].chars().next().map_or(1, char::len_utf8)
    });
    let rest = &text[at + 1..];
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || ".-".contains(c)));
    let domain = rest[..end.unwrap_or(rest.len())]
        .trim_end_matches('.')
        .to_lowercase();
    let name = text[start..at].to_lowercase();
    // `git@host:path` is an address for ssh, and a purely numeric ending is a version.
    let ending = domain.rsplit('.').next().unwrap_or_default();
    let real = domain.contains('.')
        && ending.len() >= 2
        && ending.chars().all(|c| c.is_ascii_alphabetic());
    let reserved = |d: &&str| domain == **d || domain.ends_with(&format!(".{d}"));
    // `logo@2x.png`, `getty@tty1.service` and Kotlin's `this@Screen.close()` are not addresses.
    let files = [
        "png", "jpg", "jpeg", "gif", "webp", "svg", "service", "socket", "timer",
    ];
    let nobody = |part: &str| part.contains("noreply") || part.contains("no-reply");
    let safe = ["example.com", "example.org", "example.net"]
        .iter()
        .any(reserved)
        || ["example", "test", "invalid", "localhost", "local"].contains(&ending)
        || files.contains(&ending)
        || nobody(&name)
        || nobody(&domain)
        || is_agent_email(&format!("{name}@{domain}"))
        || ["git", "this", "super"].contains(&name.as_str());
    real && !name.is_empty() && !safe && format!("{name}@{domain}") != own_email
}

fn luhn(number: &[u32]) -> bool {
    let sum: u32 = number
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 0 {
                d
            } else {
                d * 2 / 10 + d * 2 % 10
            }
        })
        .sum();
    sum.is_multiple_of(10) && number.iter().any(|&d| d != number[0])
}

fn is_iban(word: &str) -> bool {
    let bytes = word.as_bytes();
    let shaped = (15..=34).contains(&bytes.len())
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..4].iter().all(u8::is_ascii_digit)
        && !bytes.iter().any(u8::is_ascii_lowercase);
    if !shaped {
        return false;
    }
    let moved = bytes[4..].iter().chain(&bytes[..4]);
    let rest = moved.fold(0u32, |rest, &b| match b {
        b'0'..=b'9' => (rest * 10 + u32::from(b - b'0')) % 97,
        _ => (rest * 100 + u32::from(b - b'A') + 10) % 97,
    });
    rest == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Joined at run time, so this file holds nothing that scanners would report.
    fn fake(prefix: &str, length: usize) -> String {
        let body = "a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6E"
            .chars()
            .cycle()
            .take(length);
        prefix.chars().chain(body).collect()
    }

    #[test]
    fn s2_finds_secrets() {
        for (prefix, length) in [("ghp_", 36), ("sk-ant-", 60), ("AKIA", 16), ("xoxb-", 30)] {
            let line = format!("let x = \"{}\";", fake(prefix, length));
            assert!(secret("a.rs", &line).is_some(), "{prefix}");
        }
        let value = fake("", 24);
        assert!(secret("a.py", &format!("API_KEY = '{value}'")).is_some());
        assert!(secret("prod.env", &format!("DB_PASSWORD={value}")).is_some());
        assert!(secret("a", &format!("{}RSA PRIVATE KEY-----", "-----BEGIN ")).is_some());
        assert!(secret(
            "a",
            "t.contains(\"-----BEGIN \") && t.contains(\"PRIVATE KEY\")"
        )
        .is_none());
        assert!(secret("a", &format!("postgres://app:{value}@db/x")).is_some());
    }

    #[test]
    fn s2_lets_ordinary_code_pass() {
        for line in [
            "password = os.environ['DB_PASSWORD_2024']",
            "token: ${{ secrets.GITHUB_TOKEN_123 }}",
            "api_key = \"your-api-key-here-123\"",
            "const tokenCount = \"12 tokens\"",
            "ghp_short",
            "postgres://user:password@localhost/db",
            "https://github.com/a/b@v1:2",
            "let secret_name = \"cz-rs-dev-image\";",
            "uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
        ] {
            assert_eq!(secret("a.yml", line), None, "{line}");
        }
    }

    #[test]
    fn s3_finds_personal_data() {
        let at = "@";
        for line in [
            format!("mail jane.doe{at}gmail.com now"),
            format!("card 4111 1111 1111 {}", 1111),
            format!("GB82WEST1234569876{}", 5432),
            format!("call +2126{} today", 12345678),
            format!("open /home/{}/notes", "jane"),
        ] {
            assert!(personal(&line, "").is_some(), "{line}");
        }
    }

    #[test]
    fn s3_lets_ordinary_text_pass() {
        let own = format!("me{}corp.io", "@");
        for line in [
            "a@example.com",
            "1+x@users.noreply.github.com",
            "git@github.com:a/b.git",
            "react@18.2.0 and pkg@latest",
            "@media (min-width: 10px)",
            "sha 3d3c42e5aac5ba805825da76410c181273ba90b1",
            "1234567890123456 not a card",
            "2026-12-28 22:14:42 +0100",
            "x + 1234567890",
            "/home/runner/work",
            own.as_str(),
        ] {
            assert_eq!(personal(line, &own), None, "{line}");
        }
    }

    #[test]
    fn s4_sorts_files() {
        for path in [
            ".env",
            "a/.env.production",
            "certs/x.pem",
            "id_ed25519",
            "x.sqlite3",
            ".npmrc",
        ] {
            assert!(risky_file(path).is_some(), "{path}");
        }
        for path in [
            ".env.example",
            "a/.env.sample",
            "src/env.rs",
            "monkey.rs",
            "keys.md",
        ] {
            assert_eq!(risky_file(path), None, "{path}");
        }
        assert!(junk_file("web/node_modules/a/b.js").is_some());
        assert!(junk_file("node_modules/").is_some());
        assert!(junk_file("a/.DS_Store").is_some());
        assert_eq!(junk_file("src/node_modules.rs"), None);
        assert_eq!(junk_file("docs/log.md"), None);
    }

    #[test]
    fn s2_finds_secrets_wherever_the_assignment_stands() {
        let value = fake("", 24);
        for (path, line) in [
            ("a.rs", format!("const API_KEY: &str = \"{value}\";")),
            ("a.ts", format!("const apiKey: string = '{value}';")),
            ("a.py", format!("password: str = \"{value}\"")),
            (
                "a.json",
                format!("{{\"user\": \"x\", \"password\": \"{value}\"}}"),
            ),
            ("a.yml", format!("run: {{user: x, password: {value}}}")),
            (
                "a.js",
                format!("login({{ id: 1, clientSecret: `{value}` }})"),
            ),
            ("a.toml", format!("token = \"{}\"", fake("Zq-7", 9))),
        ] {
            assert!(secret(path, &line).is_some(), "{path} {line}");
        }
    }

    #[test]
    fn s2_lets_names_and_addresses_pass() {
        for line in [
            "secretName: my-app-tls-v2-2024",
            "tokenizer_name = \"meta-llama/Llama-3.1-8B\"",
            "token_url = \"https://oauth2.googleapis.com/token\"",
            "passwordResetPath: \"/api/v1/password/reset\"",
            "existingSecret: postgres-credentials-v2",
            "secret: arn:aws:secretsmanager:us-east-1:123456789012:secret:db",
            "from x import hf_hub_download_with_retry_and_backoff",
            "echo $npm_config_registry_for_the_internal_packages_x",
            "ASIA_PACIFIC_REGION_CODES = 1",
            "postgres://postgres:postgres@localhost/db",
            "mysql://root:root@localhost:3306/db",
            "amqp://guest:guest@mq:5672",
            "https://[user]:[password]@host/",
            "POSTGRES_URL=postgres://app:secret@db/x",
        ] {
            assert_eq!(secret("a.yml", line), None, "{line}");
        }
        let header = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        let code = format!("pem.replace(\"{header}\", \"\")");
        assert_eq!(secret("a.js", &code), None);
        assert!(secret("a.js", &format!("k = `{header}")).is_some());
    }

    #[test]
    fn s3_lets_lookalikes_pass() {
        let at = "@";
        for line in [
            format!("noreply{at}anthropic.com"),
            format!("cursoragent{at}cursor.com, aider{at}aider.chat"),
            format!("maps-noreply{at}google.com"),
            format!("1+x{at}users.noreply.gitlab.com"),
            format!("url(logo{at}2x.png)"),
            format!("this{at}MainActivity.finish()"),
            format!("getty{at}tty1.service"),
            format!("jane{at}mail.example.com"),
            "const EULER: f64 = 0.4111111111111111;".into(),
            "476837158203125, 6290184345309700,".into(),
            "[4, 1] 41 11 11 11 11 11 11 11".into(),
            "https://site.io/home/dashboard".into(),
            "WORKDIR /home/vscode/app".into(),
        ] {
            assert_eq!(personal(&line, ""), None, "{line}");
        }
        for line in [
            "x = \"C:\\\\Users\\\\jane\\\\x\"",
            "amex 3782 822463 10005",
            "visa 4111-1111-1111-1111,",
        ] {
            assert!(personal(line, "").is_some(), "{line}");
        }
    }

    #[test]
    fn s7_an_ignore_line_covers_its_file() {
        assert_eq!(ignore_line("a/desktop.ini").as_deref(), Some("desktop.ini"));
    }
}
