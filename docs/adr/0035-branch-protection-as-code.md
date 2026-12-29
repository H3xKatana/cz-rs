# 0035. Keep branch protection in `cz-rs.toml` and only ever add to the server

- Status: accepted
- Recorded: 2026-12-28

## Context

Branch protection lives in the settings of each repo on GitHub, where it is invisible in review and not checked before a push. Applying it from a file changes safety settings that other people may depend on, and a wrong rule can stop every merge.

GitHub has two systems. Classic branch protection has one rule per branch, exempts admins by default and is readable only by admins. Rulesets add up, bind admins too unless they are on a bypass list, and are readable by everyone who can read the repo.

## Decision

- `[protect]` in `cz-rs.toml` names branches and a small set of rules. The same table feeds the local push check and the server.
- On GitHub we write rulesets, one for each pattern, named `cz-rs: <pattern>`. All other rulesets count when we compare, and we never write to them.
- A key that is absent means "not mentioned", so it is never lowered. A key that is present is applied, and a lower value is shown as weaker.
- Applying always asks a person, also when the `approval` rule is off, and reads the result back.
- A rule that could lock everybody out is a warning in the text the person approves, not a refusal: an admin can still edit the ruleset, and we cannot always tell.
- A local check is help, not enforcement. Every document says so.
- The host does the reading and writing behind the trait of [0032](0032-remote-hosts.md). A host without it answers that it cannot. On GitHub the code is in `gh/rulesets.rs`.
- `cz-rs setup` installs the `pre-push` hook only when `[protect]`, `code-owner`, a job or lefthook needs it, so nobody gets another hook by default. Strict mode does not switch either on.

## Options rejected

- **Classic branch protection.** A write replaces the whole rule, so another person's settings are easy to lose. It cannot be read in CI without an admin token.
- **One ruleset for all patterns.** GitHub applies the rules of a set to all its branches, so branches with different rules need different sets.
- **Delete the ruleset when a pattern leaves the file.** A lost line in a file would remove protection. We report it instead.
- **Add the admin to the bypass list by default.** It would make the rules weaker than the file says. An entry that someone adds by hand is kept.
- **Guess the user from the git name or the remote URL.** Neither names an account.

## Consequences

- A repo that uses only classic branch protection shows as different until it has rulesets.
- Hand-made changes to our own ruleset survive, except where the file says otherwise.
- A new host implements `protection` and `protect`. It names places for its CODEOWNERS file only when its patterns mean the same as GitHub's, see the spec.

## Sources

- [SPEC-protect.md](../specs/SPEC-protect.md), section Facts, with the links
- `crates/cz-core/src/protect.rs`, `owners.rs`, `gh/rulesets.rs`
