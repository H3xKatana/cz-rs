# RUST_VERSION comes from rust-toolchain.toml, see docker.sh.
ARG RUST_VERSION
FROM rust:${RUST_VERSION}-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends git python3 && rm -rf /var/lib/apt/lists/* \
 && rustup component add clippy rustfmt && mkdir -p /cargo && chmod 777 /cargo
ENV CARGO_HOME=/cargo HOME=/tmp
WORKDIR /w
