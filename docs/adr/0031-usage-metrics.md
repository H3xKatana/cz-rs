# 0031. Count usage on the user's machine, share only on request

- Status: accepted
- Recorded: 2026-12-28

## Context

The maintainer wants to know whether the tool helps and which rule gets in the way. The tool reads private repos and looks for secrets, so users must be able to trust it completely.

What others do:

| Tool | Default | Notes |
|---|---|---|
| Go | Counts locally, uploads only after opt-in | No ids, weekly totals, only listed counters [1] |
| Homebrew | Uploads, shows a notice first | Moved from Google Analytics to a database in the EU [2] [3] |
| .NET | Uploads | Sends a hash of the network card address and of the working folder [4] |
| Next.js, Astro | Upload | One command or variable turns it off [5] [6] |
| GitHub CLI | Uploads since April 2026 | Sends a `device_id`. Has a mode that prints the payload [7] |

What caused complaints:

- **On by default.** The Go team first proposed opt-out. After the public discussion it changed to opt-in, and "by far the most common suggestion" was to do so [8]. Homebrew [9] and GitHub CLI [10] met the same objection.
- **A third party that profiles people.** Homebrew had to offer a separate switch for people who objected to Google only, and later deleted the old data [3].

What European rules expect:

- Consent needs a clear action. Silence and pre-ticked boxes do not count (GDPR, recital 32) [11].
- Withdrawing is as easy as consenting, at any time (GDPR, article 7) [12].
- Data that stays on the device is outside article 5(3) of the ePrivacy Directive. Sending it, or something derived from it, is inside (EDPB guidelines 2/2023, paragraphs 44 and 53) [13]. We assume that sharing needs opt-in consent, also where the numbers are anonymous. This is a reading by developers, not legal advice.

## Decision

- **Count locally by default, with a notice in `cz-rs setup`.** Share only after a person agrees at a terminal, as in Go.
- **Make private data impossible, not filtered.** `metrics::Count` is a closed list of labels. Output is built from that list, never from file names or contents.
- **One file per label and week, one byte per event.** The length is the count. Appending one byte needs no lock, works between processes, and stores neither order nor time. The file system does keep the time of the last change of each file.
- **Settings in `~/.config/cz-rs/metrics.toml`**, apart from `config.toml` and `cz-rs.toml`. A repo has no key to set, and the commands can write the file without losing comments in the main one. A file that cannot be read means off.
- **`DO_NOT_TRACK` and CI switch off local counts too.** Someone who sets it should not have to learn our definition of tracking.
- **Round shared numbers and drop those below 5.** An exact set of numbers can work like a fingerprint, and a rare rule can point to one person.
- **Send with the installed `curl`, only on command.** No HTTP library, and no address in the code.
- **No id, not even a random one.** The cost: nobody can count users, only reports.

## Options rejected

- **Opt-out sharing.** More data, and the wrong promise for a tool that reads secrets.
- **No sharing at all.** The safest choice, but then the maintainer learns only from issues.
- **An event log.** One append for each command, but it holds an ordered trace of someone's work and needs compaction.
- **One file with all counts.** Needs a lock. A process that stops while it holds the lock makes every hook wait.
- **A `[metrics]` table in `config.toml`.** The same parser reads a repo's `cz-rs.toml`, so each key would need a rule that ignores the repo.
- **Weekly sending in the background.** Possible later. Without a server there is nothing to test it against, and a tool that opens connections by itself needs its own decision.

## Open: where shared counts go

| | Own small endpoint | GitHub issue or discussion | Hosted analytics |
|---|---|---|---|
| Cost | About 0 to 5 dollars a month at a serverless host [14] | 0 | 0 up to a free limit, for example a million events a month [15] |
| Privacy | Best: we decide not to store IP addresses. The host still sees them | Worst: the post is public under the user's account | A third party sees IP addresses and may add its own ids |
| Upkeep | A few dozen lines, abuse limits, a published retention rule | Almost none, but the numbers need a script | Little, plus a contract for data processing |

Recommendation: an own endpoint that accepts only this schema, adds the numbers to weekly totals and stores no raw report and no IP address. Publish the totals. Start it when somebody will read the numbers.

## Consequences

- Shared data comes from people who opt in, so it does not represent all users. Go accepts the same limit [8].
- Reports can be forged. Totals show trends, not facts.
- A report sent twice, after a lost answer, is counted twice, because nothing links two reports.
- The server sees an IP address with each request, whatever the payload says. The tool says so before the user agrees.
- A guard refusal is matched to its rule by the start of its text, in `guard::rule`. A new refusal without an entry there counts as `other`.
- The agent hook answers first and counts after that, for at most half a second. Agents let a command run when a hook fails, so a home folder that hangs must not hold the answer back.

## Sources

1. https://go.dev/doc/telemetry and https://github.com/golang/go/issues/58894
2. https://docs.brew.sh/Analytics
3. https://brew.sh/2023/02/16/homebrew-4.0.0/ and https://brew.sh/2023/07/20/homebrew-4.1.0/
4. https://learn.microsoft.com/en-us/dotnet/core/tools/telemetry
5. https://nextjs.org/telemetry
6. https://astro.build/telemetry/
7. https://docs.github.com/en/github-cli/github-cli/github-cli-telemetry
8. https://research.swtch.com/telemetry-opt-in
9. https://news.ycombinator.com/item?id=34817222
10. https://news.ycombinator.com/item?id=47862331
11. https://eur-lex.europa.eu/legal-content/EN/TXT/HTML/?uri=CELEX:32016R0679
12. https://gdpr-info.eu/art-7-gdpr/
13. https://www.edpb.europa.eu/system/files/2024-10/edpb_guidelines_202302_technical_scope_art_53_eprivacydirective_v2_en_0.pdf, read as HTML at https://www.headlesslaw.com/eprivacy/level-3/guidelines/edpb-02-2023-eprivacy-article-5-3-technical-scope
14. https://developers.cloudflare.com/workers/platform/pricing/, as one example
15. https://posthog.com/pricing, as one example
