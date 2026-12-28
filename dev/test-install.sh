#!/usr/bin/env bash
# Runs install.sh and install.ps1 in containers against a local release server.
# Build first with `dev/cargo.sh build`. POWERSHELL_IMAGE replaces the
# default image for the PowerShell part.
set -euo pipefail
source "$(dirname "$0")/sandbox/docker.sh"
use_image cz-rs-dev "$root/dev/sandbox"
site=$(mktemp -d)
server="cz-rs-install-$$"
trap 'docker rm -f "$server" >/dev/null 2>&1 || true; rm -rf "$site"' EXIT

# Archives as release.yml makes them, from the debug build. A Linux program inside the Windows
# zip runs in the Linux PowerShell container, which is enough to test the script.
(in_docker 1g 120 -i --network none -v "$site:/site" -- sh -es <<'SITE'
  cd "$CARGO_TARGET_DIR/debug"
  good=/site/latest/download
  mkdir -p "$good" /site/download
  tar -czf "$good/cz-rs-x86_64-unknown-linux-musl.tar.gz" cz cz-rs
  cp "$good/cz-rs-x86_64-unknown-linux-musl.tar.gz" "$good/cz-rs-aarch64-apple-darwin.tar.gz"
  python3 - "$good/cz-rs-x86_64-pc-windows-msvc.zip" <<PY
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:
    for name in ("cz", "cz-rs"):
        z.write(name, name + ".exe")
PY
  (cd "$good" && sha256sum cz-rs-* > SHA256SUMS)
  for v in v0.1.0 v0.1.1 v0.1.2; do cp -r "$good" "/site/download/$v"; done
  # v0.1.1 has damaged archives, v0.1.2 does not list them.
  for f in /site/download/v0.1.1/cz-rs-*; do printf x >> "$f"; done
  echo "0000 other" > /site/download/v0.1.2/SHA256SUMS
SITE
)

# The other containers join its network, which has no way out.
docker run -d --rm --name "$server" --network none --memory 256m --cap-drop ALL \
  -u "$(id -u):$(id -g)" -v "$site:/site:ro" "$image" python3 -m http.server 8000 -b 127.0.0.1 -d /site >/dev/null

box() { # <image> <docker options> -- <command>
  local from=$1 options=()
  shift
  while [ "$1" != -- ]; do options+=("$1"); shift; done
  shift
  docker run --rm --init --memory 1g --memory-swap 1g --cpus 2 --pids-limit 256 --cap-drop ALL \
    --security-opt no-new-privileges --network "container:$server" -e CZ_RS_RELEASES=http://127.0.0.1:8000 \
    -v "$root:/w:ro" "${options[@]}" "$from" timeout -k 5 120 "$@"
}

box "$image" -u 1000:1000 -- sh /w/dev/test-install-cases.sh
echo "ok install.sh"
box "${POWERSHELL_IMAGE:-mcr.microsoft.com/powershell:latest}" -u 1000:1000 -e HOME=/tmp -- pwsh -NoProfile -File /w/dev/test-install-cases.ps1
echo "ok install.ps1"
