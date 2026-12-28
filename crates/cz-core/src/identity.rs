//! Checks that a commit carries the right author.

use crate::{message::is_agent_email, Config, Repo};

/// Coding agents that have signed commits as themselves. "claude" alone is a person's name.
const AGENTS: &[&str] = &[
    "claude code",
    "codex",
    "opencode",
    "cursor",
    "cursor agent",
    "copilot",
    "github copilot",
    "aider",
    "gemini",
    "gemini cli",
    "devin",
    "pi",
];

/// Returns why the author is wrong and how to fix it.
pub fn problem(repo: &Repo, config: &Config) -> Result<Option<String>, String> {
    // Resolves the environment, `--author` and every config file, exactly as the commit will.
    let ident = repo.output(&["var", "GIT_AUTHOR_IDENT"])?;
    let (name, rest) = ident.split_once(" <").unwrap_or((&ident, ""));
    let email = rest.split('>').next().unwrap_or_default();
    let expected = remote(repo).and_then(|(owner, project)| {
        let people = &config.identity;
        let exact = people.get(&format!("{owner}/{project}"));
        exact.or_else(|| people.get(&owner))
    });
    let expected = expected.or_else(|| config.identity.get("*"));
    if let Some(person) = expected {
        if person.name == name && person.email.eq_ignore_ascii_case(email) {
            return Ok(None);
        }
        return Ok(Some(format!(
            "author is {name:?}, this repo expects {:?}. Run: git config user.name {:?} && git config user.email {:?}",
            person.name, person.name, person.email
        )));
    }
    let is_agent = AGENTS.contains(&name.to_lowercase().as_str()) || is_agent_email(email);
    Ok(is_agent.then(|| {
        format!("author {name:?} is a coding agent. Set yours: git config user.name \"<name>\" && git config user.email \"<email>\"")
    }))
}

/// Owner and name of the repo that `origin` points to.
fn remote(repo: &Repo) -> Option<(String, String)> {
    parse_remote(&repo.output(&["config", "remote.origin.url"]).ok()?)
}

pub(crate) fn parse_remote(url: &str) -> Option<(String, String)> {
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = path.rsplit(['/', ':']);
    let project = parts.next().filter(|p| !p.is_empty())?;
    let owner = parts.next().filter(|p| !p.is_empty())?;
    Some((owner.into(), project.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_owner_and_name_from_remotes() {
        for url in [
            "git@github.com:a/b.git",
            "https://github.com/a/b",
            "ssh://git@host/a/b.git/",
        ] {
            assert_eq!(parse_remote(url), Some(("a".into(), "b".into())), "{url}");
        }
        assert_eq!(parse_remote("b"), None);
    }
}
