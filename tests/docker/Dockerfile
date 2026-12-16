# Two-node end-to-end test image: p2p-vpn + OpenSSH.
# Build from the repo root: docker build -f tests/docker/Dockerfile -t p2p-vpn-e2e .
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target-docker \
    CARGO_TARGET_DIR=/src/target-docker cargo build --release --bin p2p-vpn \
    && cp /src/target-docker/release/p2p-vpn /usr/local/bin/p2p-vpn

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends openssh-server openssh-client netcat-openbsd iproute2 iputils-ping ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /run/sshd
COPY --from=build /usr/local/bin/p2p-vpn /usr/local/bin/p2p-vpn
