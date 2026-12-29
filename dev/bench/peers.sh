#!/usr/bin/env bash
# Compares cz-rs with lefthook, gitleaks and commitlint, with the limits of dev/run.sh. Only the
# image builds use the network. Build first with `dev/cargo.sh build --release`.
set -euo pipefail
here="$(dirname "$0")"
source "$here/../sandbox/docker.sh"
use_image cz-rs-dev "$root/dev/sandbox"
for step in compare peers; do
  base="$image"
  image="cz-rs-$step:${base#*:}-$(git hash-object "$here/$step.Dockerfile" | cut -c1-12)"
  docker image inspect "$image" >/dev/null 2>&1 ||
    docker build -q -t "$image" --build-arg "BASE=$base" - < "$here/$step.Dockerfile" >/dev/null
done
in_docker 1g 170 -i --network none -- sh -c "PATH=$target/release:\$PATH; exec \"\$@\"" sh python3 dev/bench/peers.py "$@"
