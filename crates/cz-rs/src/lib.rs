//! Command line front end for `cz-core`.

mod flow;
mod github;
mod prompt;
mod protect;
mod stats;
mod upgrade;

use clap::{Args, Parser, Subcommand};
use cz_core::jobs::{self, Hook, Scope, State};
use cz_core::metrics::{self, Approval, Command, Count, Rule};
use cz_core::scan::Source;
use cz_core::setup::Agent;
use cz_core::{
    approve, commit, config, doctor, global, guard, hooks, lefthook, owners, pr, queue, scan,
    setup, stack,
};
use cz_core::{Config, Error, Finding, Level, Message, Repo};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, IsTerminal, Read, Write},
    iter,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(
    version,
    about,
    disable_help_subcommand = true,
    after_help = "Any other command runs as `git <command>`."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Commit staged changes with a checked message
    Commit(CommitArgs),
    /// Install the git and agent hooks in this repo
    Setup {
        /// Agent to install for, repeatable [default: those found on this machine]
        #[arg(long = "agent", value_name = "claude|codex|opencode|pi")]
        agents: Vec<Agent>,
        /// Remove what setup installed
        #[arg(long)]
        undo: bool,
        /// Change your own agent settings instead, for all your repos
        #[arg(long)]
        global: bool,
    },
    /// Say what is wrong with the setup here and how to fix it
    Doctor,
    /// Check staged changes, the author and .gitignore without committing
    Check,
    /// Look for secrets in the files here, or in past commits
    ///
    /// Exit codes: 0 nothing found that blocks, 1 found or failed.
    Scan {
        /// Commits to read, such as main..HEAD [default: the files here]
        range: Option<String>,
        /// Read every commit of every branch and tag
        #[arg(long, conflicts_with = "range")]
        history: bool,
        /// Print the findings as JSON
        #[arg(long)]
        json: bool,
    },
    /// Approve what an agent asked to do, and the jobs of this repo. Needs a terminal
    Approve,
    /// Let agents here work without the guard for a while. Needs a terminal
    ///
    /// The git hooks go on: they check each commit for secrets.
    Pause {
        /// How long, as 30m or 1h. At most 2h
        #[arg(default_value = "15m", value_parser = github::duration)]
        time: std::time::Duration,
        /// End the pause now
        #[arg(long)]
        end: bool,
    },
    /// Run the jobs from cz-rs.toml, as the git hooks do
    Run(RunArgs),
    /// Print the jobs of a lefthook configuration in our format
    Import {
        /// JSON or TOML [default: what lefthook reads in this repo]
        file: Option<PathBuf>,
    },
    /// Push the branch if needed, then open or update its pull request
    Pr(github::PrArgs),
    /// Open an issue, after looking for the same one
    #[command(subcommand)]
    Issue(github::IssueCmd),
    /// Wait for CI, then show failures and new comments
    ///
    /// Exit codes: 0 passed, 1 error, 3 failed, 4 timed out, 5 needs a person.
    Watch {
        /// Pull request number [default: the current branch]
        number: Option<u64>,
        #[command(flatten)]
        args: github::WatchArgs,
    },
    /// Check, open or update the pull request, then watch
    ///
    /// Exit codes as for `watch`.
    Ship(github::ShipArgs),
    /// Show a short diff: summary first, without generated files
    Brief(github::BriefArgs),
    /// Work on a chain of small branches, each with its own PR
    #[command(after_help = "Without a command it shows the stack.")]
    Stack {
        #[command(subcommand)]
        action: Option<StackCmd>,
    },
    /// Follow PRs through GitHub's merge queue
    #[command(after_help = "Without a command it shows the queue state of the stack.")]
    Queue {
        #[command(subcommand)]
        action: Option<QueueCmd>,
    },
    /// Install the newest release of cz-rs itself
    Upgrade(upgrade::UpgradeArgs),
    /// Show how often the rules helped or got in the way, counted on this machine
    Stats(stats::StatsArgs),
    /// Show who owns the changed files, from CODEOWNERS
    Owners {
        /// Changes since this commit, or a range such as main..HEAD [default: this branch]
        since: Option<String>,
    },
    /// Compare the branch rules in cz-rs.toml with the server
    ///
    /// Exit codes: 0 no difference, 1 error, 3 they differ, 5 needs a person.
    Protect {
        /// Change the server to match, after a person agrees
        #[arg(long)]
        apply: bool,
    },
    #[command(flatten)]
    Flow(flow::Cmd),
    #[command(hide = true)]
    AgentHook {
        /// Set by the hook that `setup --global` installs
        #[arg(long)]
        global: bool,
    },
    #[command(hide = true)]
    PreCommit,
    #[command(hide = true)]
    CommitMsg { file: PathBuf },
    #[command(hide = true)]
    PrePush {
        /// The remote and its address, as git gives them
        #[arg(hide = true)]
        remote: Vec<OsString>,
    },
    #[command(external_subcommand)]
    Git(Vec<OsString>),
}

#[derive(Subcommand)]
enum StackCmd {
    /// Start a branch on top of the current one
    Create { name: String },
    /// Say which branch the current one is based on, or read it from the open PRs
    Track {
        #[arg(long, value_name = "BRANCH", required_unless_present = "from_prs")]
        parent: Option<String>,
        /// Rebuild the whole stack from the open PRs, as in a new clone
        #[arg(long, conflicts_with = "parent")]
        from_prs: bool,
    },
    /// Put every branch back on top of its parent, or go on after a conflict
    Restack {
        /// Update with merge commits, so no published commit is replaced
        #[arg(long)]
        merge: bool,
        /// Also move the stack onto the newest trunk
        #[arg(long)]
        latest: bool,
    },
    /// Go back to the state before the last restack
    Undo,
    /// Push the stack and open or update its PRs. Needs approval
    Submit {
        /// How it was tested, for each new PR: the command and its result
        #[arg(long, allow_hyphen_values = true)]
        tested: Option<String>,
        /// Why the change is needed, for each new PR [default: the commit bodies]
        #[arg(long, allow_hyphen_values = true)]
        why: Option<String>,
        /// Why a new PR is larger than the limit in `cz-rs.toml`
        #[arg(long, value_name = "REASON", allow_hyphen_values = true)]
        size_reason: Option<String>,
        /// Open new PRs as drafts
        #[arg(long)]
        draft: bool,
    },
    /// Merge the lowest PR once it is tested on the newest trunk. Needs approval
    Land {
        #[arg(long, default_value = "squash", value_parser = ["squash", "merge", "rebase"])]
        method: String,
    },
}

#[derive(Subcommand)]
enum QueueCmd {
    /// Add the current PR and those below it. Needs approval
    Add,
    /// Take the current PR out. Needs approval
    Remove,
}

#[derive(Args)]
struct RunArgs {
    /// Jobs, or the hooks pre-commit and pre-push [default: pre-commit]
    names: Vec<String>,
    /// Look at every tracked file instead of the staged ones
    #[arg(long)]
    all: bool,
    /// Look at the files changed since this branch or commit
    #[arg(long, value_name = "REV", conflicts_with = "all")]
    since: Option<String>,
    /// Run jobs that nobody accepted. For CI
    #[arg(long)]
    trust: bool,
}

#[derive(Args, Default)]
struct CommitArgs {
    /// Whole message, as in `git commit -m`; repeat for more paragraphs
    #[arg(short, long, allow_hyphen_values = true, conflicts_with_all = ["kind", "scope", "subject", "body", "breaking", "closes", "refs"])]
    message: Vec<String>,
    #[arg(long = "type")]
    kind: Option<String>,
    #[arg(long)]
    scope: Option<String>,
    /// What changed, without the type
    #[arg(long, allow_hyphen_values = true)]
    subject: Option<String>,
    /// Why it changed
    #[arg(long, allow_hyphen_values = true)]
    body: Option<String>,
    /// What breaks for users
    #[arg(long, allow_hyphen_values = true)]
    breaking: Option<String>,
    /// Issue this closes, repeatable
    #[arg(long)]
    closes: Vec<String>,
    /// Issue this mentions and leaves open, repeatable
    #[arg(long)]
    refs: Vec<String>,
    /// Repeat the last refused commit. Add --type, --scope, --subject or --body to replace that part
    #[arg(long, conflicts_with_all = ["message", "breaking", "closes", "refs", "dry_run", "all", "amend", "git_args"])]
    retry: bool,
    /// Print the message without committing
    #[arg(long, conflicts_with_all = ["all", "amend", "git_args"])]
    dry_run: bool,
    /// Stage every tracked change first
    #[arg(short, long)]
    all: bool,
    #[arg(long)]
    amend: bool,
    /// More `git commit` options
    #[arg(last = true)]
    git_args: Vec<String>,
}

pub fn run() -> i32 {
    match start() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            metrics::refused(&e);
            match &e {
                Error::Retry { with, .. } if !with.is_empty() => {
                    eprintln!("Send only the correction: cz-rs commit --retry {with}");
                }
                Error::Refused(_) | Error::Retry { .. } => {
                    eprintln!("Fix it, then run: cz-rs commit --retry");
                }
                _ => {}
            }
            match e {
                Error::NeedsApproval(_) => github::NEEDS_PERSON,
                _ => 1,
            }
        }
    }
}

fn start() -> Result<i32, Error> {
    let started = Instant::now();
    let mut args: Vec<OsString> = env::args_os().skip(1).collect();
    let mut dir = PathBuf::from(".");
    while args.len() >= 2 && args[0] == "-C" {
        dir.push(&args[1]);
        args.drain(..2);
    }
    let repo = Repo::at(dir);
    let ours = ["-h", "--help", "-V", "--version"];
    if let Some(first) = args.first().map(|a| a.to_string_lossy().into_owned()) {
        if guard::is_commit_option(&first) {
            args.insert(0, "commit".into());
        } else if first.starts_with('-') && !ours.contains(&first.as_str()) {
            metrics::command(Command::Git);
            return Ok(repo.passthrough(&args)?);
        }
    }
    let name = OsString::from("cz-rs");
    let command = Cli::parse_from(iter::once(name).chain(args)).command;
    let tells_news = !matches!(
        command,
        Some(
            Cmd::AgentHook { .. }
                | Cmd::PreCommit
                | Cmd::CommitMsg { .. }
                | Cmd::Git(_)
                | Cmd::Upgrade(_)
        )
    );
    if let Some(command) = counted(command.as_ref()) {
        metrics::command(command);
    }
    // The hooks of a plain `git commit`. Inside `cz-rs commit` both calls do nothing.
    let checks_commit = matches!(command, Some(Cmd::PreCommit | Cmd::CommitMsg { .. }));
    let is_last = matches!(command, Some(Cmd::CommitMsg { .. }));
    let done = perform(repo.clone(), command, started);
    match &done {
        Ok(0) if is_last => metrics::commit_made(&repo),
        Ok(0) => {}
        _ if checks_commit => metrics::commit_failed(&repo),
        _ => {}
    }
    let code = done?;
    if tells_news {
        upgrade::after_command(&repo);
    }
    Ok(code)
}

fn perform(repo: Repo, command: Option<Cmd>, started: Instant) -> Result<i32, Error> {
    let commit = |args| commit(&repo, args).inspect_err(|_| metrics::commit_failed(&repo));
    match command {
        None => commit(CommitArgs::default()),
        Some(Cmd::Commit(args)) => commit(args),
        Some(Cmd::Setup {
            agents,
            undo,
            global: true,
        }) => setup_global(agents, undo),
        Some(Cmd::Setup { agents, undo, .. }) => setup(&repo, agents, undo),
        Some(Cmd::Doctor) => Ok(diagnose(&repo)),
        Some(Cmd::Check) => check(&repo),
        Some(Cmd::Scan {
            range,
            history,
            json,
        }) => scan_secrets(&repo, range.as_deref(), history, json),
        Some(Cmd::Approve) => approve(&repo),
        Some(Cmd::Pause { time, end }) => pause(&repo, time.as_secs(), end),
        Some(Cmd::Run(args)) => run_by_hand(&repo, args),
        Some(Cmd::Import { file }) => import(&repo, file),
        Some(Cmd::Pr(args)) => github::pr(&repo, args),
        Some(Cmd::Issue(command)) => github::issue(&repo, command),
        Some(Cmd::Watch { number, args }) => github::watch(&repo, number, None, &args),
        Some(Cmd::Ship(args)) => github::ship(&repo, args),
        Some(Cmd::Brief(args)) => github::brief(&repo, &args),
        Some(Cmd::Stack { action }) => stack(&repo, action),
        Some(Cmd::Queue { action }) => report(match action {
            None => queue::status(&repo),
            Some(QueueCmd::Add) => queue::add(&repo, &config::load(&repo)?, github::person()),
            Some(QueueCmd::Remove) => queue::remove(&repo, &config::load(&repo)?, github::person()),
        }?),
        Some(Cmd::Stats(args)) => stats::run(&args),
        Some(Cmd::Flow(command)) => flow::run(&repo, command),
        Some(Cmd::PreCommit) => {
            let config = config::load(&repo)?;
            warn(&hooks::pre_commit(&repo, &config)?);
            run_hook(&repo, &config, Hook::PreCommit, &Scope::Staged, &[], "")
        }
        Some(Cmd::AgentHook { global }) => agent_hook(repo, global, started),
        Some(Cmd::CommitMsg { file }) => {
            let config = config::load(&repo)?;
            warn(&hooks::commit_msg(&repo, &config, &file)?);
            let args = [file.clone().into_os_string()];
            let file = std::path::absolute(&file).map_err(|e| e.to_string())?;
            let before = fs::read(&file).ok();
            let scope = Scope::Message(file.clone());
            let code = run_hook(&repo, &config, Hook::CommitMsg, &scope, &args, "")?;
            // A job may have rewritten the message.
            if fs::read(&file).ok() != before {
                warn(&hooks::commit_msg(&repo, &config, &file)?);
            }
            Ok(code)
        }
        Some(Cmd::PrePush { remote }) => {
            let config = config::load(&repo)?;
            let input = io::read_to_string(io::stdin()).map_err(|e| e.to_string())?;
            let name = remote.first().map(|r| r.to_string_lossy());
            warn(&hooks::pre_push(
                &repo,
                &config,
                &name.unwrap_or_default(),
                &input,
            )?);
            let scope = Scope::Push(hooks::unpushed_tips(&repo, &input));
            run_hook(&repo, &config, Hook::PrePush, &scope, &remote, &input)
        }
        Some(Cmd::Upgrade(args)) => upgrade::run(&repo, &args),
        Some(Cmd::Owners { since }) => owners(&repo, since.as_deref()),
        Some(Cmd::Protect { apply }) => protect::protect(&repo, apply),
        Some(Cmd::Git(args)) => Ok(repo.passthrough(&args)?),
    }
}

fn stack(repo: &Repo, action: Option<StackCmd>) -> Result<i32, Error> {
    report(match action {
        None => stack::show(repo),
        Some(StackCmd::Create { name }) => stack::create(repo, &name),
        Some(StackCmd::Track { parent, .. }) => match parent {
            Some(parent) => stack::track(repo, &parent),
            None => stack::track_from_prs(repo),
        },
        Some(StackCmd::Restack { merge, latest }) => stack::restack(repo, merge, latest),
        Some(StackCmd::Undo) => stack::undo(repo),
        Some(StackCmd::Submit {
            tested,
            why,
            size_reason,
            draft,
        }) => {
            let new = pr::Details {
                tested,
                why,
                size_reason,
                draft,
                ..pr::Details::default()
            };
            stack::submit(repo, &config::load(repo)?, &new, github::person())
        }
        Some(StackCmd::Land { method }) => {
            stack::land(repo, &config::load(repo)?, &method, github::person())
        }
    }?)
}

fn report(report: stack::Report) -> Result<i32, Error> {
    for line in &report.lines {
        println!("{line}");
    }
    Ok(i32::from(!report.complete))
}

/// The label to count a command under. Looking at the counts does not change them.
fn counted(command: Option<&Cmd>) -> Option<Command> {
    Some(match command {
        None | Some(Cmd::Commit(_)) => Command::Commit,
        Some(Cmd::Setup { .. }) => Command::Setup,
        Some(Cmd::Doctor) => Command::Doctor,
        Some(Cmd::Check) => Command::Check,
        Some(Cmd::Approve) => Command::Approve,
        Some(Cmd::Pr(_)) => Command::Pr,
        Some(Cmd::Issue(_)) => Command::Issue,
        Some(Cmd::Watch { .. }) => Command::Watch,
        Some(Cmd::Ship(_)) => Command::Ship,
        Some(Cmd::Brief(_)) => Command::Brief,
        Some(Cmd::Stack { .. }) => Command::Stack,
        Some(Cmd::Queue { .. }) => Command::Queue,
        Some(Cmd::Upgrade(_)) => Command::Upgrade,
        Some(Cmd::Scan { .. }) => Command::Scan,
        Some(Cmd::Pause { .. }) => Command::Pause,
        Some(Cmd::Run(_)) => Command::Run,
        Some(Cmd::Import { .. }) => Command::Import,
        Some(Cmd::Owners { .. }) => Command::Owners,
        Some(Cmd::Protect { .. }) => Command::Protect,
        Some(Cmd::Flow(command)) => match command {
            flow::Cmd::Start { .. } => Command::Start,
            flow::Cmd::Sync { .. } => Command::Sync,
            flow::Cmd::Finish(_) => Command::Finish,
            flow::Cmd::Trees { .. } => Command::Trees,
            flow::Cmd::Undo => Command::Undo,
            flow::Cmd::Split => Command::Split,
            flow::Cmd::Changelog { .. } => Command::Changelog,
            flow::Cmd::Release { .. } => Command::Release,
        },
        Some(Cmd::PrePush { .. }) => Command::PrePush,
        Some(Cmd::PreCommit) => Command::PreCommit,
        Some(Cmd::CommitMsg { .. }) => Command::CommitMsg,
        Some(Cmd::Git(_)) => Command::Git,
        // The hook counts its answers instead.
        Some(Cmd::Stats(_) | Cmd::AgentHook { .. }) => return None,
    })
}

fn warn(findings: &[Finding]) {
    metrics::warned(findings);
    for finding in findings {
        eprintln!("warning: {}", finding.text);
    }
}

fn commit(repo: &Repo, args: CommitArgs) -> Result<i32, Error> {
    let (all, dry_run) = (args.all, args.dry_run);
    let done = try_commit(repo, args);
    // Looks for the file first, because most repos have none and git takes a moment.
    let has_file = || {
        repo.root()
            .is_ok_and(|root| root.join("cz-rs.toml").exists())
    };
    if !dry_run && has_file() {
        let edit = config::ignored_edit(repo);
        // A refused commit may have held the staged file.
        if edit.is_some_and(|staged| done.is_ok() || !(staged || all)) {
            eprintln!("note: {}", config::NOT_YET);
        }
    }
    done
}

fn try_commit(repo: &Repo, args: CommitArgs) -> Result<i32, Error> {
    let config = config::load(repo)?;
    if args.subject.as_ref().is_some_and(|s| s.contains('\n')) {
        let why = "--subject must be one line. Put the rest in --body";
        return Err(Error::Other(why.into()));
    }
    let done = if args.retry {
        let changes = commit::Changes {
            kind: args.kind,
            scope: args.scope,
            subject: args.subject,
            body: args.body,
        };
        commit::retry(repo, &config, &changes, github::person())?
    } else if args.dry_run {
        // Nothing is kept, so there is nothing to retry.
        let message = message(repo, &args, &config).map_err(|e| Error::Other(e.to_string()))?;
        warn(&commit::scan_message(repo, &config, &message.render())?);
        let (message, warnings) = commit::prepare(&config, &message)?;
        warn(&warnings);
        print!("{}", message.render());
        return Ok(0);
    } else {
        let mut git_args = Vec::new();
        if args.all {
            git_args.push("--all".to_string());
        }
        if args.amend {
            git_args.push("--amend".to_string());
        }
        // Last, because they may end in `-- <paths>`.
        git_args.extend(args.git_args.clone());
        commit::forget_attempt(repo)?;
        commit::ensure_ready(repo, &git_args)?;
        let message = message(repo, &args, &config).inspect_err(|_| {
            // Text that could not be read never gets to `commit::commit`, which keeps the rest.
            if !args.message.is_empty() {
                let _ = commit::remember(repo, &git_args, &args.message.join("\n\n"));
            }
        })?;
        commit::commit(repo, &config, &message, git_args, github::person())?
    };
    warn(&done.warnings);
    for line in &done.fixed {
        println!("{line}");
    }
    println!("ok {} {}", done.hash, done.header);
    metrics::commit_made(repo);
    Ok(0)
}

fn message(repo: &Repo, args: &CommitArgs, config: &Config) -> Result<Message, Error> {
    if !args.message.is_empty() {
        return commit::read(repo, config, &args.message.join("\n\n"));
    }
    let parts = [
        &args.kind,
        &args.scope,
        &args.subject,
        &args.body,
        &args.breaking,
    ];
    let says_nothing =
        parts.iter().all(|p| p.is_none()) && args.closes.is_empty() && args.refs.is_empty();
    let no_terminal = !io::stdin().is_terminal() || !io::stderr().is_terminal();
    if args.amend && says_nothing && no_terminal {
        let old = repo.output(&["log", "-1", "--format=%B"])?;
        return commit::read(repo, config, &old);
    }
    let answers = match (&args.kind, &args.subject) {
        (Some(kind), Some(subject)) => prompt::Answers {
            kind: kind.clone(),
            scope: args.scope.clone(),
            subject: subject.clone(),
            body: args.body.clone(),
            breaking: args.breaking.clone(),
            closes: args.closes.clone(),
            refs: args.refs.clone(),
        },
        _ if no_terminal => {
            let why = "--type and --subject are required without a terminal";
            return Err(Error::Other(why.into()));
        }
        _ => prompt::ask(args, config).map_err(|e| Error::Other(e.to_string()))?,
    };
    Ok(answers.into_message())
}

const USAGE: &str = "usage is counted on this machine only: cz-rs stats. Stop: cz-rs stats off";

fn setup(repo: &Repo, mut agents: Vec<Agent>, undo: bool) -> Result<i32, Error> {
    if agents.is_empty() {
        agents = if undo {
            Agent::ALL.into()
        } else {
            Agent::detect(repo)?
        };
    }
    let report = setup::run(repo, &agents, undo)?;
    let root = repo.root()?;
    let short = |path: &PathBuf| {
        path.strip_prefix(&root)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    for path in &report.wrote {
        println!("wrote {}", short(path));
    }
    for path in &report.removed {
        println!("removed {}", short(path));
    }
    for (path, why) in &report.kept {
        println!("kept {}: {why}", short(path));
    }
    if !report.by_hand.is_empty() {
        let lines = report.by_hand.iter();
        let lines = lines.map(|(path, line)| by_hand(&short(path), line, undo));
        return Err(Error::Other(lines.collect::<Vec<_>>().join("\nerror: ")));
    }
    if undo {
        println!("ok hooks removed");
        return Ok(0);
    }
    let names: String = agents.iter().map(|a| format!(" {}", a.name())).collect();
    println!("ok hooks active in this repo: git{names}");
    if agents.is_empty() {
        let known = Agent::ALL.map(Agent::name).join("|");
        println!("no agent found here. Name yours: cz-rs setup --agent <{known}>");
    }
    if agents.contains(&Agent::Codex) {
        println!("codex: approve the hook once with /hooks, it stays off until then");
    }
    if agents.contains(&Agent::Pi) {
        println!("pi: trust this project when asked, the hook stays off until then");
    }
    // `doctor` reports a configuration that does not load.
    let waiting = config::load(repo).and_then(|config| jobs::waiting(repo, &config));
    if waiting.is_ok_and(|jobs| !jobs.is_empty()) {
        println!("jobs: this repo wants to run its own, read and accept them with: cz-rs approve");
    }
    if metrics::store().is_ok() {
        println!("{USAGE}");
    }
    println!("next: restart a running agent, then ask it to commit. Check with: cz-rs doctor");
    if !global::is_installed() {
        println!("for all your repos: cz-rs setup --global");
    }
    Ok(0)
}

/// `more` is the line to add, or what else to say after undo.
fn by_hand(path: &str, more: &str, undo: bool) -> String {
    let todo = match undo {
        true => "Remove its cz-rs line by hand.",
        false => "Add this line to it, then run setup again:",
    };
    let text = format!("{path} is not ours to edit. {todo} {more}");
    text.trim_end_matches([' ', '.']).to_string()
}

fn setup_global(mut agents: Vec<Agent>, undo: bool) -> Result<i32, Error> {
    if agents.is_empty() {
        agents = match undo {
            true => Agent::ALL.into(),
            false => global::detect(),
        };
    }
    if agents.is_empty() {
        let known = Agent::ALL.map(Agent::name).join("|");
        let fix = format!("Name yours: cz-rs setup --global --agent <{known}>");
        return Err(Error::Other(format!("no agent found. {fix}")));
    }
    let plan = global::plan(&agents, undo)?;
    for (path, copy) in plan.copies.iter().filter(|_| !undo) {
        println!("will copy {} to {}", path.display(), copy.display());
    }
    for (path, content) in &plan.changes {
        let verb = if content.is_some() { "write" } else { "remove" };
        println!("will {verb} {}", path.display());
    }
    global::apply(&plan)?;
    for path in plan.edited {
        println!("kept {}: it was edited", path.display());
    }
    let left = plan.by_hand.iter();
    let left = left.map(|(path, copy)| by_hand(&path.display().to_string(), copy, undo));
    let problems: Vec<_> = left
        .chain(plan.bad.iter().map(|(_, why)| why.clone()))
        .collect();
    let failed = || Err(Error::Other(problems.join("\nerror: ")));
    agents.retain(|agent| plan.bad.iter().all(|(bad, _)| bad != agent));
    if !problems.is_empty() && (undo || agents.is_empty()) {
        return failed();
    }
    if undo {
        println!("ok your own hooks are removed, repos keep theirs");
        return Ok(0);
    }
    let names: Vec<_> = agents.iter().map(|a| a.name()).collect();
    println!("ok hooks active in all your repos: {}", names.join(" "));
    if agents.contains(&Agent::Codex) {
        println!("codex: approve the hook once with /hooks, it stays off until then");
    }
    if metrics::store().is_ok() {
        println!("{USAGE}");
    }
    println!(
        "next: restart a running agent. Repos that do not use cz-rs keep their own commit format"
    );
    if !problems.is_empty() {
        return failed();
    }
    Ok(0)
}

fn diagnose(repo: &Repo) -> i32 {
    let found = doctor::run(repo);
    for problem in &found.problems {
        eprintln!("error: {problem}");
    }
    for note in &found.notes {
        println!("note: {note}");
    }
    if found.problems.is_empty() {
        println!("ok {}", found.summary);
    }
    i32::from(!found.problems.is_empty())
}

fn check(repo: &Repo) -> Result<i32, Error> {
    let config = config::load(repo)?;
    if config::ignored_edit(repo).is_some() {
        println!("{}", config::NOT_YET);
    }
    let missing = scan::missing_ignores(repo)?;
    if !missing.is_empty() {
        println!("add to .gitignore:\n{}", missing.join("\n"));
    }
    warn(&commit::check(repo, &config, &[], None)?);
    println!("ok nothing blocks a commit");
    Ok(0)
}

fn owners(repo: &Repo, since: Option<&str>) -> Result<i32, Error> {
    let report = owners::report(repo, since)?;
    print!("{}", report.text);
    for line in &report.invalid {
        eprintln!("error: {line}");
    }
    Ok(i32::from(!report.invalid.is_empty()))
}

fn scan_secrets(repo: &Repo, range: Option<&str>, history: bool, json: bool) -> Result<i32, Error> {
    let config = config::load(repo)?;
    let source = match range {
        Some(range) => Source::Range(range),
        None if history => Source::History,
        None => Source::Files,
    };
    let in_commits = !matches!(source, Source::Files);
    let shallow = ["rev-parse", "--is-shallow-repository"];
    if in_commits && repo.output(&shallow)? == "true" {
        eprintln!("warning: this clone is shallow, so older commits were not read. In CI, fetch the whole history");
    }
    let leaks = scan::leaks(repo, &config, &source)?;
    let real = leaks.findings.iter().filter(|l| l.accepted.is_none());
    let (count, pushed) = (
        real.clone().count(),
        real.filter(|l| l.pushed == Some(true)).count(),
    );
    let blocks = count + leaks.more > 0 && config.rules.secret == Level::Block;
    if json {
        println!("{}", leaks.json());
        return Ok(i32::from(blocks));
    }
    for note in &leaks.notes {
        eprintln!("warning: {}", printable(note));
    }
    for path in &leaks.not_scanned {
        println!("not scanned: {}", printable(path));
    }
    let level = if blocks { "error" } else { "warning" };
    for leak in &leaks.findings {
        let text = format!("{}: {}", printable(&leak.place), printable(&leak.kind));
        match (leak.accepted, leak.pushed) {
            (Some("gitleaks"), _) => println!("accepted for gitleaks: {text}"),
            (Some(how), _) => println!("accepted in the {how}: {text}"),
            (None, Some(true)) => eprintln!("{level}: {text}, already pushed"),
            _ => eprintln!("{level}: {text}"),
        }
    }
    if leaks.more > 0 {
        eprintln!("{level}: and {} more", leaks.more);
    }
    if count + leaks.more == 0 {
        println!("ok no secrets found");
        return Ok(0);
    }
    eprintln!("{}", match (in_commits, pushed) {
        (false, _) => "Replace each real key at its provider if anyone else could read it. To see whether it was pushed: cz-rs scan --history".into(),
        (true, 0) => "No remote here has these commits. Take the secrets out of them, and replace each key that anyone else could read at its provider".into(),
        (true, n) => format!("{n} already pushed: replace those keys at their providers now. Removing the line or the commit does not undo the leak"),
    });
    Ok(i32::from(blocks))
}

fn approve(repo: &Repo) -> Result<i32, Error> {
    let requests = approve::pending(repo)?;

    let config = config::load(repo)?;
    let jobs = jobs::waiting(repo, &config)?;
    if requests.is_empty() && jobs.is_empty() {
        println!("ok nothing is waiting for approval");
        return Ok(0);
    }
    if !github::person_is_here() {
        let why = "approval needs a person at a terminal that no agent started";
        return Err(Error::Other(why.into()));
    }
    if !jobs.is_empty() {
        println!("This repo wants to run on your machine, at its git hooks:\n");
        for job in &jobs {
            println!("  {}", printable(job));
        }
        println!("\nThe scripts these commands call can change later without a new question.");
        if prompt::confirm("Allow these jobs until they change?") {
            jobs::accept(repo, &jobs)?;
            metrics::count(Count::Approval(Approval::Granted));
            println!("ok accepted {} jobs", jobs.len());
        } else {
            metrics::count(Count::Approval(Approval::Declined));
            println!("ok refused. To turn one off for yourself, see `jobs` in the docs");
        }
    }
    if requests.is_empty() {
        return Ok(0);
    }
    let context = approve::context(repo, &config, &requests)?;
    let branch = match context.branch.as_str() {
        "" => "on no branch (detached HEAD)".to_string(),
        name => format!("on branch {name}"),
    };
    let several = requests.len() > 1;
    let what = match several {
        true => format!("these {} things", requests.len()),
        false => "this".into(),
    };
    println!("An agent asks to do {what}, {branch}:\n");
    for (at, request) in requests.iter().enumerate() {
        if several {
            println!("{}.", at + 1);
        }
        if !request.dir.is_empty() {
            println!("  in {}:", printable(&request.dir));
        }
        println!("  {}\n", printable(&request.command));
        for line in &request.about {
            println!("  {}", printable(line));
        }
        if !request.about.is_empty() {
            println!();
        }
    }
    if !context.commits.is_empty() {
        println!("Commits not on any remote:");
        for commit in &context.commits {
            println!("  {}", printable(commit));
        }
    }
    for finding in &context.findings {
        println!("found: {}", printable(&finding.text));
    }
    if several {
        println!(
            "Your answer covers all {}, each for one use.",
            requests.len()
        );
    }
    if prompt::confirm("Allow this once?") {
        approve::grant(repo, &requests)?;
        metrics::count(Count::Approval(Approval::Granted));
        let commands = if several {
            "each command"
        } else {
            "the command"
        };
        println!("ok approved for ten minutes. Tell the agent to repeat {commands}");
    } else {
        approve::refuse(repo, &requests)?;
        metrics::count(Count::Approval(Approval::Declined));
        println!("ok refused");
    }
    Ok(0)
}

fn pause(repo: &Repo, seconds: u64, end: bool) -> Result<i32, Error> {
    if end {
        println!(
            "ok {}",
            match hooks::end_pause(repo)? {
                true => "the guard is active again",
                false => "there was no pause",
            }
        );
        return Ok(0);
    }
    if !github::person_is_here() {
        let why = "a pause needs a person at a terminal";
        return Err(Error::Other(why.into()));
    }
    let minutes = seconds.div_ceil(60);
    println!("For {minutes} minutes agents in this folder can push, force-push, merge, publish and discard work without asking. The git hooks still check each commit.\n");
    if prompt::confirm("Pause the guard?") {
        hooks::pause(repo, seconds)?;
        println!("ok paused for {minutes} minutes. End it earlier: cz-rs pause --end");
    } else {
        println!("ok nothing changed");
    }
    Ok(0)
}

fn run_by_hand(repo: &Repo, args: RunArgs) -> Result<i32, Error> {
    let config = config::load(repo)?;
    if config.jobs.is_empty() {
        println!("ok no jobs. Add one to cz-rs.toml, for example: [jobs.lint] run = \"<command>\"");
        return Ok(0);
    }
    let names = match args.names.is_empty() {
        true => vec![Hook::PreCommit.name().to_string()],
        false => args.names,
    };
    let known =
        |n: &String| config.jobs.contains_key(n) || Hook::ALL.iter().any(|hook| hook.name() == n);
    if let Some(name) = names.iter().find(|n| !known(n)) {
        let jobs: Vec<_> = config.jobs.keys().map(String::as_str).collect();
        let why = format!("no job {name:?}. There are: {}", jobs.join(", "));
        return Err(Error::Other(why));
    }
    if !args.trust {
        jobs::ensure_accepted(repo, &config)?;
    }
    let mut code = 0;
    for hook in Hook::ALL {
        let named = |n: &String| names.contains(n) || names.iter().any(|n| n == hook.name());
        let list = config
            .jobs
            .iter()
            .filter(|(n, job)| job.on == hook && named(n));
        let list: Vec<_> = list.collect();
        if list.is_empty() {
            continue;
        }
        let scope = match (&args.since, hook) {
            (_, Hook::CommitMsg) => {
                let why = "commit-msg jobs need a message, so they run only during a commit";
                return Err(Error::Other(why.into()));
            }
            (Some(from), _) => Scope::Since(from.clone()),
            _ if args.all => Scope::All,
            (_, Hook::PreCommit) => Scope::Staged,
            (_, Hook::PrePush) => Scope::Push(hooks::unpushed_tips(repo, "")),
        };
        code |= run_jobs(repo, &list, &scope)?;
    }
    Ok(code)
}

/// Our jobs, then lefthook when the repo uses it. `args` and `input` are what git gave the hook.
fn run_hook(
    repo: &Repo,
    config: &Config,
    hook: Hook,
    scope: &Scope,
    args: &[OsString],
    input: &str,
) -> Result<i32, Error> {
    jobs::ensure_accepted(repo, config)?;
    let list: Vec<_> = config.jobs.iter().filter(|(_, j)| j.on == hook).collect();
    let code = run_jobs(repo, &list, scope)?;
    if code != 0 {
        metrics::count(Count::Refused(Rule::JobFailed));
        return Ok(code);
    }
    let passed = lefthook::run(repo, hook.name(), args, input, &mut |text| {
        let mut screen = io::stdout();
        let _ = screen.write_all(text).and_then(|()| screen.flush());
    })?;
    if !passed {
        metrics::count(Count::Refused(Rule::JobFailed));
    }
    Ok(i32::from(!passed))
}

fn import(repo: &Repo, file: Option<PathBuf>) -> Result<i32, Error> {
    let found = lefthook::import(repo, file.as_deref())?;
    print!("{}", found.jobs);
    for what in &found.left {
        eprintln!("not translated: {what}");
    }
    eprintln!("next: put the jobs you want in cz-rs.toml and commit it, remove the lefthook files, then run: lefthook uninstall; cz-rs setup; cz-rs approve");
    Ok(0)
}

fn run_jobs(repo: &Repo, list: &[(&String, &jobs::Job)], scope: &Scope) -> Result<i32, Error> {
    let passed = jobs::run(repo, list, scope, &mut |done| {
        let head = format!("{} {:.1}s", done.name, done.took.as_secs_f32());
        match done.state {
            State::Passed => println!("ok {head}"),
            State::Skipped(why) => println!("skipped {}: {why}", done.name),
            State::Failed(why) => eprintln!("failed {head}: {why}"),
            State::Fixed(files, kept) => {
                let note = match kept {
                    0 => String::new(),
                    n => format!(". Your unstaged text in {n} of them stays"),
                };
                println!("fixed {head}: {}{note}", files.join(" "));
            }
        }
    })?;
    Ok(i32::from(!passed))
}

/// Shows control characters instead of obeying them, so a command cannot hide part of itself.
fn printable(text: &str) -> String {
    let escape = |c: char| match c {
        '\n' => "\n  ".to_string(),
        c if c.is_control() => c.escape_default().to_string(),
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
            c.escape_unicode().to_string()
        }
        c => c.to_string(),
    };
    text.chars().map(escape).collect()
}

fn agent_hook(repo: Repo, global: bool, started: Instant) -> Result<i32, Error> {
    let review = move |say: &dyn Fn(Option<String>)| {
        let mut input = Vec::new();
        // A failed read leaves partial input, which is then denied as unreadable.
        let _ = io::stdin().read_to_end(&mut input);
        let input = String::from_utf8_lossy(&input);
        let Some(seen) = hooks::agent_event(&repo, &input, global) else {
            return say(None);
        };
        say(seen.answer.clone());
        metrics::hook(&seen, started.elapsed());
    };
    let limit = Duration::from_secs(5);
    let answered = hooks::answer_within(limit, review, |answer| {
        if let Some(answer) = answer {
            println!("{answer}");
        }
    });
    if !answered {
        // In a thread of its own again: what stopped the answer can stop this too.
        let count = move |say: &dyn Fn(Option<String>)| {
            let failed = hooks::Reviewed {
                answer: Some(String::new()),
                refused: Some(Rule::HookFailed),
                caller: None,
            };
            metrics::hook(&failed, started.elapsed());
            say(None);
        };
        hooks::answer_within(Duration::from_millis(500), count, |_| {});
    }
    Ok(0)
}
