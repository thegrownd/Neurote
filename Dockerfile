# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS builder

WORKDIR /usr/src/neuroute

# Copy workspace manifests, source crates, and SQL migrations
COPY Cargo.toml ./
COPY Cargo.lock* ./
COPY apps ./apps
COPY crates ./crates
COPY migrations ./migrations

# Build release binary (pure Rustls via ring; no native OpenSSL required)
# Disable HTTP/2 multiplexing for reliable crates.io downloads across NAT/WSL2 networks
# and use BuildKit cache mounts for faster incremental rebuilds.
ARG CARGO_NET_OFFLINE=false
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/usr/src/neuroute/target \
    CARGO_NET_OFFLINE=${CARGO_NET_OFFLINE} CARGO_HTTP_MULTIPLEXING=false CARGO_NET_RETRY=10 \
    cargo build --release --locked --bin neuroute-server \
    && cp /usr/src/neuroute/target/release/neuroute-server /usr/local/bin/neuroute-server

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 neuroute \
    && useradd --uid 10001 --gid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin neuroute

COPY --from=builder /usr/local/bin/neuroute-server /usr/local/bin/neuroute-server

USER 10001:10001

ENV NEUROUTE_ENV=production \
    NEUROUTE_HOST=0.0.0.0 \
    NEUROUTE_PORT=8080 \
    NEUROUTE_LOG_LEVEL=info

EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/health || exit 1

ENTRYPOINT ["/usr/local/bin/neuroute-server"]
