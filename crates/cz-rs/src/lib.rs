//! Command line front end for `cz-core`.

mod prompt;

use clap::{Args, Parser, Subcommand};
use cz_core::setup::Agent;
use cz_core::{commit, config, hooks, setup, Config, Error, Finding, Message, Repo};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal, Read},
    iter,
    path::PathBuf,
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
    },
    #[command(hide = true)]
    AgentHook,
    #[command(hide = true)]
    CommitMsg { file: PathBuf },
    #[command(external_subcommand)]
    Git(Vec<OsString>),
}

#[derive(Args, Default)]
struct CommitArgs {
    /// Whole message, as in `git commit -m`; repeat for more paragraphs
    #[arg(short, long, allow_hyphen_values = true, conflicts_with_all = ["kind", "scope", "subject", "body", "breaking", "closes"])]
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
    /// Repeat the last failed commit, with its message and options
    #[arg(long, exclusive = true)]
    retry: bool,
    /// Print the message without committing
    #[arg(long)]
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
            if matches!(e, Error::Refused(_)) {
                eprintln!("Fix it, then run: cz-rs commit --retry");
            }
            1
        }
    }
}

fn start() -> Result<i32, Error> {
    let mut args: Vec<OsString> = env::args_os().skip(1).collect();
    let mut dir = PathBuf::from(".");
    while args.len() >= 2 && args[0] == "-C" {
        dir.push(&args[1]);
        args.drain(..2);
    }
    let repo = Repo::at(dir);
    let ours = ["-h", "--help", "-V", "--version"];
    if let Some(first) = args.first().map(|a| a.to_string_lossy()) {
        if first.starts_with('-') && !ours.contains(&first.as_ref()) {
            return Ok(repo.passthrough(&args)?);
        }
    }
    let name = OsString::from("cz-rs");
    match Cli::parse_from(iter::once(name).chain(args)).command {
        None => commit(&repo, CommitArgs::default()),
        Some(Cmd::Commit(args)) => commit(&repo, args),
        Some(Cmd::Setup { agents, undo }) => setup(&repo, agents, undo),
        Some(Cmd::AgentHook) => agent_hook(),
        Some(Cmd::CommitMsg { file }) => {
            warn(&hooks::commit_msg(&repo, &config::load(&repo)?, &file)?);
            Ok(0)
        }
        Some(Cmd::Git(args)) => Ok(repo.passthrough(&args)?),
    }
}

fn warn(findings: &[Finding]) {
    for finding in findings {
        eprintln!("warning: {}", finding.text);
    }
}

fn commit(repo: &Repo, args: CommitArgs) -> Result<i32, Error> {
    let config = config::load(repo)?;
    let done = if args.retry {
        commit::retry(repo, &config)?
    } else if args.dry_run {
        let (message, warnings) = commit::prepare(&config, &message(&args, &config)?)?;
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
        commit::commit(repo, &config, &message(&args, &config)?, git_args)?
    };
    warn(&done.warnings);
    println!("ok {} {}", done.hash, done.header);
    Ok(0)
}

fn message(args: &CommitArgs, config: &Config) -> Result<Message, Error> {
    if !args.message.is_empty() {
        return Ok(Message::parse(&args.message.join("\n\n"))?);
    }
    let answers = match (&args.kind, &args.subject) {
        (Some(_), Some(subject)) if subject.contains('\n') => {
            let why = "--subject must be one line. Put the rest in --body";
            return Err(Error::Other(why.into()));
        }
        (Some(kind), Some(subject)) => prompt::Answers {
            kind: kind.clone(),
            scope: args.scope.clone(),
            subject: subject.clone(),
            body: args.body.clone(),
            breaking: args.breaking.clone(),
            closes: args.closes.clone(),
        },
        _ if !io::stdin().is_terminal() || !io::stderr().is_terminal() => {
            let why = "--type and --subject are required without a terminal";
            return Err(Error::Other(why.into()));
        }
        _ => prompt::ask(args, config).map_err(|e| Error::Other(e.to_string()))?,
    };
    Ok(answers.into_message())
}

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
    if let Some(path) = report.by_hand.as_ref().map(short) {
        return Err(Error::Other(if undo {
            format!("{path} is not ours to edit. Remove its cz-rs line by hand")
        } else {
            let line = setup::HOOK_LINE;
            format!("{path} is not ours to edit. Add this line to it, then run setup again: {line}")
        }));
    }
    if undo {
        println!("ok hooks removed");
        return Ok(0);
    }
    let names: Vec<_> = agents.iter().map(|a| a.name()).collect();
    println!("ok hooks active in this repo: git {}", names.join(" "));
    if agents.contains(&Agent::Codex) {
        println!("codex: approve the hook once with /hooks, it stays off until then");
    }
    if agents.contains(&Agent::Pi) {
        println!("pi: trust this project when asked, the hook stays off until then");
    }
    Ok(0)
}

fn agent_hook() -> Result<i32, Error> {
    let mut input = Vec::new();
    // A failed read leaves partial input, which is then denied as unreadable.
    let _ = io::stdin().read_to_end(&mut input);
    if let Some(reason) = hooks::agent_event(&String::from_utf8_lossy(&input)) {
        println!("{}", hooks::denial(&reason));
    }
    Ok(0)
}
