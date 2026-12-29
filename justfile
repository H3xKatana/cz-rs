# Tasks for cz-rs. `just` lists them. Rust runs in Docker, so nothing else has to be installed.
# With your own Rust: `just cargo=cargo test`. The built program still runs only in the sandbox.

cargo := "dev/cargo.sh"
scan := "docker run --rm --memory 1g --cap-drop ALL --security-opt no-new-privileges -w /w -v " + quote(justfile_directory() + ":/w:ro")
actionlint := "rhysd/actionlint:1.7.12@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667"
node := "node:22-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e"
# v2.1.5, which holds cargo-deny 0.22.2
cargo_deny := "https://github.com/EmbarkStudios/cargo-deny-action.git#bb119f768ea239e765aeaef5769558d4f21213aa"

set positional-arguments

[private]
default:
    @"{{ just_executable() }}" --list --unsorted

# Prepare a new checkout: image, dependencies, first build
setup:
    {{ cargo }} fetch --locked
    {{ cargo }} build --workspace --locked
    @echo "ok ready. Next: just test, just run --help"

# Build the debug version
build:
    {{ cargo }} build --workspace --locked

# Run all tests, or those matching a name: just test r6
test *args:
    {{ cargo }} test --workspace --locked "$@"

# Run clippy with warnings as errors
lint:
    {{ cargo }} clippy --workspace --all-targets --locked -- -D warnings

# Format the code
fmt:
    {{ cargo }} fmt

[private]
fmt-check:
    {{ cargo }} fmt --check

# Format check, lint and tests: what CI runs, do this before a pull request
check: fmt-check lint test

# Run cz-rs in the sandbox: just run commit --help
run *args:
    @dev/cargo.sh build --workspace --locked --quiet
    @dev/run.sh cz-rs "$@"

# Time the hook and common commands next to plain git: just bench --only hook
bench *args:
    dev/cargo.sh build --workspace --locked --release
    PROFILE=release dev/run.sh python3 dev/bench/bench.py "$@"

# Replay agent sessions and print the refusals, questions, characters and time cz-rs adds
velocity:
    {{ cargo }} test --release -p cz-rs --locked --test velocity -- --nocapture --test-threads=1

# Check that the agent hook stays small on long input
stress *parts:
    dev/cargo.sh build --workspace --locked
    dev/run.sh python3 dev/test/stress.py "$@"

# Test the hooks in real agents with a scripted model: just agents claude
agents *names:
    dev/cargo.sh build --workspace --locked
    dev/test/agents.sh "$@"

# Type-check and test the opencode and pi plugins
plugins:
    docker run --rm --init --memory 2g --cap-drop ALL --security-opt no-new-privileges -u 1000:1000 -e HOME=/tmp -v {{ quote(justfile_directory() + "/crates/cz-core/plugins:/plugins:ro") }} {{ node }} \
        sh -c 'cp -r /plugins /tmp/plugins && cd /tmp/plugins && npm install --ignore-scripts --no-audit --no-fund && npm test'

# Check dependencies for advisories, licenses and sources, with the rules in dev/deny.toml
audit:
    docker build -q -t cz-rs-audit '{{ cargo_deny }}'
    {{ scan }} -e RUSTUP_TOOLCHAIN=1.85.0 --entrypoint cargo-deny cz-rs-audit --all-features --config dev/deny.toml check

# Check the shell scripts and GitHub workflows
lint-scripts:
    {{ scan }} --network none --entrypoint shellcheck {{ actionlint }} -x -P SCRIPTDIR -s bash dev/*.sh dev/*/*.sh install/*.sh crates/cz-rs/tests/agents/*.sh
    {{ scan }} --network none {{ actionlint }}
