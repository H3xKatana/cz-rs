# Security

Report a problem in private: [open a security advisory](https://github.com/H3xKatana/cz-rs/security/advisories/new). Please do not open a public issue. Include the version, the command and what happened. Leave out real secrets.

Fixes go into the latest release. Older versions get none.

## What counts

- A secret that `cz-rs` prints, stores or sends somewhere.
- Code from a repository or a command line that `cz-rs` runs without being asked.
- Input that makes a hook use unbounded memory or time.
- `cz-rs approve` accepting an action nobody approved.

The agent guard is a guardrail, not a security boundary. A command it does not recognise is a normal bug: open an issue for it. The same goes for a secret format the scanner misses.

## Check a download

Each release has a `SHA256SUMS` file. Releases after 0.1.0 also have a build attestation:

```sh
gh attestation verify cz-rs-x86_64-unknown-linux-musl.tar.gz --repo H3xKatana/cz-rs
```
