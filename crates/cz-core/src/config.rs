use crate::{
    host,
    jobs::{self, Jobs},
    protect::{self, Branches},
    scan,
    setup::common_dir,
    Repo,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

/// From strict to loose, so the smaller of two is the stricter one.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Block,
    Warn,
    Off,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub types: BTreeMap<String, String>,
    /// Empty means any scope is accepted.
    pub scopes: Vec<String>,
    pub max_header: usize,
    pub strip_ai_trailers: bool,
    pub mode: Mode,
    /// Read it from `own`: a repo must not decide which program runs.
    pub upgrade: Upgrade,
    pub scan: Scan,
    pub pr: Pr,
    /// What runs on a server that is not known by its name.
    pub hosts: BTreeMap<String, host::Kind>,
    pub branch: Branch,
    pub trees: Trees,
    pub release: Release,
    /// What runs at git hooks, after a person accepted it.
    pub jobs: Jobs,
    /// Those from the user's own file. They need no question.
    #[serde(skip)]
    pub own_jobs: Jobs,
    /// Who commits where: `owner/repo`, `owner` or `*`.
    pub identity: BTreeMap<String, Person>,
    pub rules: Rules,
    /// Rules for branches, by name or pattern.
    pub protect: Branches,
    /// The part of `protect` from the user's own file. A repo cannot loosen it.
    #[serde(skip)]
    pub own_protect: Branches,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Rules {
    pub header_length: Level,
    pub unknown_type: Level,
    pub unknown_scope: Level,
    pub vague_subject: Level,
    pub trailing_period: Level,
    pub secret: Level,
    pub personal_data: Level,
    pub risky_file: Level,
    pub junk_file: Level,
    pub large_file: Level,
    pub ignored_file: Level,
    pub wrong_author: Level,
    /// A direct push of files that belong to someone else.
    pub code_owner: Level,
    pub branch_name: Level,
    /// Publishing needs a person. Only `block` and `off` make sense here.
    pub approval: Level,
    /// A subagent may not publish, because nobody watches its chat.
    pub subagent_publish: Level,
}

impl Rules {
    fn levels(&mut self) -> [&mut Level; 16] {
        // Naming every field makes the compiler ask about a new one.
        let Self {
            header_length,
            unknown_type,
            unknown_scope,
            vague_subject,
            trailing_period,
            secret,
            personal_data,
            risky_file,
            junk_file,
            large_file,
            ignored_file,
            wrong_author,
            code_owner,
            branch_name,
            approval,
            subagent_publish,
        } = self;
        [
            header_length,
            unknown_type,
            unknown_scope,
            vague_subject,
            trailing_period,
            secret,
            personal_data,
            risky_file,
            junk_file,
            large_file,
            ignored_file,
            wrong_author,
            code_owner,
            branch_name,
            approval,
            subagent_publish,
        ]
    }

    /// Undoes what a repo loosened: no rule ends up looser than its default, unless the user's
    /// own config is.
    fn keep_strict(&mut self, mut own: Rules) {
        let mut default = from_layers(&[]).expect("built-in defaults parse").rules;
        let limits = own.levels().into_iter().zip(default.levels());
        for (rule, (own, default)) in self.levels().into_iter().zip(limits) {
            *rule = (*rule).min((*own).max(*default));
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub name: String,
    pub email: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Normal,
    /// Every warning blocks.
    Strict,
}

/// What to do about a newer release of cz-rs.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Upgrade {
    Notice,
    /// Install it after a command.
    Auto,
    Off,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scan {
    /// Files, or folders ending in `/`, that are not scanned.
    pub allow_paths: Vec<String>,
    /// Findings in past commits that a person accepts, as `cz-rs scan` names them.
    pub accept: Vec<String>,
    /// A secret that contains one of these words, in any case, is accepted.
    pub allow_words: Vec<String>,
    /// Kinds of secret that are accepted, by the name in a finding or by gitleaks rule.
    pub allow_kinds: Vec<String>,
    /// Also run gitleaks, for the rules in `.gitleaks.toml` that need it.
    pub gitleaks: bool,
    /// More token formats, by prefix.
    pub tokens: scan::Tokens,
    /// The user is strict, so what the repo accepts does not count.
    #[serde(skip)]
    pub own_only: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pr {
    /// A larger pull request needs a reason. Generated files do not count.
    pub max_lines: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    /// What work starts from and returns to. Empty means the remote's default branch.
    pub base: String,
    /// Prefixes a branch name may have besides the commit types.
    pub types: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trees {
    /// Ignored files a new worktree gets a copy of, such as `.env`.
    pub copy: Vec<String>,
    /// Ignored files or folders a new worktree shares with the main checkout.
    pub link: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    /// More files that hold the version, each exactly once.
    pub files: Vec<String>,
}

impl Config {
    /// Strict mode leaves AI credit alone: some projects require it, so a person decides.
    pub fn strips_ai(&self) -> bool {
        self.strip_ai_trailers && self.mode != Mode::Strict
    }

    /// Undoes what a repo loosened in the scanner, where the user's own file, `user`, says
    /// something about it.
    fn tighten_scan(&mut self, own: &Config, user: &toml::Table) {
        let said = |part, key| user.get(part).is_some_and(|t| t.get(key).is_some());
        let (rules, limits) = (&mut self.rules, &own.rules);
        for (name, rule, limit) in [
            ("secret", &mut rules.secret, limits.secret),
            (
                "personal-data",
                &mut rules.personal_data,
                limits.personal_data,
            ),
            ("risky-file", &mut rules.risky_file, limits.risky_file),
            ("junk-file", &mut rules.junk_file, limits.junk_file),
            ("large-file", &mut rules.large_file, limits.large_file),
            ("ignored-file", &mut rules.ignored_file, limits.ignored_file),
        ] {
            if said("rules", name) {
                *rule = (*rule).min(limit);
            }
        }
        let (scan, mine) = (&mut self.scan, &own.scan);
        for (name, list, own) in [
            ("allow_paths", &mut scan.allow_paths, &mine.allow_paths),
            ("accept", &mut scan.accept, &mine.accept),
            ("allow_words", &mut scan.allow_words, &mine.allow_words),
            ("allow_kinds", &mut scan.allow_kinds, &mine.allow_kinds),
        ] {
            if scan.own_only || said("scan", name) {
                list.clone_from(own);
            }
        }
    }

    pub(crate) fn type_names(&self) -> String {
        let names: Vec<_> = self.types.keys().map(String::as_str).collect();
        names.join(" ")
    }

    pub(crate) fn effective(&self, level: Level) -> Level {
        match (level, self.mode) {
            (Level::Warn, Mode::Strict) => Level::Block,
            _ => level,
        }
    }
}

const DEFAULTS: &str = r#"
scopes = []
max_header = 72
strip_ai_trailers = true
mode = "normal"
upgrade = "notice"
identity = {}
hosts = {}
protect = {}
jobs = {}

[scan]
allow_paths = []
accept = []
allow_words = []
allow_kinds = []
gitleaks = false
tokens = {}

[pr]
max_lines = 1000

[branch]
base = ""
types = ["feature", "bugfix", "hotfix", "release", "ai", "claude", "codex", "copilot", "cursor"]

[trees]
copy = []
link = []

[release]
files = []

[types]
feat = "A new feature"
fix = "A bug fix"
docs = "Documentation only"
refactor = "Neither fixes a bug nor adds a feature"
perf = "Improves performance"
test = "Adds or corrects tests"
build = "Build system or dependencies"
ci = "CI configuration"
style = "Formatting only"
chore = "Other maintenance"
revert = "Reverts an earlier commit"

[rules]
header-length = "block"
unknown-type = "block"
unknown-scope = "block"
vague-subject = "block"
trailing-period = "warn"
secret = "block"
personal-data = "warn"
risky-file = "block"
junk-file = "block"
large-file = "block"
ignored-file = "warn"
wrong-author = "block"
code-owner = "off"
branch-name = "warn"
approval = "block"
subagent-publish = "block"
"#;

/// Tables merge key by key, except `types`, which a later layer replaces whole.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) if key != "types" => merge(b, o),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// The error without the value that caused it, because that can be a secret in the wrong place.
fn without_value(error: &str) -> String {
    let kinds = ["unknown variant", "invalid type", "invalid value"];
    let kind = kinds.iter().find(|k| error.starts_with(**k));
    // The last one, because the value can hold any text.
    if let (Some(kind), Some(at)) = (kind, error.rfind(", expected ")) {
        // What was found: `string`, `integer` and the like. A variant is only a value.
        let found = error[kind.len()..at].strip_prefix(": ");
        let found = found.and_then(|f| f.split(' ').next());
        let found = found.map(|f| format!(": {f}")).unwrap_or_default();
        return format!("{kind}{found}{}", &error[at..]);
    }
    match scan::has_token(error) {
        true => "a name in it looks like a secret".into(),
        false => error.into(),
    }
}

pub fn from_layers(layers: &[(String, String)]) -> Result<Config, String> {
    let mut table: toml::Table = DEFAULTS.parse().expect("built-in defaults parse");
    for (name, text) in layers {
        let wrong = |error: &str| format!("{name}: {}", without_value(error));
        let layer = text.parse::<toml::Table>();
        let layer = layer.map_err(|e| wrong(e.message()))?;
        merge(&mut table, layer);
        // Checked per layer so the error names the file that caused it.
        let config = Config::deserialize(table.clone());
        let config = config.map_err(|e| wrong(e.message()))?;
        if config.scan.allow_words.iter().any(|w| w.len() < 3) {
            return Err(format!(
                "{name}: a word in scan.allow_words needs 3 characters or more"
            ));
        }
        // A shorter one would report ordinary words.
        let short =
            |(prefix, token): &(&String, &scan::Token)| prefix.len() < 3 || token.length < 8;
        if let Some((prefix, _)) = config.scan.tokens.iter().find(short) {
            return Err(wrong(&format!("scan.tokens.\"{prefix}\" needs a prefix of 3 characters or more and a length of 8 or more")));
        }
        protect::validate(&config.protect).map_err(|e| wrong(&e))?;
        jobs::validate(&config.jobs).map_err(|e| wrong(&e))?;
    }
    Config::deserialize(table).map_err(|e| e.message().to_string())
}

/// The folder of the user's own configuration.
pub(crate) fn user_dir() -> Option<PathBuf> {
    let dir = |name| {
        let dir = env::var_os(name).filter(|d| !d.is_empty());
        dir.map(PathBuf::from)
    };
    let home = || dir("HOME").or_else(|| dir("USERPROFILE"));
    let base = dir("XDG_CONFIG_HOME").or_else(|| home().map(|h| h.join(".config")));
    base.map(|d| d.join("cz-rs"))
}

/// The user's file, if there is one.
fn own_layers() -> Result<Vec<(String, String)>, String> {
    let mut layers = Vec::new();
    if let Some(path) = user_dir().map(|d| d.join("config.toml")) {
        layers.extend(read(&path)?.map(|text| (path.display().to_string(), text)));
    }
    Ok(layers)
}

/// Defaults, then the user's file. For what no repo decides.
pub fn own() -> Result<Config, String> {
    from_layers(&own_layers()?)
}

/// Defaults, then the user's file, then the repo's `cz-rs.toml`, then the jobs in `.git/cz-rs.toml`.
///
/// A new or edited `cz-rs.toml` applies once it is committed. Committing it needs approval, so an
/// agent cannot loosen the rules it works under. Only before the first commit, or when the
/// committed file cannot be read, does the one in the working tree count.
pub fn load(repo: &Repo) -> Result<Config, String> {
    let mut layers = own_layers()?;
    let own = from_layers(&layers)?;
    let user = layers.first().and_then(|(_, text)| text.parse().ok());
    let user: toml::Table = user.unwrap_or_default();
    layers.extend(repo_layer(repo)?);
    layers.extend(personal(repo)?);
    let mut config = from_layers(&layers)?;
    config.scan.own_only =
        own.mode == Mode::Strict || repo.setting("remote.upstream.url").is_some();
    config.tighten_scan(&own, &user);
    config.own_jobs = own.jobs;
    // A repo can ask for more care than the user does, never for less.
    if own.mode == Mode::Strict || repo.setting("remote.upstream.url").is_some() {
        config.mode = Mode::Strict;
    }
    config.scan.tokens.extend(own.scan.tokens);
    config.scan.gitleaks |= own.scan.gitleaks;
    if own.rules.approval != Level::Off || config.mode == Mode::Strict {
        config.rules.approval = Level::Block;
    }
    config.rules.code_owner = config.rules.code_owner.min(own.rules.code_owner);
    let subagents = &mut config.rules.subagent_publish;
    *subagents = (*subagents).min(own.rules.subagent_publish);
    if config.mode == Mode::Strict {
        config.rules.keep_strict(own.rules);
    }
    config.own_protect = own.protect;
    Ok(config)
}

/// The repo's `cz-rs.toml` on its own, without what the user prefers.
pub(crate) fn of_repo(repo: &Repo) -> Result<Config, String> {
    from_layers(&Vec::from_iter(repo_layer(repo)?))
}

fn repo_layer(repo: &Repo) -> Result<Option<(String, String)>, String> {
    let mut rules = repo.output(&["show", "HEAD:cz-rs.toml"]).ok();
    let copy_counts = match &rules {
        Some(text) => !valid(text),
        None => !repo.has_ref("HEAD"),
    };
    if let (true, Ok(root)) = (copy_counts, repo.root()) {
        let copy = read(&root.join("cz-rs.toml"))?;
        let copy = copy.filter(|text| rules.is_none() || valid(text));
        rules = copy.or(rules);
    }
    Ok(rules.map(|text| ("cz-rs.toml".into(), text)))
}

fn valid(text: &str) -> bool {
    from_layers(&[("cz-rs.toml".into(), text.into())]).is_ok()
}

/// What to tell someone whose edit does nothing yet.
pub const NOT_YET: &str = "cz-rs.toml has changes, they are ignored until it is committed";

/// Whether an edit of `cz-rs.toml` that does not apply yet is staged. `None` without one.
pub fn ignored_edit(repo: &Repo) -> Option<bool> {
    let staged = change(repo)?;
    let committed = repo.output(&["show", "HEAD:cz-rs.toml"]).ok();
    committed.is_none_or(|text| valid(&text)).then_some(staged)
}

/// Whether a changed `cz-rs.toml` is staged. `None` without a change.
pub(crate) fn change(repo: &Repo) -> Option<bool> {
    let status = [
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
        ":/cz-rs.toml",
    ];
    let status = repo.output(&status).ok().filter(|s| !s.is_empty())?;
    // `XY path`: X is the state of the index.
    let staged = !status.starts_with([' ', '?']);
    repo.has_ref("HEAD").then_some(staged)
}

/// The user's changes to the jobs of one clone. It lies in the git folder, so nobody can commit
/// it, and it holds nothing else, so nobody can loosen the repo's rules with it.
fn personal(repo: &Repo) -> Result<Option<(String, String)>, String> {
    let Ok(dir) = common_dir(repo) else {
        return Ok(None);
    };
    let path = dir.join("cz-rs.toml");
    let Some(text) = read(&path)? else {
        return Ok(None);
    };
    let name = path.display().to_string();
    let table = text
        .parse::<toml::Table>()
        .map_err(|e| format!("{name}: {}", e.message()))?;
    match table.keys().find(|key| *key != "jobs") {
        Some(key) => Err(format!("{name}: `{key}` does not belong here, only `jobs`")),
        None => Ok(Some((name, text))),
    }
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(crate::git::at(path, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str, text: &str) -> (String, String) {
        (name.into(), text.into())
    }

    #[test]
    fn later_layers_win_and_keep_other_defaults() {
        let c = from_layers(&[
            layer("user", "max_header = 60\n[rules]\nvague-subject = 'off'"),
            layer("repo", "max_header = 90"),
        ])
        .unwrap();
        assert_eq!(c.max_header, 90);
        assert_eq!(c.rules.vague_subject, Level::Off);
        assert_eq!(c.rules.unknown_type, Level::Block);
        assert!(c.types.contains_key("feat"));
    }

    #[test]
    fn custom_types_replace_the_defaults() {
        let c = from_layers(&[layer("repo", "[types]\nops = 'Operations'")]).unwrap();
        assert_eq!(c.types.keys().collect::<Vec<_>>(), ["ops"]);
    }

    #[test]
    fn a_typo_names_its_file() {
        let e = from_layers(&[layer("repo", "max_haeder = 9")]).unwrap_err();
        assert!(e.starts_with("repo: ") && e.contains("max_haeder"), "{e}");
    }

    #[test]
    fn l3_an_error_does_not_repeat_a_value() {
        let value = ["ghp", "_a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6EuVbN"].concat();
        for text in [
            format!("mode = \"{value}\""),
            format!("max_header = \"{value}\""),
            format!("[rules]\nsecret = \"{value}\""),
            format!("[hosts]\nx = \"{value}\""),
            format!("[types]\n{value} = 1"),
            format!("{value} = 1"),
            format!("[scan.tokens]\n{value} = {{ name = \"x\", length = 1 }}"),
            format!("[protect.\"{value}\"]\nreviews = 11"),
            format!("token = {value}"),
            format!("a = 1\n{value}"),
        ] {
            let e = from_layers(&[layer("repo", &text)]).unwrap_err();
            assert!(e.starts_with("repo: ") && !e.contains(&value), "{e}");
        }
        // The rest of the message still helps.
        let e = from_layers(&[layer("repo", "mode = 'hunter \\` 2'")]).unwrap_err();
        assert!(e.contains("`strict`") && !e.contains("hunter"), "{e}");
        let e = from_layers(&[layer("repo", "max_header = 'hunter'")]).unwrap_err();
        assert!(e.contains("string") && !e.contains("hunter"), "{e}");
        let e = from_layers(&[layer("repo", "mode = 7341")]).unwrap_err();
        assert!(!e.contains("7341"), "{e}");
    }

    #[test]
    fn b1_a_bad_branch_rule_names_its_file() {
        let e = from_layers(&[layer("repo", "[protect.main]\nreviews = 11")]).unwrap_err();
        assert!(e.starts_with("repo: ") && e.contains("10 reviews"), "{e}");
    }
}
