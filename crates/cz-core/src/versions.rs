//! Version numbers, and the files of a project that hold one.

use crate::{git::at, Config, Repo};
use serde_json::Value;
use std::{collections::BTreeSet, fmt, fs, ops::Range, path::PathBuf};
use toml::de::{DeTable, DeValue};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// `rc.1` in `1.0.0-rc.1`, otherwise empty.
    pub pre: String,
}

impl Version {
    /// Reads `1.2.3` or `1.2.3-rc.1`, without a `v`.
    pub fn parse(text: &str) -> Option<Self> {
        let (numbers, pre) = match text.split_once('-') {
            Some((_, "")) => return None,
            Some((numbers, pre)) => (numbers, pre),
            None => (text, ""),
        };
        let word = |w: &str| {
            let plain = w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            !w.is_empty() && plain
        };
        if !pre.is_empty() && !pre.split('.').all(word) {
            return None;
        }
        let mut parts = numbers.split('.').map(|n| {
            let plain = n.chars().all(|c| c.is_ascii_digit());
            let padded = n.len() > 1 && n.starts_with('0');
            n.parse().ok().filter(|_| plain && !padded)
        });
        let version = Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
            pre: pre.into(),
        };
        parts.next().is_none().then_some(version)
    }

    pub fn numbers(&self) -> (u64, u64, u64) {
        (self.major, self.minor, self.patch)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        match self.pre.as_str() {
            "" => Ok(()),
            pre => write!(f, "-{pre}"),
        }
    }
}

/// A tracked file as text, or `None` when git does not track it.
fn tracked(repo: &Repo, name: &str) -> Result<Option<String>, String> {
    if repo.output(&["ls-files", "--", name])?.is_empty() {
        return Ok(None);
    }
    let path = repo.root()?.join(name);
    fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| at(&path, e))
}

fn table<'a>(name: &str, text: &'a str) -> Result<DeTable<'a>, String> {
    let parsed = DeTable::parse(text).map_err(|e| format!("{name}: {}", e.message()))?;
    Ok(parsed.into_inner())
}

fn find<'t, 'a>(table: &'t DeTable<'a>, path: &[&str]) -> Option<&'t toml::Spanned<DeValue<'a>>> {
    let (first, rest) = path.split_first()?;
    let start = table.get(*first)?;
    rest.iter().try_fold(start, |v, key| v.get_ref().get(*key))
}

/// Puts `new` into quoted strings, keeping the quotes and what stands before the number.
fn replace(text: &str, mut spans: Vec<Range<usize>>, old: &str, new: &str) -> String {
    spans.sort_by_key(|s| s.start);
    let mut done = String::new();
    let mut from = 0;
    for span in spans {
        done += &text[from..span.start];
        done += &text[span.clone()].replacen(old, new, 1);
        from = span.end;
    }
    done + &text[from..]
}

/// The version in the project's main manifest, with the name of that file.
pub fn current(repo: &Repo) -> Result<Option<(&'static str, String)>, String> {
    if let Some(text) = tracked(repo, "Cargo.toml")? {
        let toml = table("Cargo.toml", &text)?;
        let shared = find(&toml, &["workspace", "package", "version"]);
        let own = shared.or_else(|| find(&toml, &["package", "version"]));
        if let Some(version) = own.and_then(|v| v.get_ref().as_str()) {
            return Ok(Some(("Cargo.toml", version.into())));
        }
    }
    if let Some(text) = tracked(repo, "package.json")? {
        let json: Value = serde_json::from_str(&text).map_err(|e| format!("package.json: {e}"))?;
        if let Some(version) = json["version"].as_str() {
            return Ok(Some(("package.json", version.into())));
        }
    }
    if let Some(text) = tracked(repo, "pyproject.toml")? {
        let toml = table("pyproject.toml", &text)?;
        if let Some((version, _)) = python(&toml) {
            return Ok(Some(("pyproject.toml", version.into())));
        }
    }
    Ok(None)
}

fn python<'t>(toml: &'t DeTable<'_>) -> Option<(&'t str, Range<usize>)> {
    let own = find(toml, &["project", "version"]);
    let own = own.or_else(|| find(toml, &["tool", "poetry", "version"]))?;
    Some((own.get_ref().as_str()?, own.span()))
}

/// Every version file with its new text. Files that already have the version are left out.
pub fn update(repo: &Repo, config: &Config, new: &str) -> Result<Vec<(PathBuf, String)>, String> {
    let mut files = cargo(repo, new)?;
    files.extend(npm(repo, new)?);
    files.extend(pyproject(repo, new)?);
    let old = current(repo)?.map(|(_, version)| version);
    for name in &config.release.files {
        let text = tracked(repo, name)?.ok_or(format!("{name} is not tracked by git"))?;
        let count = |version: &str| {
            let part = |c: char| c.is_ascii_alphanumeric();
            let hits = text.match_indices(version);
            hits.filter(|(at, _)| {
                !text[..*at].ends_with(|c: char| c.is_ascii_digit() || c == '.')
                    && !text[at + version.len()..].starts_with(part)
            })
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
        };
        if count(new).len() == 1 {
            continue;
        }
        let old = old
            .as_deref()
            .ok_or("no version file names the old version")?;
        let [start] = count(old)[..] else {
            return Err(format!("{name} must contain {old} exactly once"));
        };
        let span = start..start + old.len();
        files.push((name.into(), replace(&text, vec![span], old, new)));
    }
    files.retain(|(name, text)| {
        let same = |old: String| old == *text;
        !tracked(repo, &name.to_string_lossy()).is_ok_and(|old| old.is_some_and(same))
    });
    Ok(files)
}

fn cargo(repo: &Repo, new: &str) -> Result<Vec<(PathBuf, String)>, String> {
    let Some(root) = tracked(repo, "Cargo.toml")? else {
        return Ok(Vec::new());
    };
    let toml = table("Cargo.toml", &root)?;
    let mut names = vec!["Cargo.toml".to_string()];
    let members = find(&toml, &["workspace", "members"]).and_then(|m| m.get_ref().as_array());
    for member in members.into_iter().flatten() {
        let member = member.get_ref().as_str().unwrap_or_default();
        let pattern = format!(":(glob){}/Cargo.toml", member.trim_end_matches('/'));
        let found = repo.output(&["ls-files", "-z", "--", &pattern])?;
        names.extend(
            found
                .split('\0')
                .filter(|n| !n.is_empty())
                .map(String::from),
        );
    }
    let mut texts = Vec::new();
    for name in names {
        texts.push((name.clone(), tracked(repo, &name)?.unwrap_or_default()));
    }
    let mut manifests = Vec::new();
    for (name, text) in &texts {
        manifests.push((name, text, table(name, text)?));
    }
    let own = |t: &DeTable| {
        find(t, &["package", "version"])?
            .get_ref()
            .as_str()
            .map(String::from)
    };
    let shared = find(&toml, &["workspace", "package", "version"]);
    let shared = shared.and_then(|v| v.get_ref().as_str()).map(String::from);
    let Some(old) = shared.or_else(|| manifests.iter().find_map(|(_, _, t)| own(t))) else {
        return Ok(Vec::new());
    };
    // Members with another version have releases of their own.
    let mut crates = BTreeSet::new();
    let mut files = Vec::new();
    for (name, text, toml) in &manifests {
        let mut spans = Vec::new();
        for path in [
            &["package", "version"][..],
            &["workspace", "package", "version"],
        ] {
            let version = find(toml, path);
            let version = version.filter(|v| v.get_ref().as_str() == Some(&old));
            spans.extend(version.map(toml::Spanned::span));
        }
        let version = find(toml, &["package", "version"]);
        if version.is_some_and(|v| v.get_ref().is_table() || v.get_ref().as_str() == Some(&old)) {
            let name = find(toml, &["package", "name"]).and_then(|n| n.get_ref().as_str());
            crates.extend(name.map(String::from));
        }
        for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
            for list in [find(toml, &[kind]), find(toml, &["workspace", kind])] {
                let list = list.and_then(|l| l.get_ref().as_table());
                for (_, dependency) in list.into_iter().flatten() {
                    let dependency = dependency.get_ref();
                    let version = dependency.get("path").and(dependency.get("version"));
                    let same = |v: &str| v.trim_start_matches(['=', '^', '~', ' ']) == old;
                    let version = version.filter(|v| v.get_ref().as_str().is_some_and(same));
                    spans.extend(version.map(toml::Spanned::span));
                }
            }
        }
        files.push((PathBuf::from(name), replace(text, spans, &old, new)));
    }
    files.extend(lock_file(repo, "Cargo.lock", &crates, &old, new)?);
    Ok(files)
}

/// Updates the project's own packages in a `[[package]]` list.
fn lock_file(
    repo: &Repo,
    file: &str,
    names: &BTreeSet<String>,
    old: &str,
    new: &str,
) -> Result<Option<(PathBuf, String)>, String> {
    let Some(text) = tracked(repo, file)? else {
        return Ok(None);
    };
    let toml = table(file, &text)?;
    let mut spans = Vec::new();
    let packages = find(&toml, &["package"]).and_then(|p| p.get_ref().as_array());
    for package in packages.into_iter().flatten().map(toml::Spanned::get_ref) {
        let name = package.get("name").and_then(|n| n.get_ref().as_str());
        let version = package.get("version");
        let is_local = package.get("source").is_none_or(|s| {
            let s = s.get_ref();
            s.get("editable").is_some() || s.get("virtual").is_some()
        });
        if is_local && name.is_some_and(|n| names.contains(n)) {
            let version = version.filter(|v| v.get_ref().as_str() == Some(old));
            spans.extend(version.map(toml::Spanned::span));
        }
        // Cargo writes `name version` when two packages share a name.
        let dependencies = package
            .get("dependencies")
            .and_then(|d| d.get_ref().as_array());
        for dependency in dependencies.into_iter().flatten() {
            let parts = dependency
                .get_ref()
                .as_str()
                .and_then(|d| d.split_once(' '));
            if parts.is_some_and(|(name, version)| names.contains(name) && version == old) {
                spans.push(dependency.span());
            }
        }
    }
    Ok(Some((file.into(), replace(&text, spans, old, new))))
}

fn npm(repo: &Repo, new: &str) -> Result<Vec<(PathBuf, String)>, String> {
    let mut files = Vec::new();
    for (name, places) in [
        ("package.json", &["/version"][..]),
        ("package-lock.json", &["/version", "/packages//version"]),
    ] {
        let Some(mut text) = tracked(repo, name)? else {
            continue;
        };
        for place in places {
            text = set_json(&text, place, new).map_err(|e| format!("{name}: {e}"))?;
        }
        files.push((name.into(), text));
    }
    Ok(files)
}

/// Changes one string in JSON text and leaves every other byte alone.
fn set_json(text: &str, pointer: &str, new: &str) -> Result<String, String> {
    let parse = |text: &str| serde_json::from_str::<Value>(text);
    let mut wanted = parse(text).map_err(|e| e.to_string())?;
    let Some(old) = wanted.pointer_mut(pointer).filter(|v| v.is_string()) else {
        return Ok(text.into());
    };
    if old == new {
        return Ok(text.into());
    }
    let quoted = old.to_string();
    *old = Value::from(new);
    // The right place is the one whose change gives exactly the wanted document. It is near the
    // top in these files, so few places are tried.
    for (at, _) in text.match_indices(&quoted).take(50) {
        let end = at + quoted.len();
        let changed = format!("{}\"{new}\"{}", &text[..at], &text[end..]);
        if parse(&changed).is_ok_and(|found| found == wanted) {
            return Ok(changed);
        }
    }
    Err(format!("could not find {quoted}"))
}

fn pyproject(repo: &Repo, new: &str) -> Result<Vec<(PathBuf, String)>, String> {
    let name = "pyproject.toml";
    let Some(text) = tracked(repo, name)? else {
        return Ok(Vec::new());
    };
    let toml = table(name, &text)?;
    let Some((old, span)) = python(&toml) else {
        return Ok(Vec::new());
    };
    let mut files = vec![(name.into(), replace(&text, vec![span], old, new))];
    let own = find(&toml, &["project", "name"]).and_then(|n| n.get_ref().as_str());
    let names = own.map(String::from).into_iter().collect();
    files.extend(lock_file(repo, "uv.lock", &names, old, new)?);
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_strict() {
        for good in ["0.1.0", "10.20.30", "1.0.0-rc.1"] {
            assert_eq!(Version::parse(good).unwrap().to_string(), good);
        }
        for bad in [
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.2.x",
            "1.2.3-",
            "1.2.3-a..b",
            "+1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn l4_json_keeps_every_other_byte() {
        let text =
            "{ \"dep\": {\"version\":\"1.0.0\"},\n\t\"version\" : \"1.0.0\", \"n\": 1.50 }\n";
        let changed = set_json(text, "/version", "1.1.0").unwrap();
        assert_eq!(changed, text.replace(" : \"1.0.0\"", " : \"1.1.0\""));
        assert_eq!(set_json("{}", "/version", "1.1.0").unwrap(), "{}");
    }
}
