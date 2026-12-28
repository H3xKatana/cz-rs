#!/usr/bin/env bash
# Runs a command in the sandbox with the built cz-rs and cz on PATH: 1 GB, 2 minutes, no network.
# Build first with `dev/cargo.sh build`. Example: dev/run.sh python3 stress.py
set -euo pipefail
source "$(dirname "$0")/lib.sh"
in_docker 1g 120 -i --network none -- sh -c "PATH=$target/debug:\$PATH; exec \"\$@\"" sh "$@"
