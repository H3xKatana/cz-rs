#!/usr/bin/env bash
# Runs cargo in Docker, so Rust is not needed on the host. Example: dev/cargo.sh test --workspace
set -euo pipefail
source "$(dirname "$0")/sandbox/docker.sh"
use_image cz-rs-dev "$root/dev/sandbox"
in_docker 4g 900 -- cargo "$@"
