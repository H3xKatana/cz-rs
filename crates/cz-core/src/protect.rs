//! Branch protection from `cz-rs.toml`: checked before a push, compared with the server, and applied
//! to it when a person agrees. The local check prevents mistakes. Only the server can enforce.

use crate::{
    approve::{self, Person},
    commit, config,
    guard::Push,
    host::{self, count, line, Host, Place, Protection, RuleSet},
    metrics::Rule,
    owners::{self, matches, some, Owners},
    Config, Error, Finding, Level, Repo,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const METHODS: [&str; 3] = ["merge", "rebase", "squash"];
/// Longer pushes from an agent are left to the git hook.
const MAX_REFS: usize = 100;

/// What the file says about the branches of one name or pattern. Force pushes and deletion are
/// always refused there. A setting that is absent says nothing.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Branch {
    pub pull_request: Option<bool>,
    pub reviews: Option<u64>,
    pub code_owners: Option<bool>,
    pub checks: Option<Vec<String>>,
    pub linear: Option<bool>,
    pub merge: Option<Vec<String>>,
}

/// Branch names and patterns, with their rules.
pub type Branches = BTreeMap<String, Branch>;

impl Branch {
    /// The settings that only make sense for a pull request.
    fn needs_pull_request(&self) -> bool {
        self.reviews.is_some_and(|n| n > 0)
            || self.code_owners == Some(true)
            || self.merge.is_some()
    }
}

pub(crate) fn validate(branches: &Branches) -> Result<(), String> {
    for (name, branch) in branches {
        let bad = |why: &str| Err(format!("[protect.{name:?}] {why}"));
        let parts: Vec<_> = name.split('/').collect();
        let odd = |c: char| c.is_whitespace() || c.is_control() || "[]\\~^:{}".contains(c);
        if name.contains(odd) || parts.contains(&"") || name.starts_with(['-', '+']) {
            return bad("is not a branch name or a pattern with * and ?");
        }
        let (last, folders) = parts.split_last().expect("split gives at least one part");
        if last.contains("**") || folders.iter().any(|p| p.contains("**") && *p != "**") {
            return bad("uses ** in a way GitHub reads as *. Write it as a folder: release/**/*");
        }
        if branch.pull_request == Some(false) && branch.needs_pull_request() {
            return bad("has pull_request = false, but reviews, code_owners and merge need one");
        }
        if branch.reviews.is_some_and(|n| n > 10) {
            return bad("asks for more than 10 reviews, the most GitHub accepts");
        }
        if let Some(merge) = &branch.merge {
            if merge.is_empty() || merge.iter().any(|m| !METHODS.contains(&m.as_str())) {
                return bad("needs at least one merge method of merge, rebase, squash");
            }
            if branch.linear == Some(true) && merge.iter().all(|m| m == "merge") {
                return bad("allows only merge commits, which linear history refuses");
            }
        }
    }
    Ok(())
}

/// A branch pattern as the file means it: `*` stops at `/`, and `**` crosses it only before a `/`.
fn fits_branch(pattern: &str, branch: &str) -> bool {
    let mut parts: Vec<_> = pattern.split('/').collect();
    if let Some(last) = parts.last_mut().filter(|p| **p == "**") {
        *last = "*";
    }
    matches(&parts, &branch.split('/').collect::<Vec<_>>(), false)
}

impl RuleSet {
    /// Whether it surely applies to every branch that this name or pattern stands for.
    pub(crate) fn covers(&self, branch: &str) -> bool {
        let literal = !branch.contains(['*', '?']);
        let hit = |pattern: &String| {
            pattern == branch || pattern == "**/*" || (literal && fits_branch(pattern, branch))
        };
        let clear = |pattern: &String| literal && !pattern.contains('[') && !hit(pattern);
        self.branches.iter().any(hit) && self.left_out.iter().all(clear)
    }
}

/// Everything in force for a branch, on one side.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rules {
    pub no_force: bool,
    pub no_delete: bool,
    pub pull_request: bool,
    pub reviews: u64,
    pub code_owners: bool,
    pub checks: BTreeSet<String>,
    pub linear: bool,
    /// Methods that are allowed.
    pub merge: BTreeSet<String>,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            no_force: false,
            no_delete: false,
            pull_request: false,
            reviews: 0,
            code_owners: false,
            checks: BTreeSet::new(),
            linear: false,
            merge: METHODS.map(String::from).into(),
        }
    }
}

impl Rules {
    /// These rules after the file had its say. What it does not mention stays.
    fn after(&self, file: &Branch) -> Self {
        let mut rules = self.clone();
        rules.no_force = true;
        rules.no_delete = true;
        rules.pull_request = file
            .pull_request
            .unwrap_or(self.pull_request || file.needs_pull_request());
        if rules.pull_request {
            rules.reviews = file.reviews.unwrap_or(self.reviews);
            rules.code_owners = file.code_owners.unwrap_or(self.code_owners);
            if let Some(merge) = &file.merge {
                rules.merge = merge.iter().cloned().collect();
            }
        } else {
            let none = Self::default();
            (rules.reviews, rules.code_owners, rules.merge) = (0, false, none.merge);
        }
        if let Some(checks) = &file.checks {
            rules.checks = checks.iter().cloned().collect();
        }
        rules.linear = file.linear.unwrap_or(self.linear);
        rules
    }

    /// Both at once: the stricter one counts, as on GitHub.
    fn and(&self, other: &Self) -> Self {
        Self {
            no_force: self.no_force || other.no_force,
            no_delete: self.no_delete || other.no_delete,
            pull_request: self.pull_request || other.pull_request,
            reviews: self.reviews.max(other.reviews),
            code_owners: self.code_owners || other.code_owners,
            checks: &self.checks | &other.checks,
            linear: self.linear || other.linear,
            merge: &self.merge & &other.merge,
        }
    }

    /// What `to` adds, and what it gives up.
    fn changes(&self, to: &Self) -> (Vec<String>, Vec<String>) {
        let (mut more, mut less) = (Vec::new(), Vec::new());
        for (before, after, name) in [
            (self.no_force, to.no_force, "no force push"),
            (self.no_delete, to.no_delete, "no deletion"),
            (self.pull_request, to.pull_request, "pull request required"),
            (self.code_owners, to.code_owners, "code owner review"),
            (self.linear, to.linear, "linear history"),
        ] {
            match (before, after) {
                (false, true) => more.push(name.to_string()),
                (true, false) => less.push(name.to_string()),
                _ => {}
            }
        }
        if self.reviews != to.reviews {
            let list = if to.reviews > self.reviews {
                &mut more
            } else {
                &mut less
            };
            list.push(format!("reviews {} -> {}", self.reviews, to.reviews));
        }
        let quoted = |name: &String| format!("check {:?}", line(name, 100));
        more.extend(to.checks.difference(&self.checks).map(quoted));
        less.extend(self.checks.difference(&to.checks).map(quoted));
        let merge = |a: &Self, b: &Self| {
            let names: Vec<_> = a.merge.difference(&b.merge).cloned().collect();
            (!names.is_empty()).then(|| format!("no merge by {}", names.join(" or ")))
        };
        more.extend(merge(self, to));
        less.extend(merge(to, self));
        (more, less)
    }
}

/// The rules for one branch here: the repo's file and the user's own together.
fn local(config: &Config, branch: &str) -> Option<Rules> {
    let all = config.protect.iter().chain(&config.own_protect);
    let hits = all.filter(|(pattern, _)| fits_branch(pattern, branch));
    hits.map(|(_, file)| Rules::default().after(file))
        .reduce(|a, b| a.and(&b))
}

/// Refuses a merge method that the file forbids.
pub(crate) fn merge_method(config: &Config, base: &str, method: &str) -> Result<(), String> {
    let Some(rules) = local(config, base) else {
        return Ok(());
    };
    let mut allowed = rules.merge;
    if rules.linear {
        allowed.remove("merge");
    }
    if allowed.contains(method) {
        return Ok(());
    }
    let allowed: Vec<_> = allowed.into_iter().collect();
    let base = line(base, 60);
    Err(match allowed.is_empty() {
        true => format!("the [protect] settings leave no way to merge into {base}"),
        false => format!(
            "{base} is not merged by {method}. Allowed: {}",
            allowed.join(", ")
        ),
    })
}

/// One branch on a remote that a push would change.
#[derive(Debug)]
pub struct Update {
    pub branch: String,
    /// The commit there now. `None` when the branch is new.
    pub old: Option<String>,
    /// The commit after the push. `None` when the push deletes the branch.
    pub new: Option<String>,
}

/// Whether the configuration asks for a check of pushes.
pub(crate) fn is_on(config: &Config) -> bool {
    !config.protect.is_empty()
        || !config.own_protect.is_empty()
        || config.rules.code_owner != Level::Off
}

/// The one local check of a push. Without `[protect]` and with `code-owner` off it does nothing.
pub fn check_push(
    repo: &Repo,
    config: &Config,
    remote: &str,
    updates: &[Update],
) -> Result<Vec<Finding>, String> {
    let level = config.effective(config.rules.code_owner);
    let mut found = Vec::new();
    let head = format!("refs/remotes/{remote}/");
    let default = || {
        let name = repo.output(&["symbolic-ref", "--quiet", &format!("{head}HEAD")]);
        Some(name.ok()?.strip_prefix(&head)?.to_string())
    };
    let default = if level == Level::Off { None } else { default() };
    for update in updates {
        let rules = local(config, &update.branch);
        if let Some(text) = rules
            .as_ref()
            .and_then(|r| refusal(repo, r, remote, update))
        {
            let (level, rule) = (Level::Block, Rule::ProtectedBranch);
            found.push(Finding { level, rule, text });
        } else if level != Level::Off {
            let text = owned_by_others(repo, rules.is_some(), default.as_deref(), remote, update)?;
            let rule = Rule::CodeOwner;
            found.extend(text.map(|text| Finding { level, rule, text }));
        }
    }
    Ok(found)
}

const THROUGH_PR: &str = "Run: git switch -c <name>, then: cz-rs pr";

fn refusal(repo: &Repo, rules: &Rules, remote: &str, update: &Update) -> Option<String> {
    let branch = line(&update.branch, 60);
    let Some(new) = &update.new else {
        return Some(format!(
            "{branch} is protected and cannot be deleted. Push without that deletion"
        ));
    };
    // A branch that does not exist yet can be created, also on the server.
    let old = update.old.as_ref().filter(|old| *old != new)?;
    if rules.pull_request {
        return Some(format!(
            "{branch} changes only through a pull request. {THROUGH_PR}"
        ));
    }
    let kept = repo.output(&["merge-base", "--is-ancestor", old, new]);
    if kept.is_err() {
        return Some(format!(
            "{branch} is protected, and this push would drop commits from it. Run: git pull --rebase {} {branch}",
            line(remote, 60)
        ));
    }
    let range = format!("{old}..{new}");
    let merge = repo.output(&["rev-list", "--merges", "-n", "1", &range]);
    let merge = merge.ok().filter(|m| rules.linear && !m.is_empty())?;
    Some(format!(
        "{branch} has a linear history, and {merge:.10} is a merge. Run: git rebase {old:.10}"
    ))
}

fn owned_by_others(
    repo: &Repo,
    is_protected: bool,
    default: Option<&str>,
    remote: &str,
    update: &Update,
) -> Result<Option<String>, String> {
    let (Some(old), Some(new)) = (&update.old, &update.new) else {
        return Ok(None);
    };
    // Any other branch is on its way to a pull request, where the owners are asked.
    if !is_protected && default.is_some_and(|d| d != update.branch) {
        return Ok(None);
    }
    if !repo.has_ref(&format!("{old}^{{commit}}")) {
        // Git refuses this push itself, unless it is forced.
        let text = "cannot read who owns the changed files. Run: git fetch, then push again";
        return Ok(Some(text.into()));
    }
    let Some(foreign) = owners::foreign(repo, old, new)? else {
        return Ok(None);
    };
    let names: Vec<_> = foreign.owners.iter().map(|o| line(o, 40)).collect();
    let file = line(&foreign.file, 40);
    let mut text = format!("{file} belongs to {}", some(&names, 1));
    if let Some(why) = foreign.unsure {
        let _ = write!(text, " ({why})");
    }
    let _ = match default {
        None if !is_protected => write!(
            text,
            ", and the default branch is unknown. Run: git remote set-head {} --auto",
            line(remote, 60)
        ),
        _ => write!(text, ". {THROUGH_PR}"),
    };
    Ok(Some(text))
}

/// The `pre-push` hook. `input` is what git writes to it: one line for each ref.
pub fn pre_push(
    repo: &Repo,
    config: &Config,
    remote: &str,
    input: &str,
) -> Result<Vec<Finding>, Error> {
    let id = |text: &str| Some(text.to_string()).filter(|t| !t.bytes().all(|b| b == b'0'));
    let updates: Vec<_> = input
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            let (_, new, name, old) = (words.next()?, words.next()?, words.next()?, words.next()?);
            Some(Update {
                branch: name.strip_prefix("refs/heads/")?.into(),
                old: id(old),
                new: id(new),
            })
        })
        .collect();
    commit::sort_out(check_push(repo, config, remote, &updates)?)
}

/// The same check for a command an agent is about to run, from what is known without the network.
/// The folders of `pushes` are seen from `base`, and `config` is that of the repo `known`.
/// `Err` refuses it. `Ok` may hold a text for the person who is asked about the push.
pub(crate) fn agent_push(
    base: &Repo,
    known: &Repo,
    config: &Config,
    pushes: &[Push],
) -> Result<Option<String>, Finding> {
    let mut warning = None;
    for push in pushes {
        let Some(repo) = base.enter(&push.dir) else {
            continue;
        };
        let other = match repo.dir() == known.dir() {
            true => None,
            false => Some(config::load(&repo).map_err(|text| Finding {
                level: Level::Block,
                rule: Rule::Other,
                text,
            })?),
        };
        let config = other.as_ref().unwrap_or(config);
        if !is_on(config) {
            continue;
        }
        // What cannot be read here is left to the git hook.
        let Some((remote, updates)) = targets(&repo, &push.args) else {
            continue;
        };
        let found = check_push(&repo, config, &remote, &updates).unwrap_or_default();
        for finding in found {
            match finding.level {
                Level::Block => return Err(finding),
                _ => warning = warning.or(Some(finding.text)),
            }
        }
    }
    Ok(warning)
}

/// The refs besides `HEAD` that this push sends, each with its commit. A ref that the arguments do
/// not name one by one is not among them, as with `--tags`.
pub(crate) fn sent(repo: &Repo, args: &[String]) -> Vec<(String, String)> {
    let (_, updates) = targets(repo, args).unwrap_or_default();
    let head = repo.head();
    let sent = updates.into_iter().filter_map(|u| Some((u.branch, u.new?)));
    sent.filter(|(_, commit)| *commit != head).collect()
}

/// Remote and branches named by the arguments of `git push`.
fn targets(repo: &Repo, args: &[String]) -> Option<(String, Vec<Update>)> {
    let mut words = Vec::new();
    let (mut delete, mut all, mut remote) = (false, false, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-o" | "--push-option" | "--receive-pack" | "--exec" => drop(rest.next()),
            "--repo" => remote = rest.next().cloned(),
            "--delete" => delete = true,
            "--all" | "--branches" | "--mirror" => all = true,
            a if a.starts_with("--") => {}
            a if a.starts_with('-') => delete |= a.contains('d') && !a.contains('o'),
            _ => words.push(arg.as_str()),
        }
    }
    let current = repo.output(&["branch", "--show-current"]).ok()?;
    let ask = |what: &str| {
        let format = format!("--format=%(push:{what})");
        let of = format!("refs/heads/{current}");
        let answer = repo.output(&["for-each-ref", &format, &of]).ok();
        answer.filter(|a| !a.is_empty())
    };
    let mut words = words.into_iter();
    let remote = words.next().map(String::from).or(remote);
    let remote = remote.or_else(|| ask("remotename"));
    let remote = remote.unwrap_or_else(|| "origin".into());
    let mut specs: Vec<(String, String)> = Vec::new();
    for word in words {
        let (from, to) = word.split_once(':').unwrap_or((word, word));
        let to = if matches!(to, "HEAD" | "@") {
            &current
        } else {
            to
        };
        let from = if delete { "" } else { from };
        specs.push((from.into(), to.into()));
    }
    if all {
        let list = ["for-each-ref", "--format=%(refname)", "refs/heads"];
        let list = repo.output(&list).ok()?;
        specs = list.lines().map(|b| (b.into(), b.into())).collect();
    } else if specs.is_empty() {
        let to = ask("remoteref").unwrap_or_else(|| current.clone());
        specs.push(("HEAD".into(), to));
    }
    if specs.len() > MAX_REFS {
        return None;
    }
    let id = |name: &str| {
        let name = format!("{name}^{{commit}}");
        repo.output(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &name,
        ])
        .ok()
    };
    let updates = specs.into_iter().filter_map(|(from, to)| {
        let branch = to.strip_prefix("refs/heads/").unwrap_or(&to);
        if branch.is_empty() || branch.starts_with("refs/") || branch.contains('$') {
            return None;
        }
        Some(Update {
            old: id(&format!("refs/remotes/{remote}/{branch}")),
            new: match from.as_str() {
                "" => None,
                from => Some(id(from)?),
            },
            branch: branch.into(),
        })
    });
    let updates = updates.collect();
    Some((remote, updates))
}

/// How the server differs from the file.
#[derive(Default)]
pub struct Drift {
    /// Ready to print, one block for each pattern that differs. Empty when nothing does.
    pub text: String,
    /// What could keep everybody out, or have no effect.
    pub warnings: Vec<String>,
    /// What the server has and the file does not say. It is never changed.
    pub notes: Vec<String>,
    /// Patterns in the file.
    pub branches: Vec<String>,
    pub slug: String,
}

struct Server {
    host: &'static dyn Host,
    place: Place,
    found: Protection,
}

impl Server {
    fn read(repo: &Repo) -> Result<Self, String> {
        let (host, place) = host::find(repo)?;
        let found = host.protection(repo, &place)?;
        Ok(Self { host, place, found })
    }
}

struct Step<'a> {
    branch: String,
    name: String,
    current: Option<&'a RuleSet>,
    rules: Rules,
}

/// Compares the repo's own `cz-rs.toml` with the server. `None` when it protects nothing.
pub fn compare(repo: &Repo) -> Result<Option<Drift>, Error> {
    let file = config::of_repo(repo)?.protect;
    if file.is_empty() {
        return Ok(None);
    }
    let server = Server::read(repo)?;
    Ok(Some(plan(repo, &file, &server).0))
}

fn plan<'a>(repo: &Repo, file: &Branches, server: &'a Server) -> (Drift, Vec<Step<'a>>) {
    let mut drift = Drift {
        slug: server.place.slug.clone(),
        branches: file.keys().cloned().collect(),
        ..Drift::default()
    };
    let mut steps = Vec::new();
    let mut risks = Risks::new(repo, server);
    for (branch, wanted) in file {
        let name = format!("cz-rs: {branch}");
        let is_ours = |set: &&RuleSet| set.local && set.name == name;
        let current = server.found.sets.iter().find(is_ours);
        drift
            .notes
            .extend(current.and_then(|set| shared(set, branch)));
        let applies = |set: &&RuleSet| set.active && set.covers(branch);
        let sum = |sets: Vec<&RuleSet>| {
            let rules = sets.into_iter().map(|s| &s.rules);
            rules.fold(Rules::default(), |a, b| a.and(b))
        };
        let others = sum(server
            .found
            .sets
            .iter()
            .filter(applies)
            .filter(|s| !is_ours(s))
            .collect());
        let now = sum(server.found.sets.iter().filter(applies).collect());

        let none = Rules::default();
        let ours = current.map_or(&none, |set| &set.rules);
        let target = ours.after(wanted);
        let after = others.and(&target);
        let (missing, _) = now.changes(&now.and(&none.after(wanted)));
        let (_, weaker) = ours.changes(&target);
        if !missing.is_empty() || !weaker.is_empty() {
            let _ = writeln!(drift.text, "{branch}:");
            for line in missing {
                let _ = writeln!(drift.text, "  + {line}");
            }
            for line in weaker {
                let _ = writeln!(drift.text, "  weaker, removes: {line}");
            }
            risks.look(branch, &after, &mut drift.warnings);
            steps.push(Step {
                branch: branch.clone(),
                name,
                current,
                rules: target,
            });
        }
        // Whatever stays stricter than the file, so nobody is surprised by it.
        let (stricter, _) = none.after(wanted).changes(&after);
        if !stricter.is_empty() {
            let sets = server
                .found
                .sets
                .iter()
                .filter(applies)
                .filter(|s| s.rules != none);
            let sets: Vec<_> = sets
                .map(|s| format!("{:?} of {}", line(&s.name, 80), s.source))
                .collect();
            drift.notes.push(format!(
                "{branch} is stricter on the server, which stays: {} (rulesets {})",
                stricter.join(", "),
                sets.join(", ")
            ));
        }
        if server.found.sets.iter().filter(applies).any(|s| s.bypass) {
            let note =
                format!("{branch} has a bypass list on the server: people on it can skip rules");
            drift.notes.push(note);
        }
        if !branch.contains(['*', '?']) {
            let other = server
                .host
                .other_protection(repo, &server.place.slug, branch);
            drift.notes.extend(other.map(|what| {
                format!("{branch} also has a {what}. It applies too, and cz-rs does not read or change it")
            }));
        }
    }
    let left = server.found.sets.iter().filter(|s| s.local);
    let left = left.filter_map(|s| s.name.strip_prefix("cz-rs: "));
    for branch in left.filter(|b| !file.contains_key(*b)) {
        let branch = line(branch, 80);
        drift.notes.push(format!("the server still protects {branch}, which cz-rs.toml no longer names. Remove it on the website if you want that"));
    }
    (drift, steps)
}

/// Said when our group also covers other branches: its rules apply to all of them.
fn shared(set: &RuleSet, branch: &str) -> Option<String> {
    let others: Vec<_> = set.branches.iter().filter(|b| *b != branch).collect();
    let others: Vec<_> = others.iter().map(|b| line(b, 80)).collect();
    (!others.is_empty()).then(|| {
        format!(
            "the ruleset {:?} also covers {}, so cz-rs does not change it. Remove them from it on the website",
            line(&set.name, 80),
            some(&others, 8)
        )
    })
}

/// Rules that would leave nobody able to merge. Asks the server only for what the rules need.
struct Risks<'a> {
    repo: &'a Repo,
    server: &'a Server,
    people: Option<Option<usize>>,
}

impl<'a> Risks<'a> {
    fn new(repo: &'a Repo, server: &'a Server) -> Self {
        Self {
            repo,
            server,
            people: None,
        }
    }

    fn look(&mut self, branch: &str, rules: &Rules, found: &mut Vec<String>) {
        let (repo, server) = (self.repo, self.server);
        let mut warn = |text: String| found.push(format!("{branch}: {text}"));
        let mut methods = &rules.merge & &server.found.methods;
        if rules.linear {
            methods.remove("merge");
        }
        if methods.is_empty() {
            warn("no merge method is left, so no pull request could be merged. Check the merge settings of the repo".into());
        }
        if rules.reviews > 0 {
            let look = || server.host.people(repo, &server.place.slug);
            match *self.people.get_or_insert_with(look) {
                Some(0 | 1) => warn(format!("LOCKOUT: only one person can write to this repo, and {} does not let authors approve their own pull request. Nothing could be merged. Use reviews = 0", server.host.name())),
                Some(few) if (few as u64) <= rules.reviews => warn(format!("LOCKOUT: {few} people can write to this repo, so an author cannot get {} from others", count(rules.reviews as usize, "review"))),
                None if server.found.admin => warn("could not count who can review".into()),
                _ => {}
            }
        }
        if rules.code_owners {
            match Owners::at(repo, server.host, "HEAD") {
                None => warn(
                    "no CODEOWNERS file is committed, so code owner review has no effect".into(),
                ),
                Some(owners) => {
                    if !owners.invalid.is_empty() {
                        warn(format!(
                            "{} has lines {} skips. Run: cz-rs owners",
                            owners.place,
                            server.host.name()
                        ));
                    }
                    if server.host.me(repo).is_some_and(|me| owners.has_only(&me)) {
                        warn("LOCKOUT: some files have you as their only owner. Nobody else could approve your changes to them".into());
                    }
                }
            }
        }
        if !rules.checks.is_empty() {
            let on = match branch.contains(['*', '?']) {
                true => &server.place.default_branch,
                false => branch,
            };
            match server.host.recent_checks(repo, &server.place.slug, on) {
                None if server.found.admin => warn("could not read which checks run".into()),
                None => {}
                Some(seen) => {
                    let missing = rules.checks.difference(&seen);
                    let missing: Vec<_> = missing.map(|c| format!("{:?}", line(c, 100))).collect();
                    if !missing.is_empty() {
                        let seen: Vec<_> =
                            seen.iter().map(|c| format!("{:?}", line(c, 100))).collect();
                        let seen = match seen.is_empty() {
                            true => "none".into(),
                            false => some(&seen, 8),
                        };
                        warn(format!("LOCKOUT: {} did not run on the latest commit of {on}. If it never runs, nothing could be merged. Seen there: {seen}", missing.join(", ")));
                    }
                }
            }
        }
    }
}

/// Makes the server match the file. A person agrees to the exact changes first, whatever the
/// `approval` rule says. Reads everything back afterwards. `None` when there was nothing to do.
pub fn apply(repo: &Repo, config: &Config, person: Person) -> Result<Option<Drift>, Error> {
    let file = config::of_repo(repo)?.protect;
    if file.is_empty() {
        return Ok(None);
    }
    let server = Server::read(repo)?;
    let (drift, steps) = plan(repo, &file, &server);
    if steps.is_empty() {
        return Ok(None);
    }
    let slug = &server.place.slug;
    if !server.found.admin {
        let why = format!("only an admin of {slug} can change its branch rules. Nothing was changed. It differs in:\n{}", drift.text);
        return Err(why.trim_end().to_string().into());
    }
    let shared = |s: &Step| s.current.and_then(|set| shared(set, &s.branch));
    if let Some(why) = steps.iter().find_map(shared) {
        return Err(format!("{why}, then repeat this. Nothing was changed").into());
    }
    let mut text = format!(
        "change the branch rules of {slug} on {}\n{}",
        server.host.name(),
        drift.text
    );
    for warning in &drift.warnings {
        let _ = writeln!(text, "warning: {warning}");
    }
    let mut config = config.clone();
    config.rules.approval = Level::Block;
    approve::require(repo, &config, text.trim_end(), person)?;
    let mut done = Vec::new();
    for step in &steps {
        let Step {
            branch,
            name,
            current,
            rules,
        } = step;
        server.host.protect(repo, slug, name, branch, *current, rules).map_err(|e| {
            let done = match done.is_empty() {
                true => "Nothing was changed before that".into(),
                false => format!("Already changed: {}", done.join(", ")),
            };
            format!("the rules for {branch} were not confirmed: {e}. {done}. See what the server has: cz-rs protect")
        })?;
        done.push(branch.as_str());
    }
    let server = Server::read(repo)?;
    let (after, left) = plan(repo, &file, &server);
    if !left.is_empty() {
        let why = format!("{} accepted the change but does not show it. Still different:\n{}Look again: cz-rs protect", server.host.name(), after.text);
        return Err(why.into());
    }
    Ok(Some(Drift {
        text: drift.text,
        ..after
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> Result<Branches, String> {
        let branches: Branches = toml::from_str(text).map_err(|e| e.message().to_string())?;
        validate(&branches).map(|()| branches)
    }

    #[test]
    fn b1_the_file_refuses_what_it_cannot_mean() {
        for text in [
            "[main]",
            "['release/*']\nreviews = 2\nchecks = ['a']",
            "['release/**/*']\nlinear = true\nmerge = ['merge', 'squash']",
        ] {
            assert!(file(text).is_ok(), "{text}");
        }
        for text in [
            "['release/**']",
            "['a b']",
            "['m[a]in']",
            "['']",
            "[main]\npull_request = false\nreviews = 1",
            "[main]\nreviews = 11",
            "[main]\nmerge = []",
            "[main]\nmerge = ['fast-forward']",
            "[main]\nlinear = true\nmerge = ['merge']",
            "[main]\nforce_push = true",
        ] {
            assert!(file(text).is_err(), "{text}");
        }
    }

    #[test]
    fn b2_what_the_file_does_not_mention_stays() {
        let file = file("[main]\nreviews = 1").unwrap();
        let there = Rules {
            reviews: 2,
            pull_request: true,
            linear: true,
            code_owners: true,
            checks: ["ci".to_string()].into(),
            ..Rules::default()
        };
        let after = there.after(&file["main"]);
        let (more, less) = there.changes(&after);
        assert_eq!(more, ["no force push", "no deletion"]);
        assert_eq!(less, ["reviews 2 -> 1"]);
    }

    #[test]
    fn b2_the_stricter_side_counts() {
        let squash = Rules {
            merge: ["squash".to_string()].into(),
            reviews: 1,
            ..Rules::default()
        };
        let both = squash.and(&Rules {
            linear: true,
            reviews: 3,
            ..Rules::default()
        });
        assert!(both.linear && both.reviews == 3 && both.merge.len() == 1);
        let (more, less) = both.changes(&Rules::default());
        assert!(more.is_empty());
        assert_eq!(
            less,
            [
                "linear history",
                "reviews 3 -> 0",
                "no merge by merge or rebase"
            ]
        );
    }
}
