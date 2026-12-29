//! A short view of a change: summary first, limited, without generated files.

use crate::{host, Error, Repo};
use std::{
    fmt::Write,
    io::{BufRead, BufReader, Read},
};

const MAX_FILES: usize = 40;
const MAX_WIDTH: usize = 300;

pub(crate) struct Changed {
    pub path: String,
    /// `None` for binary files.
    pub lines: Option<(usize, usize)>,
    pub generated: bool,
}

/// Files in `diff`, a `git diff` or `git show` command without output options.
pub(crate) fn changed(
    repo: &Repo,
    diff: &[&str],
    paths: &[String],
) -> Result<Vec<Changed>, String> {
    let paths: Vec<_> = paths.iter().map(String::as_str).collect();
    let list = repo.output(&[diff, &["--numstat", "-z", "--"], &paths].concat())?;
    let mut files = Vec::new();
    let mut fields = list.split('\0');
    while let Some(field) = fields.next() {
        let mut parts = field.trim_start().splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        // A rename has an empty path here, then the old and the new name.
        let path = match path {
            "" => fields.nth(1).unwrap_or_default(),
            path => path,
        };
        files.push(Changed {
            path: path.into(),
            lines: added.parse().ok().zip(removed.parse().ok()),
            generated: is_generated(path),
        });
    }
    mark(repo, &mut files)?;
    Ok(files)
}

fn is_generated(path: &str) -> bool {
    const NAMES: &[&str] = &[
        "Cargo.lock",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lock",
        "bun.lockb",
        "poetry.lock",
        "uv.lock",
        "Pipfile.lock",
        "Gemfile.lock",
        "composer.lock",
        "go.sum",
        "flake.lock",
    ];
    const ENDINGS: &[&str] = &[".min.js", ".min.css", ".map", ".snap", ".pb.go", "_pb2.py"];
    const FOLDERS: &[&str] = &["node_modules", "vendor", "dist", "__snapshots__"];
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or(path);
    NAMES.contains(&name)
        || ENDINGS.iter().any(|e| name.ends_with(e))
        || parts.any(|folder| FOLDERS.contains(&folder))
}

/// Lets `linguist-generated` in `.gitattributes` decide, as GitHub does.
fn mark(repo: &Repo, files: &mut [Changed]) -> Result<(), String> {
    let root = Repo::at(repo.root()?);
    for files in files.chunks_mut(200) {
        let ask = ["check-attr", "-z", "linguist-generated", "--"];
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        let answer = root.output(&[&ask[..], &paths].concat())?;
        let values = answer.split('\0').skip(2).step_by(3);
        let answers: Vec<_> = values.map(String::from).collect();
        for (file, value) in files.iter_mut().zip(answers) {
            match value.as_str() {
                "set" | "true" => file.generated = true,
                "unset" | "false" => file.generated = false,
                _ => {}
            }
        }
    }
    Ok(())
}

/// Added and removed lines, without generated files.
pub(crate) fn size(files: &[Changed]) -> usize {
    let counted = files.iter().filter(|f| !f.generated);
    counted.filter_map(|f| f.lines).map(|(a, r)| a + r).sum()
}

/// Describes a commit, a range such as `a..b`, or without `rev` all uncommitted changes.
pub fn brief(
    repo: &Repo,
    rev: Option<&str>,
    paths: &[String],
    limit: usize,
) -> Result<String, Error> {
    if rev.is_some_and(|r| r.starts_with('-')) {
        return Err("give a commit or a range such as main..HEAD"
            .to_string()
            .into());
    }
    let mut text = String::new();
    let safe = ["--no-ext-diff", "--no-textconv", "--no-color"];
    let command = match rev {
        Some(rev) if !rev.contains("..") => {
            let about = repo.output(&["show", "-s", "--format=%h %an: %s", rev, "--"])?;
            let _ = writeln!(text, "{}", host::line(&about, MAX_WIDTH));
            vec!["show", "--format=", "--diff-merges=first-parent", rev]
        }
        rev => vec!["diff", rev.unwrap_or("HEAD")],
    };
    let command = [&command[..], &safe].concat();
    let files = changed(repo, &command, paths)?;
    let total = |pick: fn(&(usize, usize)) -> usize| -> usize {
        files
            .iter()
            .filter_map(|f| f.lines.as_ref())
            .map(pick)
            .sum()
    };
    let (added, removed) = (total(|l| l.0), total(|l| l.1));
    let _ = writeln!(
        text,
        "{}, +{added} -{removed}",
        host::count(files.len(), "file")
    );
    for file in files.iter().take(MAX_FILES) {
        let path = host::line(&file.path, MAX_WIDTH);
        let _ = match file.lines {
            _ if file.generated => writeln!(text, "{path} (generated, not shown)"),
            Some((added, removed)) => writeln!(text, "{path} +{added} -{removed}"),
            None => writeln!(text, "{path} (binary)"),
        };
    }
    if files.len() > MAX_FILES {
        let _ = writeln!(text, "and {} more files", files.len() - MAX_FILES);
    }
    let shown = files.iter().filter(|f| !f.generated && f.lines.is_some());
    // Enough files to reach any sensible limit, and few enough for one command line.
    let shown: Vec<_> = shown
        .take(200)
        .map(|f| format!(":(top,literal){}", f.path))
        .collect();
    if shown.is_empty() || limit == 0 {
        return Ok(text);
    }
    let shown: Vec<_> = shown.iter().map(String::as_str).collect();
    let mut child = repo.stream(&[&command[..], &["--"], &shown].concat())?;
    let mut input = BufReader::new(child.stdout.take().expect("stdout is piped"));
    text.push('\n');
    let (mut buffer, mut lines, mut width) = (Vec::new(), 0, 0);
    let mut cut = false;
    loop {
        buffer.clear();
        let read = input
            .by_ref()
            .take(64 * 1024)
            .read_until(b'\n', &mut buffer);
        if read.map_err(|e| e.to_string())? == 0 {
            break;
        }
        if lines == limit {
            cut = true;
            break;
        }
        // A very long line arrives in pieces; only its start is shown.
        let ends = buffer.last() == Some(&b'\n');
        if width == 0 {
            let line = String::from_utf8_lossy(&buffer);
            let line = line.trim_end();
            text.extend(
                line.chars()
                    .take(MAX_WIDTH)
                    .filter(|c| *c == '\t' || !c.is_control()),
            );
            text.push('\n');
        }
        width = if ends { 0 } else { 1 };
        lines += usize::from(ends);
    }
    if cut {
        let _ = child.kill();
        let _ = writeln!(
            text,
            "[cut after {limit} lines. Narrow it with -- <path>, or raise --limit]"
        );
    }
    let _ = child.wait();
    Ok(text)
}
