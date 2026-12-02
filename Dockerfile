# --- build stage ---
FROM rust:1.82-slim-bookworm AS builder

WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY migrations ./migrations
COPY openapi.yaml ./openapi.yaml

RUN cargo build --release --bin searchcore

# --- runtime stage ---
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /usr/sbin/nologin searchcore

WORKDIR /app
COPY --from=builder /app/target/release/searchcore /usr/local/bin/searchcore
COPY migrations ./migrations
COPY openapi.yaml ./openapi.yaml

RUN mkdir -p /app/data && chown -R searchcore:searchcore /app
USER searchcore

ENV DATABASE_URL=sqlite:///app/data/searchcore.db \
    TANTIVY_INDEX_DIR=/app/data/tantivy_index \
    HOST=0.0.0.0 \
    PORT=8080 \
    RUST_LOG=info

EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=3s --start-period=5s \
    CMD wget -qO- http://127.0.0.1:8080/healthz || exit 1

ENTRYPOINT ["/usr/local/bin/searchcore"]
