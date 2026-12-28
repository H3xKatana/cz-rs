use crate::Repo;
use serde::Deserialize;
use std::{collections::BTreeMap, env, fs, path::PathBuf};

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
}

const DEFAULTS: &str = r#"
scopes = []
max_header = 72
strip_ai_trailers = true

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
pub fn load(repo: &Repo) -> Result<Config, String> {
    let user = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("cz/config.toml"));
    let project = repo.root().ok().map(|d| d.join("cz.toml"));
    let mut layers = Vec::new();
    for path in [user, project].into_iter().flatten() {
        match fs::read_to_string(&path) {
            Ok(text) => layers.push((path.display().to_string(), text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(crate::git::at(&path, e)),
        }
    }
    from_layers(&layers)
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
