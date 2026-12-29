//! `cz-rs stats`: shows, deletes and shares the usage counts.

use crate::{github, prompt};
use clap::{Args, Subcommand};
use cz_core::{
    metrics::{self, Counted, Payload, Settings, Week},
    Error,
};
use std::collections::BTreeMap;

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true, disable_help_subcommand = true)]
pub struct StatsArgs {
    /// Print the exact counts of every week, for export
    #[arg(long)]
    json: bool,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Count again
    On,
    /// Stop counting and sharing
    Off,
    /// Delete every count
    Reset,
    /// Show what would be shared, and whether it is
    #[command(disable_help_subcommand = true)]
    Share {
        #[command(subcommand)]
        action: Option<Share>,
    },
}

#[derive(Subcommand)]
enum Share {
    /// Allow sharing. Needs a terminal
    On {
        /// Where to send, starting with https://
        address: Option<String>,
    },
    /// Stop sharing
    Off,
    /// Send last week's rounded counts once
    Send,
}

pub fn run(args: &StatsArgs) -> Result<i32, Error> {
    match &args.action {
        None if args.json => println!("{}", metrics::export()?),
        None => show()?,
        Some(Action::On) => {
            change(|s| s.record = true)?;
            match metrics::store() {
                Ok(_) => println!("ok counting, on this machine only"),
                Err(why) => println!("ok turned on, but nothing is counted now: {why}"),
            }
        }
        Some(Action::Off) => {
            change(|s| (s.record, s.share) = (false, false))?;
            println!("ok nothing is counted or shared. Delete old counts: cz-rs stats reset");
        }
        Some(Action::Reset) => {
            metrics::reset()?;
            println!("ok every count is deleted");
        }
        Some(Action::Share { action }) => match action {
            None => preview()?,
            Some(Share::On { address }) => allow(address.as_deref())?,
            Some(Share::Off) => {
                change(|s| s.share = false)?;
                println!("ok sharing is off");
            }
            Some(Share::Send) => match metrics::send()? {
                Some(sent) => println!("ok sent the week of {}", sent.week),
                None => println!("ok nothing to send: last week is empty or already sent"),
            },
        },
    }
    Ok(0)
}

fn change(how: impl FnOnce(&mut Settings)) -> Result<(), Error> {
    let mut settings = Settings::load()?;
    how(&mut settings);
    Ok(settings.save()?)
}

/// Whether counts can leave this machine now, in a few words.
fn sharing() -> Result<&'static str, Error> {
    let settings = Settings::load()?;
    Ok(match metrics::forbidden() {
        Some(_) => "off",
        None if !settings.record || !settings.share => "off",
        None if settings.may_send() => "on",
        None => "allowed, but no address is set",
    })
}

fn preview() -> Result<(), Error> {
    println!("sharing: {}", sharing()?);
    let (last, now) = (Week::last(), Week::now());
    if let Some(payload) = Payload::of(last)? {
        println!("`cz-rs stats share send` would send this:");
        println!("{}", payload.text());
    } else if let Some(payload) = Payload::of(now)? {
        println!("no full week yet. This week so far:");
        println!("{}", payload.text());
    } else {
        println!("too little to share. Counts below 5 are left out");
    }
    Ok(())
}

fn allow(address: Option<&str>) -> Result<(), Error> {
    if let Some(why) = metrics::forbidden() {
        return Err(Error::Other(format!("sharing stays off: {why}")));
    }
    if !github::person_is_here() {
        let why = "only a person at a terminal can turn sharing on";
        return Err(Error::Other(why.into()));
    }
    let mut settings = Settings::load()?;
    if let Some(address) = address {
        metrics::check_address(address)?;
        settings.address = address.into();
    }
    preview()?;
    println!(
        "Nothing is sent until you run `cz-rs stats share send`. The server sees your IP address."
    );
    match settings.address.as_str() {
        "" => println!("No address is set, so nothing can be sent yet."),
        address => println!("Address: {address}"),
    }
    if !prompt::confirm("Allow sharing these rounded counts?") {
        println!("ok sharing stays as it was");
        return Ok(());
    }
    (settings.record, settings.share) = (true, true);
    settings.save()?;
    println!("ok sharing is {}. Stop: cz-rs stats share off", sharing()?);
    Ok(())
}

fn show() -> Result<(), Error> {
    let weeks = metrics::weeks()?;
    if let Err(why) = metrics::store() {
        println!("nothing is counted now: {why}");
    }
    let Some(first) = weeks.first() else {
        println!("no counts yet");
        return Ok(());
    };
    println!(
        "since {}, on this machine only. Sharing: {}",
        first.week,
        sharing()?
    );
    let total = Total::of(&weeks);
    let (first, again) = (
        total.one("commit", "first-time"),
        total.one("commit", "after-retry"),
    );
    if first + again > 0 {
        let all = first + again;
        println!("commits: {all}, {first} at the first try, {again} after a refusal");
    }
    total.list("refused by", "refused");
    total.list("warned by", "warned");
    let [allowed, asked, refused] = ["allowed", "asked", "refused"].map(|l| total.one("hook", l));
    let checked = allowed + asked + refused;
    if checked > 0 {
        println!("agent commands: {checked}, {refused} refused, {asked} asked");
        let fast = total.one("hook-time", "under-10ms") + total.one("hook-time", "under-50ms");
        println!("hook time: under 50 ms for {}%", fast * 100 / checked);
    }
    total.list("approvals", "approval");
    Ok(())
}

/// All weeks added up.
struct Total(BTreeMap<(&'static str, &'static str), u64>);

impl Total {
    fn of(weeks: &[Counted]) -> Self {
        let mut total = BTreeMap::new();
        for (group, counts) in weeks.iter().flat_map(|w| &w.counts) {
            for (label, n) in counts {
                *total.entry((*group, *label)).or_default() += n;
            }
        }
        Self(total)
    }

    fn one(&self, group: &'static str, label: &'static str) -> u64 {
        self.0.get(&(group, label)).copied().unwrap_or(0)
    }

    /// Prints one group, the largest count first.
    fn list(&self, title: &str, group: &str) {
        let mut found: Vec<_> = self.0.iter().filter(|((g, _), _)| *g == group).collect();
        found.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        let found: Vec<_> = found.iter().map(|((_, l), n)| format!("{l} {n}")).collect();
        if !found.is_empty() {
            println!("{title}: {}", found.join(", "));
        }
    }
}
