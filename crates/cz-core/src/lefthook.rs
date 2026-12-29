//! Keeps an existing lefthook setup working behind our hooks, and turns one into jobs.

use crate::{
    git::at,
    jobs::{self, Job},
    setup, Error, Repo,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const GET_IT: &str = "https://lefthook.dev/install/";
/// Set while lefthook runs, in case one of its jobs calls our hook again.
const INSIDE: &str = "CZ_RS_LEFTHOOK";

/// Recorded with the accepted jobs when setup found lefthook's hooks, so the user chose it. Hooks
/// that lefthook writes later, by itself or from an npm install, do not count.
pub(crate) const CAME_FIRST: &str = "lefthook: its hooks were here before cz-rs";

fn skipped(hook: &str) -> String {
    format!("skipped lefthook: its {hook} jobs did not run, because it is not installed. Get it: {GET_IT} or move its jobs here: cz-rs import\n")
}

/// Every file name lefthook reads, its personal `-local` files included.
pub(crate) fn config_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for base in ["lefthook", ".lefthook", ".config/lefthook"] {
        for part in ["", "-local"] {
            for kind in ["yml", "yaml", "toml", "json", "jsonc"] {
                files.push(root.join(format!("{base}{part}.{kind}")));
            }
        }
    }
    files.retain(|f| f.is_file());
    files
}

/// Whether a lefthook file here mentions this hook.
pub(crate) fn uses(repo: &Repo, hook: &str) -> bool {
    let names = |file: &PathBuf| fs::read_to_string(file).is_ok_and(|text| text.contains(hook));
    let root = repo.root();
    root.is_ok_and(|root| config_files(&root).iter().any(names))
}

/// Whether our hook has to call lefthook here.
fn applies(repo: &Repo, root: &Path) -> bool {
    let off = env::var("LEFTHOOK").is_ok_and(|v| v == "0" || v == "false");
    let ours = |(name, _): &(&str, &str)| setup::runs_ours(repo, name).unwrap_or(false);
    !off && env::var_os(INSIDE).is_none()
        && !config_files(root).is_empty()
        && setup::ALL_HOOKS.iter().any(ours)
}

/// The program, where the user's shell or npm has it. The one from npm belongs to the repo.
fn find(root: &Path) -> Option<PathBuf> {
    let npm = root.join("node_modules/.bin/lefthook");
    chosen()
        .or_else(|| setup::find("lefthook"))
        .or_else(|| npm.is_file().then_some(npm))
}

fn chosen() -> Option<PathBuf> {
    let set = env::var_os("LEFTHOOK_BIN").map(PathBuf::from);
    set.filter(|p| p.is_file())
}

/// The program, unless it is a file of the repo: that one needs trust first.
fn find_outside(root: &Path) -> Option<PathBuf> {
    let inside = |path: &PathBuf| {
        let real = |p: &Path| fs::canonicalize(p).unwrap_or_default();
        let path = std::path::absolute(path).unwrap_or_default();
        path.starts_with(root) || real(&path).starts_with(real(root))
    };
    chosen().or_else(|| setup::find("lefthook").filter(|path| !inside(path)))
}

/// What a person has to accept before we start lefthook. `None` when it does not run here, or
/// when its own hooks were installed: then the user made that choice before us.
pub(crate) fn terms(repo: &Repo) -> Result<Option<String>, String> {
    let root = repo.root()?;
    if !applies(repo, &root) || jobs::accepted(repo)?.contains(CAME_FIRST) {
        return Ok(None);
    }
    let saved = |(hook, _): &(&str, &str)| setup::saved_hook(repo, hook).is_ok_and(|p| p.is_file());
    if find(&root).is_none() && !setup::ALL_HOOKS.iter().any(saved) {
        return Ok(None);
    }
    question(repo, &root).map(Some)
}

fn question(repo: &Repo, root: &Path) -> Result<String, String> {
    let mut text = String::from("lefthook: every job in");
    for file in config_files(root) {
        let name = file.strip_prefix(root).unwrap_or(&file).display();
        let id = repo.output(&["hash-object", "--", &file.to_string_lossy()])?;
        text += &format!(" {name} (version {})", &id[..12.min(id.len())]);
    }
    Ok(text)
}

/// Runs the hook as lefthook does, after our own checks. False when it failed.
pub fn run(
    repo: &Repo,
    hook: &str,
    args: &[OsString],
    input: &str,
    show: &mut dyn FnMut(&[u8]),
) -> Result<bool, Error> {
    let root = repo.root()?;
    if !applies(repo, &root) {
        return Ok(true);
    }
    // lefthook's own hook knows how the project installs it: npm, gem, go, mise and more.
    let saved = setup::saved_hook(repo, hook)?;
    let (program, first): (_, &[&str]) = match find(&root) {
        _ if saved.is_file() => (saved, &[]),
        Some(program) => (program, &["run", hook]),
        None => {
            if uses(repo, hook) {
                show(skipped(hook).as_bytes());
            }
            return Ok(true);
        }
    };
    let failed = |e: std::io::Error| at(&program, e);
    let mut child = Command::new(&program)
        .args(first)
        .args(args)
        .current_dir(&root)
        .env(INSIDE, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    let mut output = child.stdout.take().expect("stdout is piped");
    let mut part = [0; 4096];
    while let Ok(n @ 1..) = output.read(&mut part) {
        let text = &part[..n];
        // Its hook says this, and lets the commit pass.
        if text.starts_with(b"Can't find lefthook in PATH") {
            show(skipped(hook).as_bytes());
        } else {
            show(text);
        }
    }
    let passed = child.wait().map_err(failed)?.success();
    // After a change of its configuration, lefthook writes its hooks again, over ours.
    setup::take_over(repo)?;
    Ok(passed)
}

// Import

/// What became of a lefthook configuration.
pub struct Import {
    /// Jobs for `cz-rs.toml`.
    pub jobs: String,
    /// Where something was left out, and what.
    pub left: Vec<String>,
}

/// Translates a lefthook configuration. Changes nothing.
/// `lefthook dump` reads every format and merges all files. Without lefthook, only TOML and
/// JSON can be read here.
pub fn import(repo: &Repo, file: Option<&Path>) -> Result<Import, Error> {
    let root = repo.root()?;
    let dump = |program: PathBuf| {
        let out = Command::new(&program)
            .args(["dump", "--format", "json"])
            .current_dir(&root)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| at(&program, e))?;
        match out.status.success() {
            true => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
            false => Err(format!(
                "lefthook dump failed: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )),
        }
    };
    let files = config_files(&root);
    let accepted = jobs::accepted(repo)?;
    let trusted = accepted.contains(CAME_FIRST) || accepted.contains(&question(repo, &root)?);
    let program = match trusted {
        true => find(&root),
        false => find_outside(&root),
    };
    let (text, merged) = match (file, program, files.as_slice()) {
        (Some(file), _, _) => (fs::read_to_string(file).map_err(|e| at(file, e))?, false),
        (None, _, []) => {
            return Err(Error::Other("no lefthook configuration here".into()));
        }
        (None, Some(program), _) => (dump(program)?, true),
        (None, None, [one]) if one.extension().is_some_and(|e| e == "json" || e == "toml") => {
            (fs::read_to_string(one).map_err(|e| at(one, e))?, false)
        }
        _ if find(&root).is_some() => {
            let why = "the lefthook here is a file of this repo, and runs only after you accepted it. Run: cz-rs setup, then: cz-rs approve";
            return Err(Error::Other(why.into()));
        }
        _ => {
            let why = format!("only lefthook itself can read this configuration. Get it: {GET_IT} or give me a file with the output of: lefthook dump --format json");
            return Err(Error::Other(why));
        }
    };
    let config: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(json) => toml::from_str(&text).map_err(|_| {
            let why = "is neither JSON nor TOML. For YAML, give me the output of: lefthook dump --format json";
            format!("the lefthook configuration {why} ({json})")
        })?,
    };
    translate(&config, merged)
}

/// The settings a group hands down to its jobs.
#[derive(Clone, Default)]
struct Scope {
    root: String,
    glob: Vec<String>,
    exclude: Vec<String>,
    env: BTreeMap<String, String>,
    skip: Vec<Value>,
}

struct Translator {
    jobs: toml::Table,
    left: Vec<String>,
    /// `*` stops at a slash, as in `doublestar`.
    strict_globs: bool,
    scripts: String,
}

fn translate(config: &Value, merged: bool) -> Result<Import, Error> {
    let entries = config.as_object().ok_or("lefthook: no table".to_string())?;
    let word = |key: &str| entries.get(key).and_then(Value::as_str);
    let mut to = Translator {
        jobs: toml::Table::new(),
        left: Vec::new(),
        strict_globs: word("glob_matcher") == Some("doublestar"),
        scripts: word("source_dir")
            .unwrap_or(".lefthook")
            .trim_end_matches('/')
            .into(),
    };
    for (key, value) in entries {
        let is_hook = ["jobs", "commands", "scripts"]
            .iter()
            .any(|k| value.get(k).is_some());
        match key.as_str() {
            "pre-commit" | "commit-msg" | "pre-push" => to.hook(key, value),
            "$schema" | "glob_matcher" | "source_dir" => {}
            // `lefthook dump` holds what they bring in.
            "extends" | "remotes" if merged => {}
            _ if is_hook => to
                .left
                .push(format!("{key}: cz-rs has no jobs for this hook")),
            _ => to.left.push(key.clone()),
        }
    }
    let jobs = toml::Table::from_iter([("jobs".to_string(), toml::Value::Table(to.jobs))]);
    let jobs = toml::to_string(&jobs).map_err(|e| e.to_string())?;
    Ok(Import {
        jobs,
        left: to.left,
    })
}

/// One text or a list of them.
fn texts(value: &Value) -> Vec<String> {
    let list = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    let text = |v: &Value| v.as_str().filter(|t| !t.is_empty()).map(String::from);
    list.iter().filter_map(text).collect()
}

fn is_unset(value: &Value) -> bool {
    matches!(value, Value::Null | Value::Bool(false))
}

impl Translator {
    fn hook(&mut self, hook: &str, value: &Value) {
        let Some(entries) = value.as_object() else {
            return;
        };
        let mut scope = Scope::default();
        let (mut count, mut in_order) = (0, true);
        for (key, value) in entries {
            match key.as_str() {
                _ if is_unset(value) => {}
                "exclude" => scope.exclude = texts(value),
                "skip" => scope.skip.push(value.clone()),
                "parallel" => in_order = false,
                "jobs" => count += value.as_array().map_or(0, Vec::len),
                "commands" | "scripts" => count += value.as_object().map_or(0, |o| o.len()),
                _ => self.left.push(format!("{hook}: {key}")),
            }
        }
        if in_order && count > 1 {
            let how = "lefthook runs these jobs in order, cz-rs runs those with `fix` first and the others side by side";
            self.left.push(format!("{hook}: {how}"));
        }
        let items = |key: &str| entries.get(key).and_then(Value::as_object);
        for (name, job) in items("scripts").into_iter().flatten() {
            self.job(hook, name, job, &scope, Some(name));
        }
        for (name, job) in items("commands").into_iter().flatten() {
            self.job(hook, name, job, &scope, None);
        }
        self.list(hook, value, &scope);
    }

    fn list(&mut self, hook: &str, value: &Value, scope: &Scope) {
        for job in value["jobs"].as_array().into_iter().flatten() {
            let text = |key: &str| job[key].as_str().filter(|t| !t.is_empty());
            let first = |line: &str| line.split_whitespace().next().unwrap_or("job").to_string();
            let name = text("name").map(String::from);
            let name = name.or_else(|| text("run").or(text("script")).map(first));
            self.job(
                hook,
                &name.unwrap_or("job".into()),
                job,
                scope,
                text("script"),
            );
        }
    }

    fn job(&mut self, hook: &str, name: &str, job: &Value, scope: &Scope, script: Option<&str>) {
        let place = format!("{hook} {name}");
        let mut scope = scope.clone();
        let mut fix = false;
        let mut timeout = None;
        for (key, value) in job.as_object().into_iter().flatten() {
            match key.as_str() {
                _ if is_unset(value) => {}
                "name" | "run" | "script" | "runner" | "args" | "group" => {}
                "root" => scope.root = value.as_str().unwrap_or_default().trim_matches('/').into(),
                "glob" => scope.glob.extend(texts(value)),
                "exclude" => scope.exclude.extend(texts(value)),
                "skip" => scope.skip.push(value.clone()),
                "env" => {
                    let entries = value.as_object().into_iter().flatten();
                    let text = |v: &Value| v.as_str().map_or(v.to_string(), String::from);
                    scope.env.extend(entries.map(|(k, v)| (k.clone(), text(v))));
                }
                "stage_fixed" if hook == "pre-commit" => fix = true,
                "timeout" => match seconds(value) {
                    Some(s) => timeout = Some(s),
                    None => self.left.push(format!("{place}: timeout")),
                },
                _ => self.left.push(format!("{place}: {key}")),
            }
        }
        if let Some(group) = job.get("group").filter(|g| g.is_object()) {
            if let Some(root) = group["root"].as_str() {
                scope.root = root.trim_matches('/').into();
            }
            if group["piped"] == true {
                self.left.push(format!("{place}: piped"));
            }
            return self.list(hook, group, &scope);
        }
        let mut skip = Vec::new();
        for value in &scope.skip {
            for value in value
                .as_array()
                .map_or(std::slice::from_ref(value), Vec::as_slice)
            {
                match value {
                    Value::Bool(true) => skip.push("always"),
                    Value::String(s) if s == "merge" => skip.push("merge"),
                    Value::String(s) if s == "rebase" => skip.push("rebase"),
                    _ => self.left.push(format!("{place}: skip {value}")),
                }
            }
        }
        let run = match self.command(hook, job, &scope, script) {
            Ok(run) => run,
            Err(why) => return self.left.push(format!("{place}: whole job, {why}")),
        };
        let mut new = toml::Table::new();
        new.insert("run".into(), run.into());
        if hook != "pre-commit" {
            new.insert("on".into(), hook.into());
        }
        let files = self.patterns(&scope);
        match hook {
            _ if files.is_empty() => {}
            "commit-msg" => self.left.push(format!("{place}: glob")),
            _ => {
                new.insert("files".into(), files.into());
            }
        }
        if fix {
            new.insert("fix".into(), true.into());
        }
        if !skip.is_empty() {
            new.insert("skip".into(), skip.into());
        }
        if let Some(timeout) = timeout {
            new.insert("timeout".into(), timeout.into());
        }
        let fits = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let slug: String = name
            .chars()
            .map(|c| if fits(c) { c } else { '-' })
            .collect();
        let slug = match slug.trim_matches('-') {
            "" => "job",
            slug => slug,
        };
        let mut free = slug.to_string();
        let mut number = 2;
        while self.jobs.contains_key(&free) || setup::ALL_HOOKS.iter().any(|(h, _)| *h == free) {
            free = format!("{slug}-{number}");
            number += 1;
        }
        // The last word: a translation that our own rules refuse is named, not written.
        let checked = Job::deserialize(new.clone()).map_err(|e| e.message().to_string());
        let checked = checked.and_then(|job| jobs::validate(&[(free.clone(), job)].into()));
        match checked {
            Ok(()) => drop(self.jobs.insert(free, new.into())),
            Err(why) => self.left.push(format!("{place}: whole job, {why}")),
        }
    }

    fn command(
        &self,
        hook: &str,
        job: &Value,
        scope: &Scope,
        script: Option<&str>,
    ) -> Result<String, String> {
        let text = |key: &str| job[key].as_str().unwrap_or_default();
        let mut run = match script {
            None => text("run").to_string(),
            Some(script) => format!("{} {}/{hook}/{script}", text("runner"), self.scripts),
        };
        let mut run_args = text("args");
        // A script gets what git gave the hook.
        if script.is_some() && run_args.is_empty() && hook == "commit-msg" {
            run_args = "{1}";
        }
        run = format!("{run} {run_args}").trim().to_string();
        // `{files}` is a name of ours too, so theirs is looked for first.
        for theirs in [
            "{files}",
            "{all_files}",
            "{lefthook_job_name}",
            "{0}",
            "{1}",
            "{2}",
            "{staged_files}",
            "{push_files}",
        ] {
            let ours = match (hook, theirs) {
                ("pre-commit", "{staged_files}") | ("pre-push", "{push_files}") => "{files}",
                ("commit-msg", "{1}") => "{message}",
                _ if run.contains(theirs) => return Err(format!("it uses {theirs}")),
                _ => continue,
            };
            run = run.replace(theirs, ours);
        }
        if !scope.root.is_empty() {
            if run.contains("{files}") {
                return Err("`root` with file names has no counterpart".into());
            }
            run = format!("cd {} && {run}", quote(&scope.root));
        }
        // lefthook expands variables in values.
        let env = scope.env.iter().map(|(k, v)| {
            let value = v
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('`', "\\`");
            format!("export {k}=\"{value}\"\n")
        });
        Ok(env.collect::<String>() + &run)
    }

    fn patterns(&self, scope: &Scope) -> Vec<String> {
        let base = match scope.root.as_str() {
            "" => String::new(),
            root => format!("{root}/"),
        };
        let mut patterns = Vec::new();
        for (list, plain, strict) in [
            (&scope.glob, "", ":(glob)"),
            (&scope.exclude, ":!", ":(exclude,glob)"),
        ] {
            let mark = if self.strict_globs { strict } else { plain };
            for pattern in list.iter().flat_map(|p| braces(p)) {
                // Patterns start at the top of the repo in lefthook too, but `*` crosses folders,
                // so under a root only those without a folder of their own need it.
                let inside = plain.is_empty() && !base.is_empty();
                let short = match pattern.strip_prefix("**/") {
                    Some(rest) if inside && !self.strict_globs => rest,
                    _ => &pattern,
                };
                patterns.push(
                    match inside && (!short.contains('/') || short.starts_with("**")) {
                        true => format!("{mark}{base}{short}"),
                        false => format!("{mark}{pattern}"),
                    },
                );
            }
        }
        if scope.glob.is_empty() && !base.is_empty() {
            patterns.insert(0, base);
        }
        patterns
    }
}

/// `*.{js,ts}` as `*.js` and `*.ts`.
fn braces(pattern: &str) -> Vec<String> {
    let whole = || vec![pattern.to_string()];
    let Some(end) = pattern.find('}') else {
        return whole();
    };
    // The innermost pair, so nested ones resolve in the next round.
    let Some(start) = pattern[..end].rfind('{') else {
        return whole();
    };
    let options = pattern[start + 1..end].split(',');
    let mut all: Vec<_> = options
        .flat_map(|o| braces(&format!("{}{o}{}", &pattern[..start], &pattern[end + 1..])))
        .collect();
    all.sort();
    all.dedup();
    all
}

pub(crate) fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// A number of nanoseconds from `lefthook dump`, or a text such as `1m30s`.
fn seconds(value: &Value) -> Option<i64> {
    let nanos = match value.as_str() {
        None => value.as_f64()?,
        Some(text) => {
            let mut rest = text;
            let mut sum = 0.0;
            while !rest.is_empty() {
                let split = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
                let number: f64 = rest[..split].parse().ok()?;
                rest = &rest[split..];
                let units = [("ms", 1e6), ("h", 3.6e12), ("m", 6e10), ("s", 1e9)];
                let (unit, size) = units.into_iter().find(|(u, _)| rest.starts_with(u))?;
                sum += number * size;
                rest = &rest[unit.len()..];
            }
            sum
        }
    };
    Some((nanos / 1e9).ceil().max(1.0) as i64)
}
