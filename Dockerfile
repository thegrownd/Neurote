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
RUN cargo build --release --bin neuroute-server

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 neuroute \
    && useradd --uid 10001 --gid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin neuroute

COPY --from=builder /usr/src/neuroute/target/release/neuroute-server /usr/local/bin/neuroute-server

USER 10001:10001

ENV NEUROUTE_ENV=production \
    NEUROUTE_HOST=0.0.0.0 \
    NEUROUTE_PORT=8080 \
    NEUROUTE_LOG_LEVEL=info

EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/health || exit 1

ENTRYPOINT ["/usr/local/bin/neuroute-server"]
