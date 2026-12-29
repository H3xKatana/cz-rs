# Sourced by the scripts in dev/. Every container has a hard memory limit without swap, so a
# runaway process dies alone instead of taking the machine down.
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
rust_version="$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$root/rust-toolchain.toml")"
# Built programs stay in the Docker volume, one folder per checkout: none can run on the host.
target="/cargo/target/$(printf %s "$root" | git hash-object --stdin | cut -c1-12)"

# use_image <name> <folder with a Dockerfile>: builds the image when its inputs changed.
use_image() {
  local id
  id="$({ cat "$2/Dockerfile"; echo "$rust_version"; } | git hash-object --stdin | cut -c1-12)"
  image="$1:$id"
  if docker image inspect "$image" >/dev/null 2>&1; then return; fi
  echo "building the Docker image $1, only needed once" >&2
  docker build -q --build-arg RUST_VERSION="$rust_version" -t "$image" "$2" >/dev/null
}

# in_docker <memory> <seconds> <docker options> -- <command>
in_docker() {
  local memory=$1 seconds=$2 options=()
  shift 2
  while [ "$1" != -- ]; do options+=("$1"); shift; done
  shift
  # The `+` form is for bash 3.2 on macOS, where an empty list counts as unset.
  exec docker run --rm --init --cpus 4 --memory "$memory" --memory-swap "$memory" --pids-limit 512 \
    --cap-drop ALL --security-opt no-new-privileges --ulimit core=0 \
    -u "$(id -u):$(id -g)" -e CARGO_TARGET_DIR="$target" \
    -v "$root:/w" -v cz-rs-cargo:/cargo ${options[@]+"${options[@]}"} "$image" timeout -k 5 "$seconds" "$@"
}
