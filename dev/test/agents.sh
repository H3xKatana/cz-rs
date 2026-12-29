#!/usr/bin/env bash
# Runs real coding agents against a scripted model and checks that the installed hook steers them
# to a clean commit. No account and no network: 1 GB, 5 minutes. Build first with `dev/cargo.sh build`.
# Example: dev/test/agents.sh claude pi. Without names it tests all four.
set -euo pipefail
source "$(dirname "$0")/../sandbox/docker.sh"
use_image cz-rs-agents "$root/crates/cz-rs/tests/agents"
in_docker 1g 300 --network none -e PATH="$target/debug:/usr/local/bin:/usr/bin:/bin" -- \
  bash crates/cz-rs/tests/agents/check.sh "$@"
