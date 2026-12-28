# Shared by cargo.sh and run.sh. Every container has a hard memory limit without swap, so a
# runaway process dies alone instead of taking the machine down.
root="$(realpath "$(dirname "${BASH_SOURCE[0]}")/..")"
image="cz-rs-dev:$(sha256sum < "$root/dev/Dockerfile" | cut -c1-12)"
docker image inspect "$image" >/dev/null 2>&1 || docker build -q -t "$image" "$root/dev" >/dev/null
# Built programs stay in the Docker volume, one folder per checkout: none can run on the host.
target="/cargo/target/$(printf %s "$root" | sha256sum | cut -c1-12)"

# in_docker <memory> <seconds> <docker options> -- <command>
in_docker() {
  local memory=$1 seconds=$2 options=()
  shift 2
  while [ "$1" != -- ]; do options+=("$1"); shift; done
  shift
  exec docker run --rm --init --cpus 4 --memory "$memory" --memory-swap "$memory" --pids-limit 512 \
    --cap-drop ALL --security-opt no-new-privileges --ulimit core=0 \
    -u "$(id -u):$(id -g)" -e CARGO_TARGET_DIR="$target" \
    -v "$root:/w" -v cz-rs-cargo:/cargo "${options[@]}" "$image" timeout -k 5 "$seconds" "$@"
}
