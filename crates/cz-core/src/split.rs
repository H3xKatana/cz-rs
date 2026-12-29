//! Proposes how to split a mixed tree. Code, its tests and its dependencies stay together,
//! because a commit without one of them would not work.

use crate::{Error, Repo};

/// Files for one commit. No type means the caller has to choose.
#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    pub kind: Option<&'static str>,
    pub files: Vec<String>,
}

pub fn propose(repo: &Repo) -> Result<Vec<Group>, Error> {
    let repo = Repo::at(repo.root()?);
    if repo.output(&["diff", "--cached", "--quiet"]).is_err() {
        let why = "some files are staged already, which is a choice. Commit them first, or unstage them: git reset";
        return Err(Error::Other(why.into()));
    }
    let list = [
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ];
    let list = repo.output(&list)?;
    let files = list.split('\0').filter_map(|line| line.get(3..));
    Ok(group(files.map(String::from).collect()))
}

fn is_ci(path: &str) -> bool {
    let folders = [".github/workflows/", ".github/actions/", ".circleci/"];
    folders.iter().any(|f| path.starts_with(f)) || [".gitlab-ci.yml", "Jenkinsfile"].contains(&path)
}

fn is_docs(path: &str) -> bool {
    let ends = [".md", ".mdx", ".rst", ".adoc"];
    path.starts_with("docs/") || ends.iter().any(|e| path.to_lowercase().ends_with(e))
}

fn is_test(path: &str) -> bool {
    path.split('/')
        .any(|part| ["test", "tests", "__tests__"].contains(&part))
}

fn group(files: Vec<String>) -> Vec<Group> {
    let (ci, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| is_ci(f));
    let (mut docs, mut rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|f| is_docs(f));
    if !rest.is_empty() {
        // A changelog entry belongs to the change it describes.
        let (changelog, other) = docs.into_iter().partition(|f| f.ends_with("CHANGELOG.md"));
        docs = other;
        rest.extend::<Vec<_>>(changelog);
    }
    let kind = rest.iter().all(|f| is_test(f)).then_some("test");
    let groups = [(Some("ci"), ci), (Some("docs"), docs), (kind, rest)];
    let groups = groups.into_iter().filter(|(_, files)| !files.is_empty());
    groups.map(|(kind, files)| Group { kind, files }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f25_groups_are_few_and_keep_code_with_its_tests() {
        let files = [
            "src/a.rs",
            "tests/a.rs",
            "Cargo.toml",
            "CHANGELOG.md",
            "README.md",
            "docs/x.svg",
            ".github/workflows/ci.yml",
        ];
        let groups = group(files.map(String::from).into());
        let kinds: Vec<_> = groups.iter().map(|g| g.kind).collect();
        assert_eq!(kinds, [Some("ci"), Some("docs"), None]);
        assert_eq!(groups[1].files, ["README.md", "docs/x.svg"]);
        assert_eq!(
            groups[2].files,
            ["src/a.rs", "tests/a.rs", "Cargo.toml", "CHANGELOG.md"]
        );
        let tests = group(vec!["tests/a.rs".into()]);
        assert_eq!(tests[0].kind, Some("test"));
        assert_eq!(group(vec!["CHANGELOG.md".into()])[0].kind, Some("docs"));
    }
}
