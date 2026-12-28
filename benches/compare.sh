#!/usr/bin/env bash
# Compares cz-rs with npm commit tools, with the limits of dev/run.sh. Only the image build uses
# the network. Build first with `dev/cargo.sh build --release`.
set -euo pipefail
here="$(dirname "$0")"
source "$here/../dev/lib.sh"
base="$image"
image="cz-rs-compare:${base#*:}-$(sha256sum < "$here/compare.Dockerfile" | cut -c1-12)"
docker image inspect "$image" >/dev/null 2>&1 ||
  docker build -q -t "$image" --build-arg "BASE=$base" - < "$here/compare.Dockerfile" >/dev/null
in_docker 1g 120 -i --network none -- sh -c "PATH=$target/release:\$PATH; exec \"\$@\"" sh python3 -B benches/compare.py "$@"
