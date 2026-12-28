#!/usr/bin/env bash
# Runs cargo in Docker, so Rust is not needed on the host.
set -euo pipefail
source "$(dirname "$0")/lib.sh"
in_docker 4g 900 -- cargo "$@"
