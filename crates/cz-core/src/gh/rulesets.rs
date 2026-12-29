//! Branch rules on GitHub are rulesets. All of them that cover a branch count together.

use super::{call, json as get_json, text};
use crate::{
    host::{Place, Protection, RuleSet, LIMIT},
    protect::Rules,
    Repo,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn names(value: &Value) -> BTreeSet<String> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).map(String::from).collect()
}

fn get(repo: &Repo, path: &str) -> Result<Value, String> {
    get_json(repo, &["api", path])
}

pub(super) fn read(repo: &Repo, place: &Place) -> Result<Protection, String> {
    let slug = &place.slug;
    let info = get(repo, &format!("repos/{slug}"))?;
    let methods = ["merge", "squash", "rebase"].into_iter().filter(|how| {
        // Hidden from people without write access.
        let key = match *how {
            "merge" => "allow_merge_commit",
            "squash" => "allow_squash_merge",
            _ => "allow_rebase_merge",
        };
        info[key] != false
    });
    let list = format!("repos/{slug}/rulesets?includes_parents=true&per_page=100");
    let list = get(repo, &list).map_err(|e| {
        if e.contains("Upgrade to ") {
            format!("GitHub has no branch rules for {slug} on this plan: private repos need a paid one. The local checks still apply. {e}")
        } else {
            e
        }
    })?;
    let mut sets = Vec::new();
    for entry in list.as_array().into_iter().flatten() {
        if entry["target"] == "branch" {
            let path = format!(
                "repos/{slug}/rulesets/{}?includes_parents=true",
                entry["id"]
            );
            sets.push(set(get(repo, &path)?, &place.default_branch));
        }
    }
    Ok(Protection {
        admin: info["permissions"]["admin"] == true,
        methods: methods.map(String::from).collect(),
        sets,
    })
}

fn set(raw: Value, default: &str) -> RuleSet {
    let refs = &raw["conditions"]["ref_name"];
    let branches = |key: &str| {
        let all = refs[key].as_array().into_iter().flatten();
        let all = all.filter_map(Value::as_str).filter_map(|name| match name {
            "~ALL" => Some("**/*"),
            "~DEFAULT_BRANCH" => Some(default),
            _ => name.strip_prefix("refs/heads/"),
        });
        all.map(String::from).collect::<Vec<_>>()
    };
    let mut rules = Rules::default();
    for rule in raw["rules"].as_array().into_iter().flatten() {
        let with = &rule["parameters"];
        match rule["type"].as_str().unwrap_or_default() {
            "deletion" => rules.no_delete = true,
            "non_fast_forward" => rules.no_force = true,
            "required_linear_history" => rules.linear = true,
            "pull_request" => {
                rules.pull_request = true;
                rules.reviews = with["required_approving_review_count"]
                    .as_u64()
                    .unwrap_or(0);
                rules.code_owners = with["require_code_owner_review"] == true;
                if with["allowed_merge_methods"].is_array() {
                    rules.merge = names(&with["allowed_merge_methods"]);
                }
            }
            "required_status_checks" => {
                let all = with["required_status_checks"].as_array();
                let all = all.into_iter().flatten().map(|c| text(c, "context"));
                rules.checks = all.collect();
            }
            _ => {}
        }
    }
    RuleSet {
        branches: branches("include"),
        left_out: branches("exclude"),
        name: text(&raw, "name"),
        source: text(&raw, "source"),
        local: raw["source_type"] == "Repository",
        active: raw["enforcement"] == "active",
        bypass: raw["bypass_actors"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        rules,
        raw,
    }
}

/// Creates the group for one branch pattern, or changes ours. Rules, settings and bypass entries
/// that `Rules` does not know stay as they are.
pub(super) fn write(
    repo: &Repo,
    slug: &str,
    name: &str,
    branch: &str,
    current: Option<&RuleSet>,
    rules: &Rules,
) -> Result<(), String> {
    let raw = current.map_or(&Value::Null, |set| &set.raw);
    let mut include = names(&raw["conditions"]["ref_name"]["include"]);
    include.insert(format!("refs/heads/{branch}"));
    let mut body = json!({
        "name": name,
        "target": "branch",
        "enforcement": "active",
        "conditions": {"ref_name": {"include": include, "exclude": []}},
        "rules": merged(&raw["rules"], rules),
    });
    if raw["bypass_actors"].is_array() {
        body["bypass_actors"] = raw["bypass_actors"].clone();
    }
    let (method, path) = match current {
        Some(set) => ("PUT", format!("repos/{slug}/rulesets/{}", set.raw["id"])),
        None => ("POST", format!("repos/{slug}/rulesets")),
    };
    let args = ["api", "-X", method, &path, "--input", "-"];
    call(repo, &args, &body.to_string(), LIMIT)
        .map(drop)
        .map_err(|e| match e.contains("HTTP 403") || e.contains("HTTP 404") {
            true => format!("{e}. The token needs write access to Administration, or the repo scope if it is a classic one"),
            false => e,
        })
}

fn merged(old: &Value, rules: &Rules) -> Vec<Value> {
    let old = old.as_array().cloned().unwrap_or_default();
    let known = [
        ("deletion", rules.no_delete),
        ("non_fast_forward", rules.no_force),
        ("required_linear_history", rules.linear),
        ("pull_request", rules.pull_request),
        ("required_status_checks", !rules.checks.is_empty()),
    ];
    let is_known = |rule: &Value| known.iter().any(|(kind, _)| rule["type"] == *kind);
    let mut all: Vec<_> = old.iter().filter(|r| !is_known(r)).cloned().collect();
    for (kind, _) in known.iter().filter(|(_, on)| *on) {
        let before = old.iter().find(|r| r["type"] == *kind).cloned();
        let mut rule = before.unwrap_or_else(|| match *kind {
            "pull_request" => json!({"type": kind, "parameters": {
                "dismiss_stale_reviews_on_push": false,
                "require_last_push_approval": false,
                "required_review_thread_resolution": false,
            }}),
            // As with the local check, a new branch may be created without them.
            "required_status_checks" => json!({"type": kind, "parameters": {
                "strict_required_status_checks_policy": false,
                "do_not_enforce_on_create": true,
            }}),
            _ => json!({"type": kind}),
        });
        // The other kinds have no `parameters` in GitHub's API, and naming the key would add a null.
        if *kind == "pull_request" {
            let with = &mut rule["parameters"];
            with["required_approving_review_count"] = json!(rules.reviews);
            with["require_code_owner_review"] = json!(rules.code_owners);
            with["allowed_merge_methods"] = json!(rules.merge);
        } else if *kind == "required_status_checks" {
            let with = &mut rule["parameters"];
            let before = with["required_status_checks"].as_array().cloned();
            // An entry may be tied to the app that has to report it, so it is kept whole.
            let mut checks = before.unwrap_or_default();
            checks.retain(|c| rules.checks.contains(&text(c, "context")));
            for name in &rules.checks {
                if !checks.iter().any(|c| c["context"] == *name) {
                    checks.push(json!({"context": name}));
                }
            }
            with["required_status_checks"] = json!(checks);
        }
        all.push(rule);
    }
    all
}

/// Whether the older kind of branch protection is on for this branch too.
pub(super) fn has_classic(repo: &Repo, slug: &str, branch: &str) -> bool {
    let info = get(repo, &format!("repos/{slug}/branches/{}", encoded(branch)));
    info.is_ok_and(|b| b["protection"]["enabled"] == true)
}

/// How many people can push, counted up to 100. `None` when we may not know.
pub(super) fn people(repo: &Repo, slug: &str) -> Option<usize> {
    let path = format!("repos/{slug}/collaborators?permission=push&per_page=100");
    Some(get(repo, &path).ok()?.as_array()?.len())
}

/// Names of the checks on the latest commit of a branch.
pub(super) fn recent_checks(repo: &Repo, slug: &str, branch: &str) -> Option<BTreeSet<String>> {
    let commit = format!("repos/{slug}/commits/{}", encoded(branch));
    let mut found = BTreeSet::new();
    for page in 1..=5 {
        let runs = get(
            repo,
            &format!("{commit}/check-runs?per_page=100&page={page}"),
        )
        .ok()?;
        let runs = runs["check_runs"].as_array()?.clone();
        found.extend(runs.iter().map(|r| text(r, "name")));
        if runs.len() < 100 {
            break;
        }
    }
    let status = get(repo, &format!("{commit}/status?per_page=100")).ok()?;
    let all = status["statuses"].as_array()?;
    found.extend(all.iter().map(|s| text(s, "context")));
    Some(found)
}

/// A branch name inside a URL path.
fn encoded(branch: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-_.~/".contains(&b);
    let one = |b: u8| match safe(b) {
        true => (b as char).to_string(),
        false => format!("%{b:02X}"),
    };
    branch.bytes().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covers(include: &[&str], exclude: &[&str], branch: &str) -> bool {
        let raw = json!({"conditions": {"ref_name": {"include": include, "exclude": exclude}}});
        set(raw, "main").covers(branch)
    }

    #[test]
    fn r2_a_group_counts_only_when_it_surely_covers_the_branch() {
        for (include, branch) in [
            ("~ALL", "release/*"),
            ("~ALL", "a/b/c"),
            ("~DEFAULT_BRANCH", "main"),
            ("refs/heads/main", "main"),
            ("refs/heads/release/*", "release/1"),
            ("refs/heads/release/*", "release/*"),
            ("refs/heads/release/**/*", "release/a/b"),
        ] {
            assert!(covers(&[include], &[], branch), "{include} {branch}");
        }
        for (include, exclude, branch) in [
            (&["~DEFAULT_BRANCH"][..], &[][..], "dev"),
            (&["refs/heads/release/*"], &[], "release/a/b"),
            (&["refs/heads/release/**"], &[], "release/a/b"),
            (&["refs/heads/m[a]in"], &[], "main"),
            (&["refs/tags/main"], &[], "main"),
            (&["~ALL"], &["refs/heads/main"], "main"),
            (&["~ALL"], &["refs/heads/m[a]in"], "main"),
            (&["~ALL"], &["refs/heads/x"], "release/*"),
            (&[], &[], "main"),
        ] {
            assert!(
                !covers(include, exclude, branch),
                "{include:?} {exclude:?} {branch}"
            );
        }
    }

    #[test]
    fn names_are_safe_in_a_url() {
        assert_eq!(encoded("release/1#a?b"), "release/1%23a%3Fb");
    }
}
