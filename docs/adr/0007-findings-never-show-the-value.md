# 0007. A finding names the place and the kind, never the value

- Status: accepted
- Recorded: 2026-12-28, after the code was written

## Context

The scanner looks for secrets and personal data. Its output is read by agents and lands in terminals, logs and agent transcripts.

## Decision

A finding is the file, the line and the kind, for example `s.py:1: GitHub token`. The value is never printed, not even in part.

## Options rejected

- **Print the value, or its first characters.** The reason is not recorded in the spec, which only sets the rule (S5). A printed secret would have a second copy to clean up.

## Consequences

- The reader has to open the file to judge a false alarm.
- A finding inside a file with very long lines is harder to locate.
- The hash of the value is not printed either, so there is no way to allow one value. Exceptions are per file or folder (`allow_paths`).

## Sources

- [SPEC-safety.md](../specs/SPEC-safety.md), S5
- `crates/cz-core/src/scan.rs`, test `s1_s5_a_staged_secret_blocks_every_way_to_commit_and_is_never_printed`
