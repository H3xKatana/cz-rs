use crate::Repo;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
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
    pub scan: Scan,
    pub pr: Pr,
    /// Who commits where: `owner/repo`, `owner` or `*`.
    pub identity: BTreeMap<String, Person>,
    pub rules: Rules,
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
    /// Publishing needs a person. Only `block` and `off` make sense here.
    pub approval: Level,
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

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scan {
    /// Files, or folders ending in `/`, that are not scanned.
    pub allow_paths: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pr {
    /// A larger pull request needs a reason. Generated files do not count.
    pub max_lines: usize,
}

impl Config {
    /// Strict mode leaves AI credit alone: some projects require it, so a person decides.
    pub fn strips_ai(&self) -> bool {
        self.strip_ai_trailers && self.mode != Mode::Strict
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
identity = {}

[scan]
allow_paths = []

[pr]
max_lines = 1000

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
approval = "block"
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

pub fn from_layers(layers: &[(String, String)]) -> Result<Config, String> {
    let mut table: toml::Table = DEFAULTS.parse().expect("built-in defaults parse");
    for (name, text) in layers {
        let layer = text
            .parse::<toml::Table>()
            .map_err(|e| format!("{name}: {}", e.message()))?;
        merge(&mut table, layer);
        // Checked per layer so the error names the file that caused it.
        Config::deserialize(table.clone()).map_err(|e| format!("{name}: {}", e.message()))?;
    }
    Config::deserialize(table).map_err(|e| e.message().to_string())
}

/// Defaults, then the user's file, then the repo's `cz.toml`.
///
/// Once `cz.toml` is committed, edits to it apply only after they are committed too. Committing
/// it needs approval, so an agent cannot loosen the rules it works under.
pub fn load(repo: &Repo) -> Result<Config, String> {
    let user = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("cz/config.toml"));
    let mut layers = Vec::new();
    if let Some(path) = user {
        layers.extend(read(&path)?.map(|text| (path.display().to_string(), text)));
    }
    let own = from_layers(&layers)?;
    if let Ok(text) = repo.output(&["show", "HEAD:cz.toml"]) {
        layers.push(("cz.toml".into(), text));
    } else if let Ok(root) = repo.root() {
        layers.extend(read(&root.join("cz.toml"))?.map(|text| ("cz.toml".into(), text)));
    }
    let mut config = from_layers(&layers)?;
    // A repo can ask for more care than the user does, never for less.
    if own.mode == Mode::Strict || repo.output(&["config", "remote.upstream.url"]).is_ok() {
        config.mode = Mode::Strict;
    }
    if own.rules.approval != Level::Off || config.mode == Mode::Strict {
        config.rules.approval = Level::Block;
    }
    Ok(config)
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
}
