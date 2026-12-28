#!/usr/bin/env bash
# Compares the secret scanner with gitleaks, on made-up tokens and on git repos that you name.
# Build first with `dev/cargo.sh build --release`. Example: benches/leaks.sh ~/src/django
# The numbers in docs/specs/SPEC-leaks.md come from it. Neither scanner gets a network.
set -euo pipefail
source "$(dirname "$0")/../dev/sandbox/docker.sh"
use_image cz-rs-dev "$root/dev/sandbox"
gitleaks="ghcr.io/gitleaks/gitleaks:v8.30.1"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/planted" "$work/home/.config/cz"

in_box() { (in_docker 1g 120 --network none -v "$work:/work" -e HOME=/work/home "$@"); }

# scan <name> <folder>: writes <name>.cz-rs and <name>.gitleaks
scan() {
  in_box -v "$2:/code:ro" -- sh -c \
    '"$CARGO_TARGET_DIR/release/cz-rs" -C /code scan --json > "/work/$1.cz-rs" || test $? = 1' sh "$1"
  docker run --rm --init --network none --cpus 4 --memory 2g --memory-swap 2g --cap-drop ALL \
    --security-opt no-new-privileges -u "$(id -u):$(id -g)" -v "$2:/code:ro" -v "$work:/work" -w /code \
    "$gitleaks" dir . --no-banner --redact --exit-code 0 --log-level error -f json -r "/work/$1.gitleaks"
}

in_box -- sh -ec 'python3 benches/leaks.py generate /work/planted; git init -q /work/planted'
scan made-up "$work/planted"
in_box -- python3 benches/leaks.py score /work/planted gitleaks=/work/made-up.gitleaks cz-rs=/work/made-up.cz-rs
for code in "$@"; do
  name="$(basename "$code")"
  scan "$name" "$(realpath "$code")"
  echo "== $name"
  in_box -- python3 benches/leaks.py count "gitleaks=/work/$name.gitleaks" "cz-rs=/work/$name.cz-rs"
done
