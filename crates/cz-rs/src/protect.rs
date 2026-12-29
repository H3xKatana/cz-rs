//! `protect`.

use crate::github::person;
use cz_core::{config, protect, Error, Repo};

/// Exit code when the server and the file differ.
const DIFFERS: i32 = 3;

pub fn protect(repo: &Repo, apply: bool) -> Result<i32, Error> {
    let drift = if apply {
        protect::apply(repo, &config::load(repo)?, person())?
    } else {
        None
    };
    if let Some(done) = drift {
        for note in &done.notes {
            println!("note: {note}");
        }
        println!(
            "ok {} now has these rules:\n{}",
            done.slug,
            done.text.trim_end()
        );
        return Ok(0);
    }
    let Some(drift) = protect::compare(repo)? else {
        println!("ok cz-rs.toml protects no branch. To start, add [protect.main]");
        return Ok(0);
    };
    for note in &drift.notes {
        println!("note: {note}");
    }
    let branches = drift.branches.join(", ");
    if drift.text.is_empty() {
        println!(
            "ok {} has the rules from cz-rs.toml for {branches}",
            drift.slug
        );
        return Ok(0);
    }
    print!("{} differs from cz-rs.toml:\n{}", drift.slug, drift.text);
    for warning in &drift.warnings {
        eprintln!("warning: {warning}");
    }
    eprintln!("Change the server with: cz-rs protect --apply");
    Ok(DIFFERS)
}
