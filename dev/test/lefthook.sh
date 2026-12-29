#!/usr/bin/env bash
# Compares cz-rs with the real lefthook on a few configurations.
# Build first with `dev/cargo.sh build`. Usage: dev/test/lefthook.sh <folder with the Linux program lefthook>
set -euo pipefail
source "$(dirname "$0")/../sandbox/docker.sh"
use_image cz-rs-dev "$root/dev/sandbox"
tool="$(realpath "$1")"
shift
in_docker 1g 120 --network none -v "$tool:/lefthook:ro" -- sh -c "PATH=$target/debug:\$PATH; exec python3 dev/test/lefthook.py \"\$@\"" sh "$@"
