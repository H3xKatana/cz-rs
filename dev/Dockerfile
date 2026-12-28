FROM rust:1-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends git python3 && rm -rf /var/lib/apt/lists/* \
 && rustup component add clippy rustfmt && mkdir -p /cargo && chmod 777 /cargo
ENV CARGO_HOME=/cargo HOME=/tmp
WORKDIR /w
