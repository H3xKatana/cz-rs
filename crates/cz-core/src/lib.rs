//! Commit rules, the agent guard and git hooks, without any terminal code.
//! The `cz-rs` command is one front end; an editor or agent plugin can be another.
//!
//! ```
//! use cz_core::{commit, config, guard, Message, Repo};
//!
//! # fn main() -> Result<(), cz_core::Error> {
//! assert!(guard::inspect("git commit -m wip").is_some());
//!
//! let repo = Repo::at(".");
//! let rules = config::load(&repo)?;
//! let message = Message::parse("fix(api): close the socket on timeout")?;
//! let (message, warnings) = commit::prepare(&rules, &message)?;
//! # assert!(warnings.is_empty() && message.kind == "fix");
//! # Ok(())
//! # }
//! ```

// Front ends own the terminal, see above.
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod approve;
pub mod brief;
pub mod changelog;
pub mod commit;
pub mod config;
pub mod doctor;
pub mod flow;
mod gh;
pub mod git;
pub mod global;
pub mod guard;
pub mod hooks;
pub mod host;
pub mod identity;
pub mod issue;
pub mod jobs;
pub mod lefthook;
pub mod message;
pub mod metrics;
pub mod owners;
pub mod pr;
pub mod protect;
pub mod queue;
pub mod release;
pub mod scan;
pub mod setup;
pub mod split;
pub mod stack;
mod template;
pub mod trees;
pub mod undo;
pub mod upgrade;
pub mod versions;
pub mod watch;

pub use config::{Config, Level, Mode};
pub use git::Repo;
pub use message::{Finding, Message};

#[derive(Debug)]
pub enum Error {
    /// The message broke at least one blocking rule.
    Rejected(Vec<Finding>),
    NothingStaged,
    /// Git or one of its hooks refused; holds what they printed.
    Refused(String),
    /// The commit was refused and its attempt is kept. `with` holds the options that would
    /// correct the message, empty when it is not at fault.
    Retry {
        why: String,
        with: String,
        rules: Vec<metrics::Rule>,
    },
    /// Nothing was published: a person has to approve it first. Says how.
    NeedsApproval(String),
    Other(String),
}

impl Error {
    /// The rules behind a refusal, as far as it names them.
    pub(crate) fn rules(&self) -> Vec<metrics::Rule> {
        match self {
            Self::Rejected(found) => found.iter().map(|f| f.rule).collect(),
            Self::Retry { rules, .. } => rules.clone(),
            _ => Vec::new(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(found) => {
                let lines: Vec<_> = found.iter().map(|x| x.text.as_str()).collect();
                f.write_str(&lines.join("\nerror: "))
            }
            Self::NothingStaged => f.write_str("nothing is staged. Run: git add <files>"),
            Self::Refused(text) => write!(f, "git refused the commit:\n{text}"),
            Self::Retry { why: text, .. } | Self::NeedsApproval(text) | Self::Other(text) => {
                f.write_str(text)
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(text: String) -> Self {
        Self::Other(text)
    }
}
