//! `pr`, `issue`, `watch`, `ship` and `brief`.

use crate::{check, printable, prompt, warn};
use clap::{Args, Subcommand, ValueEnum};
use cz_core::{
    approve::Person,
    brief, config,
    issue::{self, Draft, Kind},
    metrics::{self, Approval, Count},
    pr::{self, Details, Done, Merge},
    watch::{self, Options, Outcome},
    Error, Repo,
};
use std::{
    env,
    io::{self, IsTerminal},
    time::Duration,
};

/// Exit code when only a person can continue.
pub const NEEDS_PERSON: i32 = 5;

#[derive(Args)]
pub struct PrArgs {
    /// Title, as `<type>: <what>` [default: the header of the only commit]
    #[arg(long, allow_hyphen_values = true)]
    title: Option<String>,
    /// Why the change is needed [default: the commit bodies]
    #[arg(long, allow_hyphen_values = true)]
    why: Option<String>,
    /// What changed [default: the commit headers]
    #[arg(long, allow_hyphen_values = true)]
    what: Option<String>,
    /// How it was tested: the command and its result
    #[arg(long, allow_hyphen_values = true)]
    tested: Option<String>,
    /// Issue this closes, repeatable
    #[arg(long, value_name = "ISSUE")]
    closes: Vec<String>,
    /// Fill a section of the repo's template, repeatable. Empty text leaves it out
    #[arg(long = "section", value_name = "HEADING=TEXT", value_parser = section)]
    sections: Vec<(String, String)>,
    /// Branch to merge into [default: the repo's default branch]
    #[arg(long)]
    base: Option<String>,
    /// Why it is larger than the limit in `cz-rs.toml`
    #[arg(long, value_name = "REASON", allow_hyphen_values = true)]
    size_reason: Option<String>,
    /// Open it as a draft
    #[arg(long)]
    draft: bool,
}

impl PrArgs {
    fn details(self) -> Details {
        Details {
            branch: None,
            base: self.base,
            title: self.title,
            why: self.why,
            what: self.what,
            tested: self.tested,
            closes: self.closes,
            sections: self.sections,
            size_reason: self.size_reason,
            draft: self.draft,
        }
    }
}

#[derive(Args)]
pub struct WatchArgs {
    /// How long to wait, as 30s, 15m or 1h. At most 2h
    #[arg(long, default_value = "15m", value_parser = duration)]
    timeout: Duration,
    /// First pause between two looks. It grows to one minute
    #[arg(long, default_value = "10s", value_parser = duration)]
    every: Duration,
}

#[derive(Args)]
pub struct ShipArgs {
    #[command(flatten)]
    pr: PrArgs,
    #[command(flatten)]
    watch: WatchArgs,
    /// Merge once every check passed
    #[arg(long, value_enum, conflicts_with = "draft")]
    merge: Option<How>,
}

#[derive(Clone, Copy, ValueEnum)]
enum How {
    Squash,
    Merge,
    Rebase,
}

#[derive(Subcommand)]
pub enum IssueCmd {
    /// Something does not work
    Bug {
        #[command(flatten)]
        shared: IssueArgs,
        /// What happens
        #[arg(long, allow_hyphen_values = true)]
        what: Option<String>,
        /// How to make it happen
        #[arg(long, allow_hyphen_values = true)]
        steps: Option<String>,
        /// What should happen instead
        #[arg(long, allow_hyphen_values = true)]
        expected: Option<String>,
        /// Versions and system
        #[arg(long, allow_hyphen_values = true)]
        env: Option<String>,
    },
    /// Something is missing
    Feature {
        #[command(flatten)]
        shared: IssueArgs,
        /// What cannot be done today, and for whom that matters
        #[arg(long, allow_hyphen_values = true)]
        problem: Option<String>,
        /// What should be built
        #[arg(long, allow_hyphen_values = true)]
        proposal: Option<String>,
        /// What else was considered
        #[arg(long, allow_hyphen_values = true)]
        alternatives: Option<String>,
    },
}

#[derive(Args)]
pub struct IssueArgs {
    #[arg(long, allow_hyphen_values = true)]
    title: String,
    /// Fill a section of the repo's template, repeatable. Empty text leaves it out
    #[arg(long = "section", value_name = "HEADING=TEXT", value_parser = section)]
    sections: Vec<(String, String)>,
    /// Existing label, repeatable
    #[arg(long = "label")]
    labels: Vec<String>,
    /// You read the similar issues, and none is the same
    #[arg(long)]
    new: bool,
}

#[derive(Args)]
pub struct BriefArgs {
    /// A commit, or a range such as main..HEAD [default: uncommitted changes]
    rev: Option<String>,
    /// Lines of the diff to show. 0 shows only the summary
    #[arg(long, default_value_t = 200)]
    limit: usize,
    #[arg(last = true)]
    paths: Vec<String>,
}

fn section(text: &str) -> Result<(String, String), String> {
    let (name, text) = text
        .split_once('=')
        .ok_or("write it as \"<heading>=<text>\"")?;
    Ok((name.trim().into(), text.into()))
}

pub fn duration(text: &str) -> Result<Duration, String> {
    let (number, unit) = match text.strip_suffix('s') {
        Some(number) => (number, 1),
        None => match text.strip_suffix('h') {
            Some(number) => (number, 3600),
            None => (text.strip_suffix('m').unwrap_or(text), 60),
        },
    };
    let seconds = number.parse::<u64>().ok().and_then(|n| n.checked_mul(unit));
    match seconds {
        Some(seconds @ 1..=7200) => Ok(Duration::from_secs(seconds)),
        _ => Err("write it as 30s, 15m or 1h, up to 2h".into()),
    }
}

/// A person is only asked here when no agent started us: an agent can also hold a terminal, and
/// must not answer for the user.
pub fn person_is_here() -> bool {
    const AGENTS: &[&str] = &[
        "CLAUDECODE",
        "CODEX_CI",
        "CODEX_THREAD_ID",
        "OPENCODE",
        "PI_CODING_AGENT",
        "AI_AGENT",
    ];
    io::stdin().is_terminal()
        && io::stderr().is_terminal()
        && !AGENTS.iter().any(|name| env::var_os(name).is_some())
}

/// Who can approve right here, or nobody.
pub fn person() -> Person<'static> {
    let person: &dyn Fn(&str) -> bool = &agrees;
    person_is_here().then_some(person)
}

fn agrees(text: &str) -> bool {
    println!("This will:\n\n  {}\n", printable(text));
    let agreed = prompt::confirm("Go ahead?");
    metrics::count(Count::Approval(match agreed {
        true => Approval::Granted,
        false => Approval::Declined,
    }));
    agreed
}

fn publish(repo: &Repo, args: PrArgs, merge: Option<Merge>) -> Result<Done, Error> {
    let config = config::load(repo)?;
    let done = pr::publish(repo, &config, &[args.details()], merge, person())?;
    warn(&done.warnings);
    for pr in &done.prs {
        println!(
            "ok {} #{} {} ({} into {})",
            pr.what, pr.number, pr.url, pr.branch, pr.base
        );
    }
    Ok(done)
}

pub fn pr(repo: &Repo, args: PrArgs) -> Result<i32, Error> {
    publish(repo, args, None)?;
    Ok(0)
}

pub fn watch(
    repo: &Repo,
    number: Option<u64>,
    commit: Option<String>,
    args: &WatchArgs,
) -> Result<i32, Error> {
    let options = Options {
        number,
        commit,
        timeout: args.timeout,
        pause: args.every,
    };
    let report = watch::watch(repo, &options)?;
    print!("{}", report.text);
    Ok(match report.outcome {
        Outcome::Passed => 0,
        Outcome::Failed => 3,
        Outcome::TimedOut => 4,
        Outcome::NeedsPerson => NEEDS_PERSON,
    })
}

pub fn ship(repo: &Repo, args: ShipArgs) -> Result<i32, Error> {
    check(repo)?;
    let merge = args.merge.map(|how| match how {
        How::Squash => Merge::Squash,
        How::Merge => Merge::Merge,
        How::Rebase => Merge::Rebase,
    });
    let done = publish(repo, args.pr, merge)?;
    let pr = &done.prs[0];
    let code = watch(repo, Some(pr.number), Some(pr.sha.clone()), &args.watch)?;
    if code == 0 && merge.is_some() {
        match pr::merge(repo, &done)? {
            true => println!("ok merged"),
            false => println!(
                "ok {} accepted the merge, but it has not happened yet",
                done.host()
            ),
        }
    }
    Ok(code)
}

pub fn issue(repo: &Repo, command: IssueCmd) -> Result<i32, Error> {
    let empty = |kind, shared: IssueArgs| Draft {
        kind,
        title: shared.title,
        what: None,
        steps: None,
        expected: None,
        environment: None,
        problem: None,
        proposal: None,
        alternatives: None,
        sections: shared.sections,
        labels: shared.labels,
        is_new: shared.new,
    };
    let draft = match command {
        IssueCmd::Bug {
            shared,
            what,
            steps,
            expected,
            env,
        } => Draft {
            what,
            steps,
            expected,
            environment: env,
            ..empty(Kind::Bug, shared)
        },
        IssueCmd::Feature {
            shared,
            problem,
            proposal,
            alternatives,
        } => Draft {
            problem,
            proposal,
            alternatives,
            ..empty(Kind::Feature, shared)
        },
    };
    let done = issue::open(repo, &config::load(repo)?, &draft, person())?;
    warn(&done.warnings);
    println!("ok opened #{} {}", done.number, done.url);
    Ok(0)
}

pub fn brief(repo: &Repo, args: &BriefArgs) -> Result<i32, Error> {
    let text = brief::brief(repo, args.rev.as_deref(), &args.paths, args.limit)?;
    print!("{text}");
    Ok(0)
}
