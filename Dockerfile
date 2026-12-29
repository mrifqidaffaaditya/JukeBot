# Build stage
FROM rustlang/rust:nightly-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libopus-dev \
    cmake \
    git \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY Cargo.toml rust-toolchain.toml ./
COPY src ./src
COPY tests ./tests

# Full Minecraft + Opus build (requires git access to pinned Azalea rev).
RUN cargo build --release --features "minecraft,opus"

# Runtime stage
FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    ffmpeg \
    libopus0 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 1000 jukebot

WORKDIR /app
COPY --from=builder /app/target/release/jukebot /usr/local/bin/jukebot
COPY config.example.toml /app/config.example.toml

RUN mkdir -p /app/music && chown -R jukebot:jukebot /app
USER jukebot

ENTRYPOINT ["jukebot", "--config", "/app/config.toml"]
