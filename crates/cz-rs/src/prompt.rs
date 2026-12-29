use crate::CommitArgs;
use cz_core::{Config, Level, Message};
use inquire::{validator::Validation, InquireError, Select, Text};

pub struct Answers {
    pub kind: String,
    pub scope: Option<String>,
    pub subject: String,
    pub body: Option<String>,
    pub breaking: Option<String>,
    pub closes: Vec<String>,
    pub refs: Vec<String>,
}

impl Answers {
    pub fn into_message(self) -> Message {
        let mut parts = Vec::new();
        parts.extend(self.body.filter(|b| !b.trim().is_empty()));
        let mut footers = Vec::new();
        if let Some(what) = &self.breaking {
            footers.push(format!("BREAKING CHANGE: {what}"));
        }
        let closes = self.closes.iter().map(|issue| ("Closes", issue));
        let refs = self.refs.iter().map(|issue| ("Refs", issue));
        for (word, issue) in closes.chain(refs) {
            let local = !issue.is_empty() && issue.chars().all(|c| c.is_ascii_digit());
            footers.push(format!("{word} {}{issue}", if local { "#" } else { "" }));
        }
        if !footers.is_empty() {
            parts.push(footers.join("\n"));
        }
        Message {
            kind: self.kind,
            scope: self.scope.filter(|s| !s.is_empty()),
            breaking: self.breaking.is_some(),
            subject: self.subject.trim().into(),
            body: parts.join("\n\n"),
            plain: false,
        }
    }
}

fn first_block(
    config: &Config,
    kind: &str,
    scope: &Option<String>,
    subject: &str,
) -> Option<String> {
    let message = Message {
        kind: kind.into(),
        scope: scope.clone(),
        subject: subject.trim().into(),
        ..Message::default()
    };
    let found = message.check(config);
    found
        .into_iter()
        .find(|f| f.level == Level::Block)
        .map(|f| f.text)
}

fn optional(label: &str, given: &Option<String>) -> Result<Option<String>, InquireError> {
    if given.is_some() {
        return Ok(given.clone());
    }
    let text = Text::new(label)
        .with_help_message("Enter to skip")
        .prompt()?;
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

/// Asks for whatever the flags did not provide.
pub fn ask(args: &CommitArgs, config: &Config) -> Result<Answers, InquireError> {
    let kind = match &args.kind {
        Some(kind) => kind.clone(),
        None => {
            let width = config.types.keys().map(String::len).max().unwrap_or(0);
            let rows = config
                .types
                .iter()
                .map(|(k, about)| format!("{k:width$}  {about}"));
            let row = Select::new("Type", rows.collect()).prompt()?;
            row.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string()
        }
    };
    let scope = if args.scope.is_none() && !config.scopes.is_empty() {
        Select::new("Scope", config.scopes.clone())
            .with_help_message("Esc for none")
            .prompt_skippable()?
    } else {
        optional("Scope", &args.scope)?
    };
    // A bad --type or --scope can't be fixed at the subject prompt, so stop here.
    if let Some(text) = first_block(config, &kind, &scope, "placeholder") {
        return Err(InquireError::Custom(text.into()));
    }
    let subject = match &args.subject {
        Some(subject) => subject.clone(),
        None => {
            let (config, kind, scope) = (config.clone(), kind.clone(), scope.clone());
            // Checked here, so a rejected subject can be edited instead of retyped.
            Text::new("What changed")
                .with_validator(move |subject: &str| {
                    Ok(match first_block(&config, &kind, &scope, subject) {
                        Some(text) => Validation::Invalid(text.into()),
                        None => Validation::Valid,
                    })
                })
                .prompt()?
        }
    };
    let body = optional("Why", &args.body)?;
    let breaking = optional("Breaking change", &args.breaking)?;
    let closes = if args.closes.is_empty() {
        let text = optional("Closes issue", &None)?.unwrap_or_default();
        let issues = text.split([',', ' ']).filter(|s| !s.is_empty());
        issues.map(Into::into).collect()
    } else {
        args.closes.clone()
    };
    Ok(Answers {
        kind,
        scope,
        subject,
        body,
        breaking,
        closes,
        refs: args.refs.clone(),
    })
}

/// Asks a yes or no question. Anything but a clear yes is a no.
pub fn confirm(question: &str) -> bool {
    inquire::Confirm::new(question)
        .with_default(false)
        .prompt()
        .unwrap_or(false)
}
