#!/usr/bin/env bash
# Runs a command in the sandbox with the built cz-rs and cz on PATH: 1 GB, 2 minutes, no network.
# Build first with `dev/cargo.sh build`. Example: dev/run.sh cz-rs --help
# PROFILE=release takes the release build instead.
set -euo pipefail
source "$(dirname "$0")/sandbox/docker.sh"
use_image cz-rs-dev "$root/dev/sandbox"
in_docker 1g 120 -i --network none -- sh -c "PATH=$target/${PROFILE:-debug}:\$PATH; exec \"\$@\"" sh "$@"
